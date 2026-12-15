# Debian 14 "forky" (testing): bootstrap and BackShot1

Status 2026-12-15: the bootstrap (`testvm/realworld/debian14-bootstrap.sh`,
`debian14-bootstrap-qemu.sh`) has been rehearsed in QEMU, and forky's
os-release was read there (assumption 1). bko-holt's support is in
(`holt/src/osrel.rs` row and `debian_forky`, load's layout check, the
`debian14` scenario). Branch `os/debian14`. Next on the gate
(docs/os-branches.md): the adversarial review of the `holt/src` change,
then HoltTest and the fsmeta/judge comparison.

## Source

| | |
|---|---|
| File | `debian-testing-amd64-netinst.iso` |
| From | <https://cdimage.debian.org/images/weekly-builds/amd64/iso-cd/> |
| Build | weekly, 2026-12-14 |
| Size | 976224256 bytes |
| SHA-256 | `99c06320d9d3cf4ffb3105511d58690a4c993644877e21233e317aef3191113a` |

The weekly builds are replaced each week, so the file is kept on the build
hosts. Its sha256 is checked against Debian's signed `SHA256SUMS` when it is
fetched; the bootstrap pins it (size and sha256).
`DEBIAN14_ISO_SHA256=SUM` makes the bootstrap (and the rehearsal, which
passes it on) take another weekly build; the size is then not checked.
The bootstrap also requires `.disk/info` to name a forky amd64 NETINST and
`dists/forky/Release` to say `Codename: forky`.

## The installer's layout

What d-i makes with manual partitioning on a GPT disk under UEFI, with
"physical volume for encryption" on p3-p5 and Secure Boot off:

| Part | Size | Holds | Mount | fstab options |
|---|---|---|---|---|
| p1 | 512 MiB at 1 MiB | ESP, FAT32 | `/boot/efi` | `umask=0077 0 1` |
| p2 | 1 GiB | ext4 (plain) | `/boot` | `defaults 0 2` |
| p3 | 40% of the middle | LUKS2 `<p3>_crypt`, XFS | `/` | `defaults 0 0` |
| p4 | 30% of the middle | LUKS2 `<p4>_crypt`, btrfs | `/home` | `defaults 0 0` |
| p5 | the rest | LUKS2 `<p5>_crypt`, ZFS pool `tank` | `/tank` | (zfs-mount) |
| p6 | 4 GiB, the last MiB left free | swap (plain) | | `sw 0 0` |

"The middle" is what lies between p2 and p6; the bootstrap wants at least
24 GiB of it. fstab names every file system by UUID, with d-i's
"was on ... during installation" comments. The mapping names are
partman-crypto's (`nvme0n1p3_crypt`). LUKS2 takes cryptsetup's defaults.
initramfs-tools' `conf.d/resume` says `RESUME=UUID=<swap>`.

