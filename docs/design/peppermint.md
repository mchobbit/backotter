# Peppermint OS: bootstrap and BackShot1

Status 2026-12-11: release and installer checked by reading the ISOs. No
script written, nothing rehearsed, the A100 untouched.

## Goal

Install the current Peppermint OS on the Thinkpad (A100) by bootstrap, then run
BackShot1. Layout: the installer's default with encryption, Secure Boot off.

Files to write, modelled on the kubuntu ones:
`testvm/realworld/peppermint-bootstrap.sh`, `peppermint-bootstrap-qemu.sh`,
`testvm/test2/tests/test_peppermint_bootstrap.py`, this document, and one row
in `bs1-all.md`.

## Release

Both ISOs are on Clementi in `/bkoscratch/rebuild-inputs/peppermint/`, from
<https://sourceforge.net/projects/peppermintos/files/isos/XFCE/>. SHA-512 and
GPG signature are good. The key (fingerprint
`E6A2 DEB3 E61B FD14 D3A9 BD5C 8CE8 CED3 B340 6E29`) came from the same
SourceForge folder as the ISOs. SourceForge mirrors gave only 100-350 KB/s.

| | Debian edition | Devuan edition |
|---|---|---|
| File | `peppermint_debian-amd64.iso` | `peppermint_devuan-amd64.iso` |
| Built | 2026-12-05 | 2026-07-09 |
| Base | Debian 13 | Devuan 6 |
| Init | systemd only | sysvinit; runit or OpenRC can be ticked (needs network) |
| Kernel | 6.12.117 | 6.12.86 |

Both: XFCE, LightDM, initramfs-tools, GRUB 2.12, Calamares 3.3.14, live user
`pep-live`.

Recommended edition: Devuan with runit, for the coverage (Devuan with sysvinit
already has a BackShot1 row).

## The installer's encrypted default

"Erase disk" with "encrypt": 300M ESP, then one LUKS1 ext4 root holding
`/boot`. No swap.

## It cannot boot as shipped

Read from both ISOs, not yet reproduced in a VM.

1. `cryptsetup-initramfs` is not installed, and no file on either ISO provides
   a `cryptroot` hook. Nothing in the initramfs can open the root.
2. `/etc/default/grub` has no `GRUB_ENABLE_CRYPTODISK=y`, and the `grubcfg`
   module that would set it is not in the Calamares sequence. `grub-install`
   therefore refuses the encrypted `/boot`, and the custom `pep-grub-tool`
   module ignores its exit status.
3. `luksbootkeyfile` runs after `fstab`, `initramfscfg` and `initramfs`, so
   `crypttab` gets `none` with `keyscript=/bin/cat` and the initrd holds no
   key file.

Also seen: on BIOS, `pep-grub-tool` guesses the disk and can pick the live USB;
`pep-cleanup-tool` removes `sudoers.d/pep-live` while the file is
`99-pep-live`.

## Fixes a bootstrap would need

- Install `cryptsetup-initramfs` in the target (not on the ISO: network, or the
  matching `.deb`).
- Set `GRUB_ENABLE_CRYPTODISK=y`, run `grub-install --target=x86_64-efi
  --efi-directory=/boot/efi --bootloader-id=peppermint --removable`, check its
  exit status, then `update-grub`.
- Create `/crypto_keyfile.bin` (mode 600) before writing `crypttab` and before
  `update-initramfs -u -k all`.

GRUB asks for the passphrase at each boot, so BackShot1 is probably attended.

## Open

The user has not yet decided between applying these fixes and installing
without encryption. The user asked to be asked before the QEMU rehearsal, and
again before anything touches the A100.
