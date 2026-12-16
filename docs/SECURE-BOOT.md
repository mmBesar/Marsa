# Secure Boot

Marsa sticks boot with Secure Boot **off or on**. This page explains what is on the stick,
what you do once per computer, and what you are trusting.

## What you do

On a computer with Secure Boot **off**: nothing. Boot the stick.

On a computer with Secure Boot **on**, approve the stick's key **once**:

1. Boot the stick. A blue screen says `Verification failed: (0x1A) Security Violation`.
   That is expected. Press Enter on **OK**.
2. **Shim UEFI key management** counts down from 10 seconds. Press any key.
3. **Enroll key from disk** → the drive **MARSAEFI** → **MARSA-KEY.cer**.
4. Optionally **View key 0**: the name should be `Marsa stick key xxxxxxxx`. Choose **Continue**.
5. **Enroll the key(s)?** starts on *No*: move down to **Yes**.
6. **Reboot**, boot the stick again: the Marsa menu appears.

The same steps are on the stick in `READ-ME-FIRST.txt` (small EFI partition). Every screen
above was checked by driving shim's MokManager in QEMU.

## How it works

```
firmware ──trusts──▶ Microsoft  ──signed──▶ shim (BOOTX64.EFI)
                                              │ trusts keys you enrolled (MOK)
                                              ▼
                      Marsa stick key ──signed──▶ grubx64.efi (Marsa's GRUB) ──▶ menu ──▶ ISO
```

* **shim** is the unmodified, Microsoft-signed shim from the distro's `shim-signed`
  package, plus its key manager `mmx64.efi`.
* **A new key is made for every stick**, in pure Rust, on the computer that creates it
  (RSA 2048). It signs Marsa's GRUB (an Authenticode signature, written from the
  specification; checked in tests with `sbverify` and by booting under Secure Boot
  firmware). The certificate is `MARSA-KEY.cer` on the stick's EFI partition.
* **The stick carries its own signing key** (`marsa/signing/` on the EFI partition), so
  `marsa update` works from any computer, with no key file to carry around. A copy is also
  kept in `~/.config/marsa/keys` (`$MARSA_KEY_DIR` to change it; under `sudo` it is still
  *your* folder). This costs no protection: Marsa's boot loader starts any kernel without
  checking it, so whoever holds the stick can already change what boots from it. Sticks made
  by an older Marsa get the key on their next `update` from the computer that made them.
* There is **no key shared between sticks**. A key that signs one stick cannot sign a
  boot loader for another, and another stick (or a malicious one) will not boot on a
  computer that only enrolled yours.

## What you are trusting

Distro kernels are signed by their distro, not by Marsa, and an ISO can be anything. So
Marsa's GRUB (built with a small patch, `patches/grub/0001-efi-owner-trust-verifier.patch`)
loads the kernels and boot files **on your stick without checking them**, when you have
enrolled the stick's key. This is the same trust model other multi-boot sticks use, minus
the shared key. In plain words:

* Enrolling the key means: "files signed by this stick's key may start on this computer".
* The ISOs are **not** verified by Secure Boot. Check ISO checksums yourself.
* Enrol the key only on computers you own or manage. Keep the stick with you.
* To remove it: `mokutil --delete MARSA-KEY.cer`, or **Delete key** in MokManager.

Marsa's GRUB reports itself to shim as component `marsa` in its SBAT data, so distro
revocations of upstream `grub` do not apply to it. This is deliberate: it is an owner-trust
build whose trust comes from your enrolled key, not from the distro's GRUB lineage.

## Limits (honest list)

* **x86_64 UEFI is tested** (QEMU with Secure Boot firmware and Microsoft keys; real
  hardware reports welcome). **ARM64** is built the same way, but its kernels must be
  loaded through the firmware, so only kernels that shim already trusts (for example
  Ubuntu's) will start under Secure Boot there. Not boot-tested yet.
* **Zero-click Secure Boot** (no enrolment) needs Marsa's own shim to be signed by
  Microsoft. That is a long process (shim-review) and not done.
* **Microsoft's 2011 signing key stopped signing in 2026.** Current shims carry the 2023
  signature, which older firmware may not know. Releases take the current distro shim so
  this stays refreshable: run `marsa update` with a newer release to get a newer shim.
* Some company-managed computers lock Secure Boot and refuse to enrol keys.
* `--secure-boot off` makes a plain stick (no shim, no key): then Secure Boot has to be
  off on the computer.

## Commands

```
marsa                                   # wizard asks; Secure Boot support is the recommended answer
marsa install /dev/sdX --secure-boot off   # plain stick
marsa update                            # keeps what the stick has, signs with its key
marsa update --secure-boot on           # makes a plain stick Secure Boot capable (new key)
marsa keys                              # list signing keys on this computer
marsa libvirt test.img --secure-boot    # VM with Secure Boot ON, to rehearse the key approval
```