- **Packages.** debootstrap's base from the ISO, then from deb.debian.org
  forky (main, contrib, non-free-firmware; `forky-security` and
  `forky-updates` when the mirror has them): linux-image-amd64 and its
  headers, cryptsetup-initramfs, systemd-cryptsetup (its own package
  since trixie, and nothing pulls it in: without its generator crypttab's
  key-file volumes never open, `/home` times out and the boot stops in
  emergency mode; rehearsal 2 found this), xfsprogs, btrfs-progs,
  grub-efi-amd64, grub-efi-amd64-signed, shim-signed, zfs-dkms,
  zfsutils-linux, the CPU's microcode, locales, console-setup, ifupdown
  with a DHCP client, sudo, task-ssh-server, and every `Priority:
  standard` package (tasksel's standard task). avahi-daemon and
  libnss-mdns for `HOSTNAME.local`.
- **GRUB.** `grub-install --target=x86_64-efi --efi-directory=/boot/efi
  --bootloader-id=debian`, then `update-grub`. shim, the signed GRUB, mm and
  the stub are in `EFI/debian`, and the NVRAM entry `debian` names
  `shimx64.efi`. No `EFI/BOOT` copy (d-i's default answer). No
  `GRUB_ENABLE_CRYPTODISK`, because `/boot` is plain. The command line is the
  stock `quiet`.
- **ZFS.** zfs-dkms builds the module for the target's kernel in the
  chroot. The pool is created by the rescue's OpenZFS (`zpool create -R`,
  default properties), limited to forky's feature set
  (`compatibility=openzfs-X.Y-linux`) when the rescue's OpenZFS is newer.
  Its cache file goes to `/etc/zfs/zpool.cache` before the export, so
  `zfs-import-cache.service` imports it after `cryptsetup.target`. No
  zfs-initramfs: it is a data pool.
- **Users.** `tester`, as d-i's user-setup makes it when the root password
  is left empty: root locked, the user in sudo and user-setup's default
  groups. The random password is in `/root/tester-password` (mode 600).
  en_US.UTF-8, Europe/Paris, US keyboard.
- **Network.** netcfg's `/etc/network/interfaces`: DHCP on the interface
  the rescue's default route uses.
- **For BackShot1.** Root logs in by key only, with the fixed host key.

## Decisions

- **debootstrap, not d-i's own run.** d-i can't run unattended from the
  rescue. Its steps are replayed with Debian's tools instead.
  base-installer's debootstrap is the ISO's own `debootstrap-udeb`, with the
  ISO's pool as the mirror. If the ISO has none, the bootstrap falls back to
  the d-i initrd's copy, then the rescue's. The ISO's `Release` is the CD's
  and is not signed by the archive, so debootstrap runs `--no-check-gpg`.
  The ISO's sha256 is the trust there. apt then checks deb.debian.org
  against the `debian-archive-keyring` that debootstrap installed.
- **One prompt.** The initramfs (cryptroot) asks for the root's
  passphrase; crypttab's key field is `none`, as d-i writes it. `/home`'s
  and tank's volumes each get a second key slot with a key file,
  `/etc/cryptsetup-keys.d/<name>_crypt.key` (512 random bytes, mode 400).
  The key file is on the encrypted root and crypttab names it.
  systemd-cryptsetup opens those volumes after the root, so nobody types
  twice.
  - No key file goes in the initramfs: `/boot` is plain, so it would lie
    in the clear. The bootstrap checks that the initramfs has none.
  - This differs from the Q4OS and Peppermint scripts. There `/boot` is
    inside LUKS and GRUB asks first.
- **Tools.** The rescue's sfdisk, cryptsetup, mkfs.\* and zpool make the
  disk, in partman's layout. d-i's udebs are not used for this.
- **Left out.** os-prober (it would list the stick), installation-report
  and popcon. `policy-rc.d` stops services from starting in the chroot; it
  is removed at the end.

## Which os-release is Debian 14

bko-holt (`holt/src/osrel.rs`) takes Debian 14 two ways:

- **Released:** `ID=debian`, `VERSION_ID="14"` (a point release by its
  major), by the `SUPPORTED` row.
- **Testing:** `ID=debian`, no `VERSION_ID`, `VERSION_CODENAME=forky`
  (`debian_forky`), at dump and in load's layout check.

Testing and unstable share base-files, so during forky's cycle sid's
os-release is the same file, "forky/sid" included; Debian never writes
`VERSION_CODENAME=sid`. Nothing in os-release tells them apart, so a sid
machine in forky's cycle is taken as Debian 14 too. Its boot path is the
same (initramfs-tools, GRUB through shim in `EFI/debian`, update-grub).
After forky's release sid says the next codename (duke) and is refused,
as is a Debian with no `VERSION_ID` and no codename, or another
release's codename with no `VERSION_ID`.

## How BackShot1 unlocks it

bs1-adopt should record **family D** (initramfs-tools' cryptroot). The
root's line gets BackShot1's keyscript after `luks,discard`, and the key
field stays `none`. `/home`'s and tank's volumes are **own** (a key file of
their own in crypttab), and adopt leaves them alone. Expected record:
`family=D generator=initramfs-tools volumes=<p3>_crypt:<UUID>:D` with
`own=<p4>_crypt:<UUID> <p5>_crypt:<UUID>`.

With the drive in, nothing is typed. Without it, the keyscript waits 30 s,
then asks.

## Rehearsal

```
debian14-bootstrap-qemu.sh TEST_IMG ISO WORK_DIR [PORT]
```

Use port 3047, NVMe serial `BKODEB14TEST`, host name `deb14test`, a 40 GiB
disk, 8 GiB of RAM, and OVMF Secure Boot with an empty store. The guest needs
QEMU's user network to reach deb.debian.org.

The rehearsal makes four boots:

- **rescue:** the install, then the teardown checks.
- **debian14:** the passphrase is typed blind through the QEMU monitor,
  because the prompt shows on the screen only. The layout is checked, then
  bs1-adopt runs twice.
- **debian14-drive:** nothing is typed; the result must be `UNLOCK=drive`.
- **debian14-nodrive:** the passphrase is typed after the 30 s wait; the
  result must be `UNLOCK=attended`, `typed`.

Run it under `cmp-run.sh --reserve 10 16` with `WEAR_TAG=debian14:rehearse`,
WORK_DIR `/mnt/bko-ram/debian14-rehearse` and
`DISK_DIR=/bkoscratch/debian14-rehearse`. Both are in
`testvm/janitor-rules.tsv`.

## Unverified assumptions

1. Verified in the rehearsal: forky's os-release says `ID=debian`,
   `VERSION_CODENAME=forky`, `PRETTY_NAME="Debian GNU/Linux forky/sid"`
   and has no `VERSION_ID`. bko-holt matches it (see "Which os-release is
   Debian 14").
2. The weekly netinst carries `debootstrap-udeb` in its pool, and its
   `forky` script works with the rescue's perl and dpkg-deb. The rescue is
   Ubuntu-based and has no debootstrap of its own.
3. The ISO's pool holds every package debootstrap's default variant needs
   for forky, as base-installer assumes.
4. forky's zfs-dkms builds against forky's kernel on the day. Testing
   sometimes carries a kernel newer than OpenZFS supports, and then the
   install stops at the dkms step.
5. The rescue's OpenZFS has the `openzfs-X.Y-linux` compatibility file for
   forky's OpenZFS, if forky's is older. An exported pool imports from the
   copied cache file under the target's own hostid.
6. Under Secure Boot, the module zfs-dkms builds (signed with DKMS's own
   MOK key, which is not enrolled) won't load. The rehearsal and the A100
   run with Secure Boot off.
7. `forky-security` and `forky-updates` exist on the mirrors. The bootstrap
   drops them in turn if `apt-get update` fails.
8. Some d-i details are recalled rather than read from the ISO's udebs:
   - partman leaves GPT partition names empty and gives LUKS partitions the
     Linux-filesystem type;
   - fstab gives XFS and btrfs pass 0;
   - partman-crypto takes cryptsetup's LUKS2 defaults;
   - apt-setup writes one-line `sources.list`.
9. The interface the rescue's default route uses keeps its name on forky's
   udev, which uses the same predictable naming. If it doesn't, the
   installed system gets no network and SSH never answers.
10. Every `Priority: standard` package installs together on the day. If one
    doesn't, the step is noted and skipped, as d-i lets the person skip it.
11. bko-holt has not been checked yet on LUKS2 under ZFS, or on restoring
    the key slots that hold `/home`'s and tank's key files. Both belong to
    the gate's bko-holt step.
