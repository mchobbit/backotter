# openKylin: bootstrap install on the A100, then BackShot1

Status (2026-12-11): research only. Nothing downloaded, no scripts written, no
rehearsal run, the A100 untouched.

## Goal

Install openKylin's current release on the Thinkpad (A100) by bootstrap, then
run BackShot1. Layout: the installer's default, with its encryption option.
Secure Boot off.

Files to add, modelled on the Kubuntu ones (docs/design/kubuntu.md):

- `testvm/realworld/openkylin-bootstrap.sh` (`SERIAL ISO KEYS_DIR HOSTNAME`,
  the same disk-serial safety checks)
- `testvm/realworld/openkylin-bootstrap-qemu.sh`
- `testvm/test2/tests/test_openkylin_bootstrap.py`
- one row of its own in docs/design/bs1-all.md

## Release and ISO

- openKylin 3.0 SP1, released 2026-11-12.
- `openKylin-Desktop-V3.0-SP1-20261110-x86_64.iso`, 7.1 GiB.
- Mirrors:
  <https://cdimage.debian.org/mirror/openkylin.top/releases/3.0-SP1/> and
  <https://mirror.sjtu.edu.cn/openkylin-cdimage/3.0-SP1/>.
- The vendor's download page (<https://www.openkylin.top/downloads/index-en.html>)
  gives MD5 `953b174011791d3c97540d8d7b87806a` for the x86 SP1 image. No SHA256
  and no signature were found. The script should check the MD5, then pin the
  SHA256 computed from the verified file.

## Installer

`kylin-os-installer`, <https://gitee.com/openkylin/kylin-os-installer>, branch
`openkylin/huanghe` (newest; changelog 0.2.2-0k1.19). The Qt GUI is a front
end: the work is done by shell scripts (`scripts/prepare/`, `scripts/in_chroot/`,
`scripts/after/`) that read `/tmp/ky-installer.cfg`. So it can be run headless,
or replayed. The driver that sequences the hooks was not read.

Everything below comes from that branch's source, read over the web. It is NOT
yet checked against the scripts on the SP1 ISO; do that first.

## Default layout, UEFI, encrypted (`encrypty=true`)

| Part | Size | Contents |
|---|---|---|
| p1 | 512 MiB | vfat `ESP`, /boot/efi |
| p2 | 2048 MiB | ext4 `SYSBOOT`, /boot, not encrypted |
| p3 | rest | LUKS, then LVM VG `kylin-vg`: LVs root, data, backup, swap |

- `cryptsetup -c aes-xts-plain64 -h sha256 -s 512 luksFormat` (an SM4 variant
  if /proc/crypto lists sm4, so check which the live kernel picks).
- Mapping name `<disk>3_crypt`; crypttab `<disk>3_crypt PARTUUID=... none luks`.
  The script writes the live system's /etc/crypttab; how it reaches the target
  was not found.
- Sizes (scripts/autopart-efi.sh), `free` = disk minus ESP, /boot, backup, swap:
  root = 60% of free, 16 GiB to 100 GiB (50% if that passes 100 GiB with free
  under 200 GiB); backup = disk/9, 16 to 100 GiB; data = free minus root; swap =
  1.2 x RAM, at most 64000 MiB.
- `virtual-machine=true` drops the backup volume. The QEMU rehearsal must
  produce the bare-metal layout.
- initramfs-tools (`MODULES=dep`, casper purged, `update-initramfs -u`), GRUB;
  30update-initramfs moves grub.cfg to /boot/loader/grub.cfg and symlinks it.
  So hands-free unlock is probably bs1-luks family D.
- Whether the GUI offers the encryption checkbox on the full-disk path was not
  checked.

## Rules

- Ask the user before downloading the ISO, before the QEMU rehearsal, and again
  before touching the A100 (many sessions want it).
- Rehearse on a host from `testvm/pick-host`, under `cmp-run.sh --reserve` in
  `/mnt/bko-ram`, from a copy in `~/backotter-work/openkylin-wt`. Check
  /bkoscratch free space before the download.
