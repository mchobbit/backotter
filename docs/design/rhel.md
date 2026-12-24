# Red Hat Enterprise Linux 10.3 on the Thinkpad (BackShot1)

BackShot1 on RHEL needs the Thinkpad (the Lenovo A100) installed the way a
person installs RHEL from the DVD: Anaconda, Installation Destination, the
disk, "Encrypt my data", Custom, LVM, "Click here to create them
automatically". `testvm/realworld/rhel-bootstrap.sh` does that hands-free
from the BackOtter rescue system. Its QEMU rehearsal is
`rhel-bootstrap-qemu.sh`; its unit tests are
`testvm/test2/tests/test_rhel_bootstrap.py`.

Status 2026-12-11: written and unit-tested only. Nothing has run on the
farm, in QEMU or on the Thinkpad; the rehearsal waits for the user's
permission, and the ISO isn't here yet.

## The release

`rhel-10.3-x86_64-dvd.iso`, sha256
`e75131f850de8baef88d3822c63abe1f66434992be168afed30506906a69ceff` (pinned in
the script and checked before anything is written).

- No Red Hat subscription registration. The install is offline from the
  DVD (BaseOS and AppStream on it). Nothing runs `subscription-manager`,
  `rhc` or any `rhsm` command, and no account name, password, organisation
  or activation key is asked for or stored anywhere (a unit test keeps those
  words out of the scripts' code).
- docs.redhat.com refuses automated fetches (403). We did not work around
  that; everything about the DVD's contents below is from experience with
  Rocky/Alma/Fedora and marked unverified.

## The method: Anaconda, booted once by the firmware

Ways we could have done it:

- **Stage the DVD's own boot on the target disk, BootNext once (chosen).**
  The script erases the target disk and makes one GPT partition, a 1 GiB ESP
  named `BKO-RHEL-INSTALL` (FAT label `BKORHELINST`). Onto it go the DVD's
  `EFI/BOOT` (shim as `BOOTX64.EFI`, `grubx64.efi`; the fallback `fb*.efi`
  removed so a stray boot can't register entries), `images/pxeboot/vmlinuz`
  and `initrd.img`, a `grub.cfg` of one entry, and a second initrd
  (`/bko-rhel/ks.img`, a newc cpio made by python3) holding the kickstart.
  The entry is the DVD's own first one ("Install") with:
  - `inst.stage2=hd:UUID=<drive fs>:<ISO path>`: dracut finds the ISO on the
    backup drive, loop-mounts it as `/run/install/repo`, and Anaconda
    installs from it as from the DVD (no `inst.repo`, no network);
  - `inst.ks=file:/bko-rhel.ks`, `inst.text`, `inst.nosave=input_ks` (no
    `/root/original-ks.cfg`; a hand install has none either);
  - the DVD's other arguments kept, `rd.live.check` dropped, and never the
    installer's sshd: no `inst.sshd` (dropped if the DVD's entry had it) and
    no `sshpw` in the kickstart. The install image (lorax's
    runtime-postinstall) gives root and a second UID 0 user, `install`,
    empty passwords, and its `sshd_config.anaconda` has
    `PermitEmptyPasswords yes`, so with `inst.sshd` anyone on the machine's
    network could log into the installer (found by the AlmaLinux session).
    The QEMU rehearsal doesn't need it either (Anaconda's log comes out
    through its virtio port, the screen by QMP), so it stays off there too,
    and the rehearsal checks that the installer's command line has no
    `inst.sshd`.

  `efibootmgr -C` creates the NVRAM entry without adding it to BootOrder, and
  `efibootmgr -n` makes it BootNext: one boot only. The script checks
  BootNext, BootOrder and the entry's PARTUUID, prints `BKO-RHEL-STAGE-OK`,
  and the person (or `systemctl reboot`) reboots. If anything fails once
  the ESP holds the installer, the script disarms it before it exits: the
  `BKO-RHEL-INSTALL` entries deleted, BootNext cleared if it named one, the
  ESP's FAT zeroed. The ESP's `\EFI\BOOT\BOOTX64.EFI` stays bootable by the
  firmware's fallback, so the stage id is single-use: `%pre` deletes it as
  soon as it has matched, and any later boot of that ESP (fallback, an
  unplanned reboot, a retry after a failed `%pre`) stops at `%pre`. To retry,
  run the script again.
