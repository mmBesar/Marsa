# Boot engine: decision record

Status: proposal after research (2026-12-15). Nothing here is implemented yet.
Rule used throughout: **verified** = read in a source listed at the bottom or tested
here; **assumed** = from memory or reasoning and still to be proven by a spike.

## 1. The question

Marsa boots ISOs today with GRUB loopback ("current engine"): GRUB loop-mounts the ISO,
a profile picks kernel, initrd and parameters, and the kernel finds the ISO again via a
distro parameter (`iso-scan/filename`, `findiso`, ...). Proven: QEMU matrix on UEFI+BIOS,
MBR+GPT, and a real laptop (Debian mini.iso, Secure Boot off).

Two gaps: **Secure Boot** and **installers/Windows** that cannot find their media.
Should we replace the engine, or extend it?

## 2. What the research established

### Secure Boot
* **Verified.** Ventoy launches its GPL GRUB through a third-party shim (it picked Rocky
  Linux's, because it is signed with both Microsoft UEFI CA 2011 and 2023). The user
  enrolls *Ventoy's* key in MOK once; after that its GRUB boots. Default policy then
  bypasses Secure Boot checks entirely ("any EFI file boots without verification");
  policy 2 keeps firmware checks but disables features. [1]
* **Verified.** The enrolled key lives in firmware NVRAM, survives formatting and drive
  swaps, and is **one shared key for every Ventoy user**; critics call the trust it
  grants too broad and under-explained. [2]
* **Verified.** GRUB can be built `--disable-shim-lock`, but a GRUB-devel thread shows the
  trap: with the verifier disabled GRUB 2.06 still refuses to load a kernel
  (`verification requested but nobody cares`). Lockdown means a kernel needs *some*
  verification path (shim, firmware LoadImage, embedded signatures) or a custom
  verifier. A naive "GRUB without shim_lock" does not work. [3][4]
* **Verified.** Microsoft's 2011 UEFI CA stopped signing at end of June 2026. Shims are
  dual-signed (2011+2023) from Oct 2025 to June 2026 and 2023-only after. Machines
  *without* an updated db cannot boot 2023-only shims. [5] Old shims are being
  revoked (SBAT/dbx) and researchers found eleven vulnerable Microsoft-signed shims. [6]
  Consequence: the pinned shim must be dual-signed and **refreshed regularly**; a
  frozen shim will eventually be rejected by updated firmware.
* **Assumed.** Zero-enrollment Secure Boot for a multi-distro menu is impossible unless
  Marsa's own shim is signed by Microsoft (shim-review process, organisation, EV
  certificate). A distro's shim only trusts that distro's binaries. Long-term goal, not
  a plan.

### Finding the ISO after the boot loader
* **Verified (Ventoy side).** Ventoy merges its own scripts into the distro's initrd, maps
  the ISO as a block device with Linux device-mapper, loads a helper kernel module if the
  kernel lacks mapping drivers, and identifies the distro from the initrd to apply
  per-distro hooks (dracut, casper, mkinitcpio differ). Windows is handled by
  injecting a program into WinPE that mounts the ISO as a virtual drive. [7]
* **Verified.** Exposing an ISO to the *firmware* as a RAM disk is only half a solution:
  the OS finds it again only through the NFIT ACPI table, needs enough contiguous RAM
  for the whole ISO, and the disk is not an El Torito CD. [8]
* **Consequence (reasoned).** A "virtual DVD for the firmware" (UEFI-app engine) solves
  stage one only. After ExitBootServices the kernel still needs the ISO; that is where
  the per-distro work lives (initrd hooks), so a new UEFI engine does **not** remove
  profiles. I withdrew my earlier claim that it would.
* **Assumed (from memory, unverified):** Debian's netinst/DVD initrd has no `iso-scan`;
  the separate `hd-media` initrd does. Fedora's installer accepts
  `inst.stage2=hd:LABEL=...:/file.iso` (already our `anaconda` profile).
* **Key observation.** GRUB already concatenates several initrds. The injection
  primitive Ventoy needs a custom build for is available to us today:
  `initrd /distro/initrd /marsa/hook.cpio`.

## 3. Options compared

| | A. Keep GRUB loopback, extend | B. New UEFI-app engine (virtual DVD) | C. systemd-boot/rEFInd menu + loaders |
|---|---|---|---|
| BIOS + UEFI + ARM64 | all three, already built | UEFI only; BIOS needs GRUB anyway | UEFI only |
| Proven today | yes (QEMU, real laptop) | no | no |
| Secure Boot | needs shim + trust decision (same for all) | needs shim + trust decision | same |
| Zero per-distro logic | no | no (kernel stage) | no |
| Debian installers / Windows | via initrd hook / wimboot | same kernel-stage hook needed | same |
| Effort / risk | moderate, incremental | very high; real-firmware quirks | high |
| Value over A | none | stage-1 only | none |

**Verdict: A.** B adds cost and risk for a benefit (firmware-visible virtual disk) that
does not touch the hard part. Revisit B only if a concrete ISO class proves
unbootable with A plus hooks.

## 4. Proposed architecture ("Marsa 1.0 foundation")

1. **GRUB stays the menu and BIOS/UEFI/ARM64 loader.** Built from source in CI,
   monolithic (no loadable modules, so lockdown never blocks `insmod`).
