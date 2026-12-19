// SPDX-License-Identifier: GPL-3.0-or-later
//! `marsa` command line interface.

use std::fs::File;
use std::io::{self, BufRead, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use anyhow::{anyhow, bail, Context, Result};
use clap::{Args, Parser, Subcommand, ValueEnum};

use marsa_core::assets::Assets;
use marsa_core::install::{self, Options, SbChoice, Targets};
use marsa_core::iso9660::Iso;
use marsa_core::partition::{DataFs, Table, MIB};
use marsa_core::profile::{ProfileSet, Status};
use marsa_core::secureboot::{self, SbKey};
use marsa_core::settings::{Settings, Strategy};
use marsa_core::theme;

#[derive(Parser)]
#[command(name = "marsa", version, about = "Put many Linux ISOs on one USB stick and boot any of them", long_about = None)]
struct Cli {
    /// Run without a command to be guided through making a stick
    #[command(subcommand)]
    cmd: Option<Cmd>,
}

#[derive(Subcommand)]
enum Cmd {
    /// List the drives Marsa could install to
    Drives,
    /// Create a bootable disk image file (test it in QEMU or virt-manager)
    Image {
        /// Image file to create
        out: PathBuf,
        /// Image size, for example 4G or 512M
        #[arg(long, default_value = "4G")]
        size: String,
        /// ISOs to put on the stick (ext4 only)
        #[arg(long = "iso")]
        isos: Vec<PathBuf>,
        #[command(flatten)]
        common: Common,
    },
    /// Erase a USB disk and install Marsa on it
    Install {
        /// Whole disk, for example /dev/sdb
        device: PathBuf,
        /// Do not ask for confirmation
        #[arg(long)]
        yes: bool,
        /// Allow disks that are not removable/USB
        #[arg(long)]
        allow_fixed_disk: bool,
        #[command(flatten)]
        common: Common,
    },
    /// Refresh boot files and menu on an existing stick or image; ISOs are kept
    Update {
        /// Disk or image file made by Marsa (leave out to pick from the connected sticks)
        target: Option<PathBuf>,
        /// Re-use the settings stored on the stick, only changing what you pass
        #[command(flatten)]
        common: Common,
    },
    /// Show how Marsa sees an ISO file
    Inspect { iso: PathBuf },
    /// List built-in and custom distro profiles
    Profiles {
        #[arg(long)]
        profiles: Option<PathBuf>,
    },
    /// List themes and their accent colours
    Themes,
    /// Print the default settings file
    Config,
    /// List the Secure Boot signing keys kept on this computer
    Keys,
    /// Print a libvirt domain XML that boots an image (for virt-manager)
    Libvirt {
        image: PathBuf,
        /// Turn UEFI Secure Boot ON in the VM (with the usual Microsoft keys), to test enrolling the stick's key
        #[arg(long)]
        secure_boot: bool,
        #[arg(long, default_value = "marsa-test")]
        name: String,
        #[arg(long, value_enum, default_value = "uefi")]
        firmware: Firmware,
        #[arg(long, value_enum, default_value = "x86_64")]
        arch: Arch,
    },
}

#[derive(Clone, Copy, ValueEnum)]
enum Firmware {
    Uefi,
    Bios,
}
#[derive(Clone, Copy, ValueEnum)]
enum Arch {
    #[value(name = "x86_64")]
    X86_64,
    #[value(name = "aarch64")]
    Aarch64,
}

#[derive(Clone, Copy, ValueEnum)]
enum TableArg {
    Mbr,
    Gpt,
}
#[derive(Clone, Copy, ValueEnum)]
enum FsArg {
    Ext4,
    Exfat,
    Ntfs,
}
#[derive(Clone, Copy, ValueEnum, PartialEq)]
enum OnOff {
    On,
    Off,
}
#[derive(Clone, Copy, ValueEnum)]
enum StrategyArg {
    Auto,
    Profile,
    Native,
}

#[derive(Args, Clone)]
struct Common {
    /// Partition table
    #[arg(long, value_enum)]
    table: Option<TableArg>,
    /// Data partition filesystem (only ext4 for now: every distro's initrd reads it)
    #[arg(long, value_enum)]
    fs: Option<FsArg>,
    /// EFI partition size in MiB
    #[arg(long, default_value_t = 64)]
    esp_size: u64,
    /// Settings file (see `marsa config`)
    #[arg(long)]
    config: Option<PathBuf>,
    /// Folder with extra profile .toml files
    #[arg(long)]
    profiles: Option<PathBuf>,
    /// Folder with the boot assets (see scripts/build-boot-assets.sh)
    #[arg(long)]
    assets: Option<PathBuf>,
    /// Menu theme, see `marsa themes`
    #[arg(long)]
    theme: Option<String>,
    /// Accent colour of the theme
    #[arg(long)]
    accent: Option<String>,
    /// Menu title
    #[arg(long)]
    title: Option<String>,
    /// Order of the ISOs in the menu
    #[arg(long, value_parser = ["name", "scan"])]
    sort: Option<String>,
    /// Seconds before the default entry boots (-1 waits forever)
    #[arg(long)]
    timeout: Option<i32>,
    /// ISO to boot by default, as on the stick, e.g. /isos/foo.iso
    #[arg(long)]
    default_iso: Option<String>,
    /// Use the serial console (headless machines, VMs)
    #[arg(long)]
    serial: bool,
    /// Extra kernel parameters added to every entry
    #[arg(long)]
    extra_params: Option<String>,
    /// Boot strategy
    #[arg(long, value_enum)]
    strategy: Option<StrategyArg>,
    /// Make the stick work with UEFI Secure Boot turned on (default: on; `update` keeps what the stick has)
    #[arg(long, value_enum)]
    secure_boot: Option<OnOff>,
    /// Do not test the drive for fake capacity before erasing it
    #[arg(long)]
    skip_capacity_check: bool,
    /// Do not install the x86_64 UEFI boot loader
    #[arg(long)]
    no_x86_64_efi: bool,
    /// Do not install the ARM64 UEFI boot loader
    #[arg(long)]
    no_arm64_efi: bool,
    /// Do not install the legacy BIOS boot loader
    #[arg(long)]
    no_bios: bool,
}

fn parse_size(s: &str) -> Result<u64> {
    let s = s.trim();
    let (num, mult) = match s.chars().last() {
        Some('K' | 'k') => (&s[..s.len() - 1], 1u64 << 10),
        Some('M' | 'm') => (&s[..s.len() - 1], MIB),
        Some('G' | 'g') => (&s[..s.len() - 1], 1 << 30),
        Some('T' | 't') => (&s[..s.len() - 1], 1 << 40),
        _ => (s, 1),
    };
    let n: f64 = num
        .parse()
        .map_err(|_| anyhow!("cannot read size `{s}` (try 4G or 512M)"))?;
    if n <= 0.0 {
        bail!("size must be positive");
    }
    Ok((n * mult as f64) as u64)
}

fn build_settings(c: &Common, base: Option<Settings>) -> Result<Settings> {
    let mut s = match (&c.config, base) {
        (Some(p), _) => Settings::from_toml(
            &std::fs::read_to_string(p).with_context(|| p.display().to_string())?,
        )?,
        (None, Some(b)) => b,
        (None, None) => Settings::default(),
    };
    if let Some(v) = &c.theme {
        s.menu.theme = v.clone();
        if c.accent.is_none() {
            s.menu.accent.clear();
        }
    }
    if let Some(v) = &c.accent {
        s.menu.accent = v.clone();
    }
    if let Some(v) = &c.title {
        s.menu.title = v.clone();
    }
    if let Some(v) = &c.sort {
        s.menu.sort = v.clone();
    }
    if let Some(v) = c.timeout {
        s.menu.timeout = v;
    }
    if let Some(v) = &c.default_iso {
        s.menu.default_iso = v.clone();
    }
    if c.serial {
        s.menu.serial = true;
    }
    if let Some(v) = &c.extra_params {
        s.boot.extra_params = v.clone();
    }
    if let Some(v) = c.strategy {
        s.boot.strategy = match v {
            StrategyArg::Auto => Strategy::Auto,
            StrategyArg::Profile => Strategy::Profile,
            StrategyArg::Native => Strategy::Native,
        };
    }
    s.validate()?;
    theme::check(
        &s.menu.theme,
        if s.menu.accent.is_empty() {
            None
        } else {
            Some(&s.menu.accent)
        },
    )?;
    Ok(s)
}

fn build_options(
    c: &Common,
    base: Option<Settings>,
    isos: Vec<PathBuf>,
    table_hint: Option<Table>,
    is_update: bool,
) -> Result<Options> {
    let table = match (c.table, table_hint) {
        (Some(TableArg::Mbr), _) => Table::Mbr,
        (Some(TableArg::Gpt), _) => Table::Gpt,
        (None, Some(t)) => t,
        // GPT works with every UEFI machine and with BIOS through the BIOS boot partition.
        (None, None) => Table::Gpt,
    };
    let fs = match c.fs {
        Some(FsArg::Exfat) => DataFs::Exfat,
        Some(FsArg::Ntfs) => DataFs::Ntfs,
        Some(FsArg::Ext4) | None => DataFs::Ext4,
    };
    let assets = Assets::locate(c.assets.as_deref())?;
    let mut targets = Targets::all_available(&assets, table);
    if c.no_x86_64_efi {
        targets.efi_x86_64 = false;
    }
    if c.no_arm64_efi {
        targets.efi_arm64 = false;
    }
    if c.no_bios {
        targets.bios = false;
    }
    let mut profiles = ProfileSet::builtin()?;
    if let Some(dir) = &c.profiles {
        profiles.merge_dir(dir)?;
    }
    let secure_boot = match (c.secure_boot, is_update) {
        (Some(OnOff::Off), _) => SbChoice::Off,
        (Some(OnOff::On), _) => new_secure_boot_key()?,
        (None, true) => SbChoice::Keep,
        (None, false) => {
            if secure_boot_possible(&assets, &targets) {
                new_secure_boot_key()?
            } else {
                eprintln!("note: these boot files have no Secure Boot support, so Secure Boot has to be OFF on the computers you boot this stick on");
                SbChoice::Off
            }
        }
    };
    Ok(Options {
        table,
        fs,
        esp_mib: c.esp_size,
        settings: build_settings(c, base)?,
        profiles,
        assets,
        targets,
        isos,
        secure_boot,
        check_capacity: !c.skip_capacity_check,
    })
}

fn secure_boot_possible(a: &Assets, t: &Targets) -> bool {
    (t.efi_x86_64 || t.efi_arm64)
        && (!t.efi_x86_64 || a.secure_boot_x64())
        && (!t.efi_arm64 || a.secure_boot_arm64())
}

/// Make a new signing key (takes a moment).
fn new_secure_boot_key() -> Result<SbChoice> {
    eprintln!("  making a signing key for this stick...");
    Ok(SbChoice::On(Box::new(SbKey::generate()?)))
}

/// What to tell the person after making a Secure Boot capable stick.
fn print_secure_boot_help(secure_boot: &Option<String>, indent: &str) {
    if secure_boot.is_none() {
        return;
    }
    println!(
        "{indent}Secure Boot: this stick boots with Secure Boot ON or OFF. On a computer with it"
    );
    println!("{indent}ON, approve this stick's key once, at the first boot there:");
    println!(
        "{indent}  1. A blue \"Verification failed\" error appears: that is expected, press Enter."
    );
    println!("{indent}  2. Press any key within 10 seconds (\"Shim UEFI key management\").");
    println!(
        "{indent}  3. Enroll key from disk > MARSAEFI > {} > Continue.",
        secureboot::KEY_FILE
    );
    println!("{indent}  4. At \"Enroll the key(s)?\" choose Yes (move down), then Reboot.");
    println!("{indent}The same steps are in READ-ME-FIRST.txt on the stick's small EFI partition.");
    let dir = secureboot::key_dir()
        .map(|d| d.display().to_string())
        .unwrap_or_default();
    println!("{indent}The stick keeps its own signing key, so `marsa update` works from any computer. A copy is also in {dir}.");
}

fn describe_targets(t: &Targets) -> String {
    let mut v = Vec::new();
    if t.efi_x86_64 {
        v.push("UEFI x86_64");
    }
    if t.efi_arm64 {
        v.push("UEFI ARM64");
    }
    if t.bios {
        v.push("BIOS");
    }
    v.join(", ")
}

fn human(b: u64) -> String {
    if b >= 1 << 30 {
        format!("{:.1} GiB", b as f64 / (1u64 << 30) as f64)
    } else {
        format!("{} MiB", b / MIB)
    }
}

fn warn_missing(o: &Options) {
    if !o.targets.efi_arm64 {
        eprintln!(
            "note: no ARM64 boot loader in the assets, this stick will not boot on ARM64 machines"
        );
    }
    if !o.targets.efi_x86_64 {
        eprintln!("note: no x86_64 UEFI boot loader in the assets");
    }
    if !o.targets.bios {
        eprintln!("note: no legacy BIOS boot loader selected or available");
    }
}

fn run() -> Result<()> {
    let cli = Cli::parse();
    let mut log = |m: &str| {
        marsa_core::diag::step(m);
        eprintln!("  {m}");
    };
    let Some(cmd) = cli.cmd else { return wizard() };
    match cmd {
        Cmd::Drives => {
            let devs = install::list_devices();
            if devs.is_empty() {
                println!("No drives found.");
            }
            for d in devs {
                println!(
                    "{:<12} {:>9}  {:<28} {}",
                    d.path.display(),
                    human(d.size_bytes),
                    d.model,
                    if d.usb || d.removable {
                        "USB/removable"
                    } else {
                        "internal (needs --allow-fixed-disk)"
                    }
                );
            }
        }
        Cmd::Image {
            out,
            size,
            isos,
            common,
        } => {
            let o = build_options(&common, None, isos, None, false)?;
            warn_missing(&o);
            let r = install::create_image(&out, parse_size(&size)?, &o, &mut log)?;
            println!(
                "Created {} with: {}",
                out.display(),
                describe_targets(&r.targets)
            );
            print_secure_boot_help(&r.secure_boot, "");
            println!("Boot it with: marsa libvirt {} | virsh define /dev/stdin   (see docs/VIRT-MANAGER.md)", out.display());
        }
        Cmd::Install {
            device,
            yes,
            allow_fixed_disk,
            common,
        } => {
            let info = install::inspect_device(&device)?;
            let o = build_options(&common, None, Vec::new(), None, false)?;
            warn_missing(&o);
            println!(
                "About to ERASE {} ({}, {})",
                info.path.display(),
                info.model,
                human(info.size_bytes)
            );
            print_contents(&info, "");
            if !yes {
                print!("Type the device name ({}) to continue: ", info.name);
                io::stdout().flush()?;
                let mut line = String::new();
                io::stdin().lock().read_line(&mut line)?;
                if line.trim() != info.name && line.trim() != info.path.to_string_lossy() {
                    bail!("cancelled, nothing was changed");
                }
            }
            let r = install::install_device(&info, &o, allow_fixed_disk, &mut log)?;
            println!(
                "Done. Boots: {}. Copy ISOs to the data partition (label {}).",
                describe_targets(&r.targets),
                o.settings.scan.data_label
            );
            print_secure_boot_help(&r.secure_boot, "");
        }
        Cmd::Update { target, common } => {
            let target = match target {
                Some(t) => t,
                None => pick_marsa_stick()?,
            };
            let existing = install::read_installed_settings(&target).ok().flatten();
            let table_hint = {
                let mut f = File::open(&target)?;
                marsa_core::partition::read_layout(&mut f)?.table
            };
            let o = build_options(&common, existing, Vec::new(), Some(table_hint), true)?;
            warn_missing(&o);
            install::update(&target, &o, &mut log)?;
            println!("Updated {}. ISOs were not touched.", target.display());
            if let SbChoice::On(k) = &o.secure_boot {
                print_secure_boot_help(&Some(k.fingerprint()), "");
            }
        }
        Cmd::Inspect { iso } => inspect(&iso)?,
        Cmd::Profiles { profiles } => {
            let mut set = ProfileSet::builtin()?;
            if let Some(d) = profiles {
                set.merge_dir(&d)?;
            }
            for p in set.iter() {
                let st = match p.status {
                    Status::Supported => "supported",
                    Status::Experimental => "experimental",
                    Status::Planned => "planned",
                };
                println!("{:<18} {:<13} {}", p.id, st, p.name);
                if !p.note.is_empty() {
                    println!("{:<18} {:<13} {}", "", "", p.note.trim());
                }
            }
        }
        Cmd::Themes => {
            for p in theme::PALETTES {
                let acc: Vec<&str> = p.accents.iter().map(|(n, _)| *n).collect();
                println!(
                    "{} (default accent: {})\n    accents: {}",
                    p.id,
                    p.default_accent,
                    acc.join(" ")
                );
            }
        }
        Cmd::Config => print!("{}", Settings::default().to_toml()),
        Cmd::Keys => {
            let dir = secureboot::key_dir()?;
            let keys = SbKey::list(&dir);
            if keys.is_empty() {
                println!("No Secure Boot keys yet in {}.", dir.display());
            }
            for k in keys {
                println!("{k}  {}", dir.join(&k).display());
            }
        }
        Cmd::Libvirt {
            image,
            secure_boot,
            name,
            firmware,
            arch,
        } => {
            print!(
                "{}",
                libvirt_xml(&image, &name, firmware, arch, secure_boot)?
            );
            if secure_boot {
                eprintln!("note: Secure Boot is ON in this VM. The first boot shows the blue key screen: enrol MARSA-KEY.cer (see READ-ME-FIRST.txt on the stick's small partition).");
            } else {
                eprintln!("note: Secure Boot is switched off in this VM definition; add --secure-boot to test it on.");
            }
            eprintln!("note: for virt-manager's system connection use: sudo virsh define <file>, and keep the image in /var/lib/libvirt/images/");
        }
    }
    Ok(())
}

/// Find the connected USB drives that carry Marsa and let the user choose.
fn pick_marsa_stick() -> Result<PathBuf> {
    let sticks: Vec<_> = install::list_devices()
        .into_iter()
        .filter(|d| d.usb || d.removable)
        .filter(|d| matches!(install::read_installed_settings(&d.path), Ok(Some(_))))
        .collect();
    match sticks.len() {
        0 => bail!("no Marsa stick found. Plug it in (and run with sudo so the drives can be read), or give the device: marsa update /dev/sdX"),
        1 => {
            let d = &sticks[0];
            println!("Found your Marsa stick: {} ({}, {})", d.path.display(), d.model, human(d.size_bytes));
            Ok(d.path.clone())
        }
        _ => {
            println!("Marsa sticks found:\n");
            for (i, d) in sticks.iter().enumerate() {
                println!("   [{}] {:<10} {:>9}  {}", i + 1, d.path.display(), human(d.size_bytes), d.model);
            }
            let pick = ask("\n  Which one? (number): ")?;
            let idx: usize = pick.parse().ok().filter(|n| (1..=sticks.len()).contains(n)).ok_or_else(|| anyhow!("not a valid choice"))?;
            Ok(sticks[idx - 1].path.clone())
        }
    }
}

fn default_common() -> Common {
    Common {
        table: None,
        fs: None,
        esp_size: 64,
        config: None,
        profiles: None,
        assets: None,
        theme: None,
        accent: None,
        title: None,
        sort: None,
        timeout: None,
        default_iso: None,
        serial: false,
        extra_params: None,
        strategy: None,
        secure_boot: None,
        skip_capacity_check: false,
        no_x86_64_efi: false,
        no_arm64_efi: false,
        no_bios: false,
    }
}

fn ask(prompt: &str) -> Result<String> {
    print!("{prompt}");
    io::stdout().flush()?;
    let mut line = String::new();
    io::stdin().lock().read_line(&mut line)?;
    Ok(line.trim().to_string())
}

/// Show what is on the drive before it is erased, so a wrong pick is easy to spot.
fn print_contents(info: &install::DeviceInfo, indent: &str) {
    let parts = install::occupants(info);
    if parts.is_empty() {
        println!("{indent}Right now it has no partitions (it looks empty).");
        return;
    }
    println!("{indent}What is on it right now:");
    for p in &parts {
        let mut line = format!("{indent}  {:<7}", p.node);
        line.push_str(&format!(
            " {:<14}",
            p.label.clone().unwrap_or_else(|| "(no name)".into())
        ));
        line.push_str(&format!(" {:>9}", human(p.size_bytes)));
        if let Some(u) = p.used_bytes {
            line.push_str(&format!("  {} used", human(u)));
        }
        if let Some(fs) = &p.fstype {
            line.push_str(&format!("  [{fs}]"));
        }
        println!("{line}");
        if let Some(d) = &p.mounted_at {
            println!(
                "{indent}          open in your file manager at {}; Marsa will close it for you",
                d.display()
            );
        }
    }
}

/// Guided mode: `sudo marsa`.
fn wizard() -> Result<()> {
    println!("\n  ⚓ Marsa: make a USB stick you can copy ISOs to and boot them\n");
    let mut c = default_common();
    c.secure_boot = Some(OnOff::Off); // asked below, so no key is made before the answer
    let mut o = build_options(&c, None, Vec::new(), None, false)?;
    println!(
        "  Boot support on this stick: {}\n",
        describe_targets(&o.targets)
    );
    if secure_boot_possible(&o.assets, &o.targets) {
        println!("  Secure Boot: many computers refuse boot loaders they do not know. Marsa can");
        println!("  make this stick work with Secure Boot ON: you approve a key made just for");
        println!("  this stick, once per computer (a blue screen on its first boot there).\n");
        println!("   [1] Yes, work with Secure Boot ON or OFF (recommended)");
        println!("   [2] No, I will turn Secure Boot OFF in the BIOS when I use the stick\n");
        let a = ask("  Choice [1]: ")?;
        if a.is_empty() || a == "1" {
            o.secure_boot = new_secure_boot_key()?;
        } else if a != "2" {
            bail!("not a valid choice");
        }
        println!();
    } else {
        println!("  Note: these boot files have no Secure Boot support, so Secure Boot has to be");
        println!("  OFF on the computers you boot this stick on.\n");
    }
    let devs: Vec<_> = install::list_devices()
        .into_iter()
        .filter(|d| d.usb || d.removable)
        .collect();
    if devs.is_empty() {
        bail!("no USB drive found. Plug one in and run marsa again.");
    }
    println!("  USB drives found:\n");
    for (i, d) in devs.iter().enumerate() {
        println!(
            "   [{}] {:<10} {:>9}  {}",
            i + 1,
            d.path.display(),
            human(d.size_bytes),
            d.model
        );
    }
    let pick = ask("\n  Which one? (number, or Enter to cancel): ")?;
    if pick.is_empty() {
        bail!("cancelled, nothing was changed");
    }
    let idx: usize = pick
        .parse()
        .ok()
        .filter(|n| (1..=devs.len()).contains(n))
        .ok_or_else(|| anyhow!("not a valid choice"))?;
    let chosen = &devs[idx - 1];
    let info = install::inspect_device(&chosen.path)?;
    if std::fs::OpenOptions::new()
        .write(true)
        .open(&info.path)
        .is_err()
    {
        bail!(
            "cannot write to {}. Run it with sudo: sudo marsa",
            info.path.display()
        );
    }
    println!(
        "\n  EVERYTHING on {} ({}, {}) will be erased.",
        info.path.display(),
        info.model,
        human(info.size_bytes)
    );
    print_contents(&info, "  ");
    if ask("  Type yes to continue: ")? != "yes" {
        bail!("cancelled, nothing was changed");
    }
    println!();
    let mut log = |m: &str| {
        marsa_core::diag::step(m);
        println!("  • {m}");
    };
    let r = install::install_device(&info, &o, false, &mut log)?;
    println!(
        "\n  ✔ Done. This stick boots: {}.",
        describe_targets(&r.targets)
    );
    println!("  Unplug it and plug it back in, then copy your .iso files onto the");
    println!(
        "  partition named {} (any folder). Boot the stick and pick one.",
        o.settings.scan.data_label
    );
    println!();
    if r.secure_boot.is_some() {
        print_secure_boot_help(&r.secure_boot, "  ");
        println!();
    } else {
        println!("  Secure Boot must be OFF on the computers you use this stick on.\n");
    }
    Ok(())
}

fn inspect(path: &Path) -> Result<()> {
    let f = File::open(path).with_context(|| path.display().to_string())?;
    let mut iso = Iso::open(f)?;
    println!("file:        {}", path.display());
    println!("label:       {}", iso.label());
    println!(
        "iso uuid:    {}",
        iso.grub_uuid().unwrap_or_else(|| "(none)".into())
    );
    if iso.has_udf() {
        println!(
            "note:        contains UDF (Windows-style) data; Windows ISOs are not supported yet"
        );
    }
    let set = ProfileSet::builtin()?;
    match set.identify(&mut iso)? {
        None => {
            println!("profile:     none matched (will not be bootable by Marsa yet)");
            println!("             If you report this ISO, please paste everything below.");
            let mut names: Vec<String> = Vec::new();
            if let Some(root) = iso.lookup("/")? {
                for e in iso.list_dir(&root)? {
                    names.push(if e.is_dir {
                        format!("{}/", e.name)
                    } else {
                        e.name.clone()
                    });
                }
            }
            names.sort();
            println!("top level:   {}", names.join("  "));
            let c = marsa_core::profile::boot_file_candidates(&mut iso)?;
            if c.is_empty() {
                println!("kernel-like files: none found");
            } else {
                println!("kernel-like files:");
                for f in c {
                    println!("  {f}");
                }
            }
        }
        Some(p) => {
            let st = p.status.as_str();
            println!("profile:     {} [{}]", p.id, st);
            if !p.note.is_empty() {
                println!("note:        {}", p.note.trim());
            }
            if let Some(r) = p.resolve(&mut iso)? {
                println!("kernel:      {}", r.kernel);
                for i in &r.initrds {
                    println!("initrd:      {i}");
                }
                if r.discovered {
                    println!("             (not where the profile expects them; found by searching the usual places)");
                }
            } else if let Some(b) = p.boot.as_ref().filter(|b| b.native_only) {
                let cfg = if b.native_config.is_empty() {
                    "/boot/grub/loopback.cfg"
                } else {
                    &b.native_config
                };
                println!("boot:        through the ISO's own {cfg}");
            } else if p.boot.is_some() {
                println!(
                    "warning:     profile matched but kernel/initrd were not found inside the ISO"
                );
                let c = marsa_core::profile::boot_file_candidates(&mut iso)?;
                if c.is_empty() {
                    println!("             no kernel-like files found either");
                } else {
                    println!("             kernel-like files in this ISO (send this list if you report it):");
                    for f in c {
                        println!("               {f}");
                    }
                }
            }
        }
    }
    Ok(())
}

fn libvirt_xml(
    image: &Path,
    name: &str,
    fw: Firmware,
    arch: Arch,
    secure_boot: bool,
) -> Result<String> {
    let img = image
        .canonicalize()
        .with_context(|| image.display().to_string())?;
    let img = img.to_string_lossy();
    if img.contains(['<', '>', '&', '"']) {
        bail!("image path contains characters that cannot be put in XML");
    }
    if name.is_empty()
        || !name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        bail!("--name may only contain letters, digits, - and _");
    }
    // Let libvirt pick the firmware files for this distro (their paths differ), but
    // keep Secure Boot OFF unless asked: only a stick made with Secure Boot
    // support carries a signed loader, otherwise firmware answers "Access Denied".
    let onoff = if secure_boot { "yes" } else { "no" };
    let uefi_xml = format!("<firmware>\n      <feature enabled=\"{onoff}\" name=\"enrolled-keys\"/>\n      <feature enabled=\"{onoff}\" name=\"secure-boot\"/>\n    </firmware>");
    let uefi: &str = &uefi_xml;
    let (machine_arch, machine, os_attr, os_extra, video, cpu) = match (arch, fw) {
        (Arch::X86_64, Firmware::Uefi) => (
            "x86_64",
            "q35",
            " firmware=\"efi\"",
            uefi,
            "virtio",
            "<cpu mode=\"host-passthrough\"/>",
        ),
        (Arch::X86_64, Firmware::Bios) => (
            "x86_64",
            "q35",
            "",
            "",
            "virtio",
            "<cpu mode=\"host-passthrough\"/>",
        ),
        (Arch::Aarch64, _) => (
            "aarch64",
            "virt",
            " firmware=\"efi\"",
            uefi,
            "virtio",
            "<cpu mode=\"maximum\"/>",
        ),
    };
    let type_dom = if matches!(arch, Arch::X86_64) {
        "kvm"
    } else {
        "qemu"
    };
    let usb_ctl = if matches!(arch, Arch::Aarch64) {
        "<controller type=\"usb\" model=\"qemu-xhci\"/>\n    <input type=\"keyboard\" bus=\"usb\"/>\n    "
    } else {
        ""
    };
    Ok(format!(
        r#"<domain type="{type_dom}">
  <name>{name}</name>
  <memory unit="MiB">2048</memory>
  <vcpu>2</vcpu>
  <os{os_attr}>
    <type arch="{machine_arch}" machine="{machine}">hvm</type>
    {os_extra}
  </os>
  <features><acpi/>{apic}{smm}</features>
  {cpu}
  <devices>
    {usb_ctl}<!-- The Marsa image is attached as a removable USB stick, like the real thing. -->
    <disk type="file" device="disk">
      <driver name="qemu" type="raw"/>
      <source file="{img}"/>
      <target dev="sda" bus="usb" removable="on"/>
      <boot order="1"/>
    </disk>
    <graphics type="spice" autoport="yes"/>
    <video><model type="{video}"/></video>
    <serial type="pty"/>
    <console type="pty"/>
  </devices>
</domain>
"#,
        smm = if secure_boot && matches!(arch, Arch::X86_64) {
            "<smm state=\"on\"/>"
        } else {
            ""
        },
        apic = if matches!(arch, Arch::X86_64) {
            "<apic/>"
        } else {
            "<gic version=\"3\"/>"
        },
    ))
}

fn main() -> ExitCode {
    marsa_core::diag::install_crash_handler();
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: {e:#}");
            ExitCode::FAILURE
        }
    }
}