- **kexec, as `alma-bootstrap.sh` does.** The rescue system has no
  kexec-tools; Alma calls `kexec_file_load(2)` through python3's ctypes. It
  writes nothing before Anaconda, which is its advantage. We chose the
  firmware boot because the installer then meets the hardware and EFI
  runtime services exactly as a DVD boot does (no kexec'd graphics or NIC,
  no doubt about efibootmgr in a kexec'd kernel), and the A100 already obeys
  BootNext (`bs1-to-stick` uses it). The price: the target disk is erased by
  this script before Anaconda runs, not by Anaconda. If the rehearsal shows
  a problem with the firmware boot, Alma's kexec is the fallback.
- **Replaying the install with `dnf --installroot`** (Kubuntu's way).
  Rejected: the rescue system has no dnf, and the point is Anaconda's own
  automatic layout, which a replay would only imitate.

Alma's session found that dracut's anaconda module
(`dev_is_on_disk_with_iso9660`) skips every partition of a disk that reads as
ISO 9660 as a whole, as mybig512 does (partitions 1-3 are the rescue image).
The same anaconda is in RHEL 10, so the script borrows Alma's fix: when the
ISO's disk probes as iso9660, the cpio also carries
`etc/udev/rules.d/61-bko-rhel-drive.rules`, which clears `ID_FS_TYPE` for
that one disk, matched by its USB serial and only if it is iso9660.

## Safety: the one disk, never the drive

The same checks as `kubuntu-bootstrap.sh`, at the same strength (the unit
tests compare the lines):

- exactly one disk with SERIAL; not USB; not the disk holding the ISO or the
  keys; not the rescue system's (`/cdrom`); nothing on it mounted, nothing
  above its partitions but LUKS mappings (closed before the erase): an
  active LVM, RAID or other device-mapper volume is refused;
- at least 64 GiB (Anaconda's layout makes `/home` only with 50 GiB spare);
- the ISO and the keys on xfs, ext4 or vfat with a unique UUID; an XFS with
  `metadir=1` is refused (RHEL 10's kernel may not mount it).

In the installer, `%pre` finds the disk again on its own: by serial, not
USB, the same size, holding neither of the drive's file system UUIDs, its
only partition the staging ESP, and carrying the random stage id the script
wrote to `/bko-rhel/stage-id` on that ESP (then deleted: one use). Only then
does it write the include
(`/tmp/bko-rhel-storage.ks`, in RAM) with:

```
ignoredisk --only-use=disk/by-id/<that disk>
zerombr
clearpart --all --initlabel --disklabel=gpt --drives=disk/by-id/<that disk>
autopart --type=lvm --fstype=xfs --encrypted --luks-version=luks2 --passphrase=<shlex-quoted>
user --name=tester --gecos=tester --groups=wheel --plaintext --password=<random 20>
```

`ignoredisk --only-use` means Anaconda never sees the USB drive as a
destination. The kickstart mounts the drive read-only (by UUID) wherever it
reads it. The installer's own mount of it for `inst.stage2=hd:`
(`/run/install/isodir`, by dracut's anaconda module) may be read-write
(unverified): `%pre` remounts it read-only when it can and logs its options
(`findmnt`); check them in the rehearsal's ks-script log. If it stays
read-write, a power-off at an Anaconda error screen can leave the drive's
file system dirty.

tester's password is written as `--plaintext`; Anaconda may keep it in
`/root/anaconda-ks.cfg` (600), beside `/root/tester-password`. The rehearsal
checks it is in no file of `/etc`, `/boot` or `/var/log`.

## What Anaconda makes

What `autopart` with "Encrypt my data" makes under RHEL 10's profile:

| | | |
|---|---|---|
| p1 | ESP, vfat | `/boot/efi`, `EFI/redhat` (shim, GRUB) |
| p2 | xfs | `/boot`, not encrypted |
| p3 | LUKS2 → LVM PV, VG `rhel` | `root` xfs `/` (at most 70 GiB), `home` xfs `/home` (the rest), `swap` |

GRUB 2 with BLS entries (`rd.luks.uuid=`, `rd.lvm.lv=`), dracut with
systemd asking through Plymouth, crypttab `luks-<UUID> UUID=<UUID> none
discard`. The rest is the stock choices: "Server with GUI" (GNOME;
Workstation if the DVD has no such environment), graphical.target (by
`xconfig --startxonboot`: text mode alone would leave multi-user.target), SELinux
enforcing, firewalld (ssh, mdns), en_US.UTF-8, US keyboard, Europe/Paris,
DHCP, `firstboot --disable`, root locked, the administrator `tester` (wheel)
with its random password in `/root/tester-password` (600).

For BackShot1, `%post --nochroot` adds root's `authorized_keys`,
`PermitRootLogin prohibit-password` in `sshd_config.d/10-backshot1.conf`,
the fixed host key, sshd and avahi-daemon enabled, then `restorecon`.
openssh-server and avahi come from the DVD, and python3, util-linux and
efibootmgr are checked installed, because bs1-adopt's `dnf install` has no
repository on an unregistered RHEL.

The last `%post` checks the layout, LUKS2, crypttab, the BLS
`rd.luks.uuid`, the EFI/redhat files and NVRAM entry, SELinux, the target,
the units and packages, and that the passphrase is in no file of `/etc`,
`/root`, `/boot` or `/var/log`, nor in the installer's `/tmp/*.log` and
journal. Anaconda copies those logs to `/var/log/anaconda` and writes
`/root/anaconda-ks.cfg` only after the last `%post`, so their sources are
checked there; `anaconda-ks.cfg` itself only by the rehearsal's no-leak
check of `/root`. The installer's runtime lacks `install`, `cmp` and
`base64` (lorax removes them), so the scripts use `cp`/`chown`/`chmod` and
python3. It then deletes the `BKO-RHEL-INSTALL` NVRAM
entries and the include, writes `/root/bko-rhel-install.log` ending
`BKO-RHEL-INSTALL-OK`, and Anaconda reboots into the new system, which asks
for the passphrase.

## Rehearsal (QEMU, on a KVM host)

```
rhel-bootstrap-qemu.sh TEST_IMG ISO WORK_DIR [PORT]
```

PORT defaults to 2998 (Alma's, Mageia's and Mocaccino's rehearsals use 2993)
and must be free at each boot. WORK_DIR is made mode 700; a pass deletes
the two disk images.

TEST_IMG from `make-img.sh --test`. The fake mybig512 is built as
`alma-bootstrap-qemu.sh` builds it: the rescue image as partitions 1-3 (so
the disk reads as ISO 9660 and the udev rule is exercised) and an XFS
partition 4 labelled mybig512. The target is a 128 GiB NVMe disk, serial
`BKORHELTEST`; OVMF Secure Boot build with an empty store (SB off), 8 GiB.
Five boots:

1. **rescue** (from the drive): staged as mybig512 is; the drive's own serial
   and an unknown serial refused, the disk still blank; then the real run
   (`BKO-RHEL-STAGE-OK`, the udev rule), the staging ESP and NVRAM checked,
   `systemctl reboot`.
2. **anaconda**: BootNext → shim → GRUB → Anaconda, nothing typed; its log
   through the virtio port; `-no-reboot`, so its reboot ends QEMU.
3. **rhel**: the passphrase typed; the layout, boot loader, SELinux, units,
   no AVC denial (`ausearch --input-logs -m AVC,USER_AVC -ts boot`), no leak of the
   passphrase or of tester's password; then BackShot1's adopt (family S),
   twice.
4. **rhel-drive**: unlocked from the drive's key file (family S).
5. **rhel-nodrive**: no drive, the passphrase typed (attended fallback).

Not run yet; it waits for the user's permission and the ISO.

## Real run (the A100)

The files on mybig512: `backshot1/rhel/rhel-bootstrap.sh`,
`backshot1/rhel/rhel-10.3-x86_64-dvd.iso`, and the usual `backshot1/keys/`.
On the rescue system, as root:

```
mkdir -p /mnt/bs1-backup && mount -t ext4 LABEL=bs1-a100 /mnt/bs1-backup
bash /mnt/bs1-backup/backshot1/rhel/rhel-bootstrap.sh S7XMNF0Y787118 \
  /mnt/bs1-backup/backshot1/rhel/rhel-10.3-x86_64-dvd.iso /mnt/bs1-backup/backshot1/keys a100
umount /mnt/bs1-backup && systemctl reboot
```

Anaconda installs (about 20-40 minutes), reboots, and the first boot asks
for the passphrase at the screen. Then `backshot1 stage`, `adopt` (family
S) and `cycle` as for Rocky and Fedora.

## BackShot1

No changes to backshot1 are expected. RHEL 10 is Rocky 10.3's and Fedora's
case: Anaconda LUKS2 + LVM + XFS, GRUB 2 BLS, dracut with systemd, SELinux
enforcing. bs1-adopt should say family S, writing crypttab's key spec
`/backshot1/keys/disk-passphrase:LABEL=mybig512` with `keyfile-timeout=30s`.

Risks to watch, none needing a change now:

- `pkg_install` (dnf) has nothing to install from; the bootstrap installs
  what adopt needs from the DVD, so adopt should find it present.
- kdump on a LUKS root may fail its service; check the first boot's failed
  units.
- The LVM devices file (`/etc/lvm/devices/system.devices`) after a restore
  (Rocky's LVM passed).
- firewalld: ssh and mdns are open already; adopt's second add is harmless.

## Unverified until the ISO exists

- `.treeinfo`: `[release] name = Red Hat Enterprise Linux`, `version =
  10.3`, `[general] arch = x86_64`.
- The DVD's `grub.cfg` first entry's shape (`linuxefi`/`linux`,
  `initrdefi`/`initrd`, `inst.stage2=hd:LABEL=...`) and `EFI/BOOT` contents.
- The comps environment ids (`graphical-server-environment`,
  `workstation-product-environment`) and the package names checked.
- `inst.stage2=hd:UUID=...:<ISO path>` and the udev rule, in RHEL's dracut.
- `inst.ks=file:/` from a second initrd given in grub.cfg.
- The include's `shlex` quoting through pykickstart.
- `%post` running after the boot loader install (NVRAM cleanup).
- That `/root/anaconda-ks.cfg` and Anaconda's logs keep neither the
  passphrase nor tester's plaintext password (the last %post fails the
  install if the passphrase is in the logs' sources; anaconda-ks.cfg only
  the rehearsal checks).
- Whether `/run/install/isodir` is mounted read-write, and whether `%pre`'s
  remount read-only succeeds.
- Anaconda's weak-passphrase policy with a 24-character passphrase.
- Whether initial-setup's EULA screen stays away with `firstboot --disable`
  and no `eula --agreed`. We deliberately do not accept Red Hat's EULA on the
  user's behalf; if the screen appears, the user accepts it once at the
  console.
- The A100 honouring BootNext for an entry outside BootOrder.