2. **Secure Boot as an explicit, honest trust model:**
   * pinned, **dual-signed shim** + MokManager, refreshed by `marsa update` and a CI
     job that watches for new shim releases and SBAT changes;
   * **per-stick key** generated at install (never a shared project key), Authenticode
     signing of our GRUB in pure Rust, public cert on the ESP for enrollment;
   * private key kept off the stick (local config dir) so `update` can re-sign;
   * a small original verifier module so GRUB can load ISO kernels once the user has
     enrolled the stick's key; policy setting "trust the stick" (default) vs "strict"
     (firmware policy only: signed ISOs, fewer features);
   * installer asks "use on Secure Boot machines?", explains the one-time enrollment,
     writes `READ-ME-FIRST.txt`, and `marsa trust` documents/removes the enrollment.
3. **`marsa-hook`**: one tiny static Rust program, appended to the initrd as a cpio
   archive built in pure Rust. It finds the data partition, loop-mounts the ISO with
   raw syscalls (no tools in the initrd), and hands over to the distro's own scripts.
   Per-family differences become small data fields in the profile, not code.
4. **Windows** via wimboot-style boot of `boot.wim` (open question below).
5. **Foundation quality:** stick layout version + migrations; atomic `update`; `marsa
   verify` health check; nightly CI that downloads the *latest real ISOs*, boots them
   in QEMU, and publishes a compatibility matrix in the README; fuzzing of the ISO
   reader; reproducible builds; signed releases.

## 5. Spikes (time-boxed, each ends in go / no-go)

| # | Question | How it is tested | Go if |
|---|---|---|---|
| 1 | Does GRUB built from source + shim + our verifier boot Ubuntu, Fedora, Debian and Arch kernels under Secure Boot? | QEMU with OVMF secboot firmware and Microsoft keys, Debian/Rocky shim from packages, MokManager enrollment scripted with QEMU `sendkey` | all four boot after one enrollment |
| 2 | Does `marsa-hook` start Debian netinst and DVD? | real ISOs in a GitHub-hosted runner (mirrors are blocked from my sandbox) | installer finds its media |
| 3 | Can Windows 10/11 setup start from a looped ISO? | QEMU with OVMF, real ISO on a runner | setup reaches the language screen *and* finds `install.wim` |
| 4 | ARM64 | arm64 runner, same checks | boots in emulation |

Open questions: spike 3 is genuinely uncertain (how Setup locates `install.wim` after a
wimboot start has not been studied; the page I tried to read was interrupted).
Firmware variety on real PCs can only be measured by testers.

## 6. What the user must provide

Real-hardware results from a few machines: model, Secure Boot state, outcome.

## Sources
1. Ventoy, SecureBoot.md: https://github.com/ventoy/Ventoy/blob/master/SecureBoot.md
2. "The Ventoy secure boot backdoor": https://carbophile.org/en/blog/ventoy-secure-boot
3. GNU GRUB manual, UEFI secure boot and shim: https://www.gnu.org/software/grub/manual/grub/html_node/UEFI-secure-boot-and-shim.html
4. grub-devel thread on shim_lock and LoadImage (2021-07): https://lists.gnu.org/archive/html/grub-devel/2021-07/msg00013.html
5. Red Hat, expiration of Secure Boot signing certificates 2026: https://www.redhat.com/en/blog/expiration-secure-boot-signing-certificates-2026
6. ESET, forgotten UEFI shims: https://www.welivesecurity.com/en/eset-research/forgotten-uefi-shims-undermining-secure-boot/
7. DeepWiki, Ventoy boot process: https://deepwiki.com/ventoy/Ventoy/4-boot-process
8. edk2-devel, "Cannot boot ISO on RamDisk": https://listman.redhat.com/archives/edk2-devel-archive/2020-November/027354.html

Marsa will implement all of the above from scratch. Facts and public documentation are
used; no code is copied from other projects, and anything adapted would be disclosed first.


## Decision and spike results (Secure Boot, 15 Dec 2026)

**Decision: keep the GRUB engine** and add Secure Boot to it (option A). Spike 1 answered
the main question with real Secure Boot firmware in QEMU:

| Test | Result |
|------|--------|
| Distro-built GRUB signed with our key | menu starts, then `shim_lock protocol not found`: distro GRUB needs shim |
| Upstream GRUB 2.12, `--disable-shim-lock` | `verification requested but nobody cares`: lockdown defers kernel checks and nothing approves them |
| + `patches/grub/0001-efi-owner-trust-verifier.patch` (approves exactly the file types lockdown defers) | unsigned Ubuntu kernel boots with the correct command line under Secure Boot |
| Negative control: unsigned GRUB | `Access Denied` (firmware really enforcing) |
| Microsoft-signed shim, key in MOK, patched GRUB | boots; with the key not enrolled it refuses |
| Marsa's own pure-Rust Authenticode signer instead of `sbsign` | accepted by `sbverify`, by OVMF and by shim |
| Real first-boot flow, MokManager driven by key presses | enrolling `MARSA-KEY.cer` works; same firmware variables then boot the stick |

Still open: real-hardware reports, ARM64 under Secure Boot, the Debian netinst/DVD initrd
hook (spike 2) and Windows (spike 3).
