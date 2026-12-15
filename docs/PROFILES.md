# Profiles

A profile is a small TOML file telling Marsa how to recognise and boot one family of
distros. Built-in ones live in `crates/marsa-core/profiles/`; yours go in a folder passed
with `--profiles` and override built-ins with the same `id`.

```toml
id = "mydistro"
name = "My Distro live"
family = "mydistro"
priority = 70            # higher wins when several match
status = "experimental"  # supported | experimental | planned

[detect]
all = ["/mydistro"]                  # all of these paths must exist
any = ["/mydistro/vmlinuz*"]         # at least one
none = ["/casper"]                   # none may exist
label_prefix = ["MYDISTRO"]

[boot]
native_loopback = true               # prefer the ISO's own /boot/grub/loopback.cfg
kernel = "/mydistro/vmlinuz*"        # `*` in last component, `a|b` alternatives
initrd = ["/mydistro/initrd*"]       # trailing `?` marks an optional item
params = "boot=live findiso=${iso} quiet"
discover = true                       # optional, see below
```

`discover = true` (needs exactly one required `initrd` item): when the paths above
are not in the ISO, Marsa looks for a kernel (`vmlinuz*`, `bzImage*`, `linux`) and an
initrd (`initrd*`, `initramfs*`) side by side in the usual folders (`/images/pxeboot`,
`/boot`, `/boot/x86_64`, `/isolinux`, `/live`, `/casper`, ...), so a distro that moves
its files between releases keeps working. `marsa inspect` says when it had to do this.

Variables in `params`: `${iso}` `${label}` `${iso_uuid}` `${data_uuid}` `${data_label}`.
`marsa inspect file.iso` shows which profile matched and what it resolved to.
