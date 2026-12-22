# Nobara 44 on the Thinkpad (BackShot1)

2026-12-11. `testvm/realworld/nobara-bootstrap.sh` installs Nobara 44 (the
Desktop ISO of 2026-12-04, with Nobara's own Tessel desktop) on the A100 from
the rescue stick. It lays out the disk the way Nobara's own installer does
when a person picks "Erase disk" and "Encrypt system" and changes nothing
else. Secure Boot stays off. `nobara-bootstrap-qemu.sh` rehearses the
install and BackShot1's adopt and unlock in QEMU. Unit tests are in
`testvm/test2/tests/test_nobara_bootstrap.py`.

**Status:** rehearsed (QEMU PASS, 2026-12-11) and HoltTested (HoltTest1
nob3 PASS on Chopin, 2026-12-13: fsmeta 0 differences, judge 0 of 1139
fields; the user approved the comparison), not yet run on the A100.
G1 is fixed (bs1-luks makes Nobara family S) and G2 is fixed (bko-holt
supports Nobara 44, adversarially reviewed). The restore keeps the LVM
tags (1fc5aaa3), and the rollback reserve's raw bytes are staged by
ht1.sh and BackShot1 (02d490e4, db2c5831). Next in the gate
(docs/os-branches.md): the A100 run once the user says so.

## Release and checksum

- ISO: `Nobara-44-Desktop-2026-12-04.iso`, volume id `Nobara-44`, in
  `/bkoscratch/rebuild-inputs/nobara44/` on cinqcent.
- sha256 `0d2c5426370645b6590ac785607cc9d7d858dd54385ebc4d987887af2e8124ea`.
  This matches the vendor's `.sha256sum` file next to it, and the script
  checks it. Nobara publishes no GPG signature that we found, so the
  checksum is the only check. It shows the download is intact. It does not
  prove the ISO came from Nobara.
- The live root is `LiveOS/squashfs.img`, an xz squashfs holding a plain
  root file system (not a `rootfs.img` inside it). Its os-release says
  `ID=nobara`, `VERSION_ID=44`, `ID_LIKE="rhel centos fedora"`.
- The installer is calamares-3.3.14-151.fc44 (libcalamares.so.3.3.15). Its
  source is published in github.com/Nobara-Project/rpm-sources,
  `baseos/calamares/`: the KaOS tarball at commit `b005897c`, plus patches
  0005..0025. The partitioning patches were applied to that tarball, and
  the strings they add were found in the ISO's `.so` files
  (`nobaraLvmPlan`, `rootBytes`, "Nobara LVM (system, home, rollback)",
  "%1 with LVM").
- kpmcore is libkpmcore.so.26.08.3. Its command strings match KDE's
  kpmcore-26.08.3 tarball.
- `nobaralvm/main.py` on the ISO is byte-identical to the copy read for
  this work (md5 `1054bee5…`).

## The default layout (not btrfs)

The guess was "btrfs likely". The real default is **ext4 with LVM, inside
LUKS2**:

- `partition.conf` sets `defaultFileSystemType: "ext4"`. The only other
  choice offered is btrfs.
- Nobara's patch 0013 labels the ext4 entry "ext4 with LVM", and that entry
  is pre-selected.
- For ext4 (or xfs), `doAutopartition` sets `nobaraLvmFileSystem` and
  drops the swap partition. Swap becomes a logical volume.
- btrfs (subvolumes `@` and `@home`, compress=zstd:1) is used only when a
  person picks it.

**Disk** (GPT, UEFI, 512-byte sectors; every start and end on 4 KiB, from
patch 0012):

| Partition | Start | Size | Content | GPT name | Mounted at |
|---|---|---|---|---|---|
| p1 | 2 MiB (sector 4096) | 600 MiB | FAT32 (`mkfs.fat -F32 -I`, then `fatlabel -r`: no label), type C12A7328 | `EFI` | /boot/efi |
| p2 | after p1 | 2 GiB | ext4 (`mkfs.ext4 -qF`, `e2label ""`: no label), not encrypted | `boot` | /boot |
| p3 | after p2 (sector 5427200) | to the last usable sector | LUKS2, type 0FC63DAF (sfdisk's default, not the LVM type) | `Nobara LVM (system, home, rollback)` | — |

- **Last usable sector:** N−67, rounded down so that the end sector plus
  one is a multiple of 8. On the A100's 512 GB disk (N = 1,000,215,216, the
  IDEMA size; check with `blockdev --getsz`), p3 is 994,787,944 sectors.
- **LUKS2** (kpmcore's command):
  `cryptsetup --use-random --sector-size 4096 --key-size 512 --hash sha512 --batch-mode --force-password --type luks2 luksFormat`.
  Calamares sets no `--pbkdf`, so the cipher, PBKDF and data offset are
  cryptsetup 2.8.8's defaults. That should be aes-xts-plain64, argon2id and
  16 MiB; this is inferred, not run. There is no LUKS label. The volume is
  opened as `luks-<LUKS UUID>`, then `lvm pvcreate --force` makes it a PV.
- **VG and volumes:** nobaralvm (create) makes the VG
  `nobara_<12 random hex>` with 4 MiB extents. It then creates, in this
  order:
  - `root`: ext4, label `nobara_root`, `-O metadata_csum`.
  - `home`: ext4, label `nobara_home`, `-O metadata_csum`.
  - `swap`: `mkswap -L swap`.
  - `nobara_reserve`: read-only (`--permission r --zero n --wipesignatures n`),
    tagged `nobara.rollback.reserve`, with no file system.

**Volume sizes** (`NobaraLvmLayout.h`; all in 4 MiB extents):

- swap = the partition module's suggestion for `initialSwapChoice: suspend`.
  The RAM is ramped (2×RAM up to 4 GiB, 8 GiB up to 8 GiB, otherwise the
  RAM), then multiplied by 1.1 and rounded up to an extent.
- available = p3's raw bytes − 64 MiB − swap.
- root = available × 45%, kept between 40 GiB (the floor is
  max(40 GiB, welcome.conf's `requiredStorage` 32 GiB)) and 96 GiB.
- reserve = root × 105% + 8 MiB.
- home = whatever is left. The plan is refused (the installer's Next stays
  disabled) if home would be under 4 GiB. That needs a disk of about 98 GiB
  or more.

On the A100's 512 GB disk with 8 GiB of RAM (MemTotal just under 8 GiB):

| Volume | Bytes | Size |
|---|---|---|
| root | 103,079,215,104 | 96 GiB |
| home | 288,492,617,728 | 268.68 GiB |
| nobara_reserve | 108,242,403,328 | 100.81 GiB |
| swap | 9,449,766,912 | 8.80 GiB |

docs/design/steamos.md says the A100 has 16 GB. If so, swap is 1.1 ×
MemTotal and home shrinks by the difference. The script reads MemTotal at
run time and prints the plan before it writes anything.

**What the other jobs write:**

- **fstab:** `UUID=` lines with the mount module's options: ext4
  `defaults,relatime,nodiscard`, the ESP `defaults,relatime,umask=0077`,
  swap `defaults`. There is no `/tmp` line. The fstab module's SSD test
  reads `/sys/block/root` for the root volume `/dev/VG/root`, which doesn't
  exist, so the root doesn't count as an SSD.
- **crypttab:** `luks-<U> UUID=<U> none luks,discard,x-initrd.attach`. The
  fstab module writes it padded; nobaralvm (configure) then rewrites it
  with single spaces.
- **No key file:** luksbootkeyfile and dracutlukscfg do nothing.
- **nobaralvm (configure):**
  - `lvmdevices --adddev /dev/mapper/luks-<U>` in the target. The IDNAME is
    built from the dm-crypt UUID, so the mapping must be named
    `luks-<LUKS UUID>`, as kpmcore names it.
  - `/etc/dracut.conf.d/90-nobara-lvm.conf`: the lvm, crypt and
    systemd-cryptsetup dracut modules, `dm_snapshot`, and
    `kernel_cmdline+=" rd.lvm.lv=VG/root rd.lvm.lv=VG/swap rd.luks.uuid=U rd.luks.options=U=discard,x-initrd.attach "`.
  - fstrim.timer enabled.
  - `/etc/nobara-updater/offline.json` and `storage.json`.
- **grubcfg** (overwrite true) writes `/etc/default/grub`:
  - its defaults in key order (the configuration reaches the Python as a
    QVariantMap, so sorted), not grubcfg.conf's order:
    `GRUB_DEFAULT='saved'`, `GRUB_DISABLE_RECOVERY='true'`,
    `GRUB_DISABLE_SUBMENU='true'`, `GRUB_ENABLE_BLSCFG='true'`,
    `GRUB_TERMINAL_OUTPUT='console'`, `GRUB_TIMEOUT='5'`
  - `GRUB_CMDLINE_LINUX_DEFAULT='quiet rhgb <the rd.* words> splash resume=UUID=<swap>'`
  - `GRUB_DISTRIBUTOR='Nobara'`
  - no `GRUB_ENABLE_CRYPTODISK`
- **bootloader** (sb-shim) runs `efibootmgr -c -w -L fedora -d <disk> -p <n> -l <mount point>/boot/efi/shimx64.efi`,
  then `efibootmgr -n <first of BootOrder>`, then `grub2-mkconfig` to the
  ESP. The `<disk>` is grub2-probe's output with its newline still on it
  (`check_output`), so efibootmgr most likely makes no entry at all. If it
  did make one, its path would not exist on the ESP. The script passes both
  arguments exactly as Calamares does and logs the exit code. Either way,
  the first boot comes through the ESP's fallback: `EFI/BOOT/BOOTX64.EFI`
  is shim, whose fbx64 makes the "Fedora" entry from
  `EFI/fedora/BOOTX64.CSV` and puts it first in BootOrder. With a TPM (the
  A100) fbx64 then resets, and the firmware boots that entry. Without one
  (the QEMU rehearsal) it starts the entry itself with no reset, so that
  boot's BootCurrent stays on the firmware's own disk option; only later
  boots show BootCurrent on the Fedora entry.
- **shellprocess**, in order:
  1. `kernel-install add` for both kernels (7.3.7-201.nobara and its EAC
     twin).
  2. `grub2-mkconfig`. Its `update_bls_cmdline` writes
     `/etc/kernel/cmdline` and the BLS options.
  3. `dracut -f`.
  4. The ESP's stub `EFI/fedora/grub.cfg` (search for /boot's UUID, then
     its `grub2/grub.cfg`).
  5. The steam and newinstall lines, and authselect `with-fingerprint`.
  6. With no NVIDIA GPU, the NVIDIA packages are removed and dracut is
     rerun.
  7. `kernel-manager rescue reinstall`.
  8. The EAC entry's options.
  9. `rm -Rf /home/liveuser`.
  10. `dracut --regenerate-all`.
- **Users:** tester (in users and wheel, umask 077) and a separate root
  password. Both passwords are random and kept in `/root/*-password` (mode
  600). Then `/etc/sudoers.d/10-installer`, the hostname and hosts.
- **greetd:** `config.toml` and `environments` for Tessel, with
  `agreety --cmd /usr/lib/tessel/tessel-session-launch`. The greeter user
  is displaymanager.conf's `tom_bombadil`, which doesn't exist. This is
  harmless: display-manager.service is tessel-login, not greetd.
- **Also:** the keyboard (`KEYMAP=us`, X11 `00-keyboard.conf`), locale.conf
  and `/etc/default/locale`, `/etc/timezone` with an absolute
  `/etc/localtime`, machine-id, `hwclock --systohc --utc`, the
  installer's packages removed with dnf-3, and
  `/boot/initramfs-freebsd.img` (dracut.conf's `initramfsName`, left in
  place).

Things the installer leaves behind, and the replay therefore keeps: three
stale BLS entries from the build host's machine-id, the stray
initramfs-freebsd.img, `/etc/timezone` and `/etc/default/locale`.

## How the script replays the installer

The script follows settings.conf's exec sequence in order:

partition, nobaralvm, mount, unpackfs, machineid, locale, keyboard,
localecfg, luksbootkeyfile, dracutlukscfg, fstab, nobaralvm@lvmconfigure,
shellprocess@desktop, usersq, displaymanager, networkcfg, hwclock,
services-systemd, dracut, grubcfg, bootloader, packages, shellprocess,
umount.

- **Where things run:** the ISO's tools run in a chroot of its squashfs
  under a tmpfs overlay. The live-host jobs (partitioning, LVM, rsync,
  systemd-machine-id-setup, grub2-probe, efibootmgr, nobara-desktops) run
  there. The target jobs run chrooted into the new system, with the mount
  module's extraMounts in place (/dev bound, proc, sysfs, tmpfs /run,
  /run/udev, efivarfs).
- **The ISO's own code:** the installer's Python for greetd's config and
  nobaralvm's JSON and GRUB files runs on the live root's python3.
- **No systemd upgrade:** nothing upgrades systemd in that chroot. Every
  dnf call is an offline removal (`-C --disablerepo=*`).
- **No network:** nothing needs the network.
- **The passphrase** goes only to cryptsetup's stdin. The script then
  checks that it is in no file of `/etc`, `/root` or `/boot`.

**BackShot1 additions:**

- Root login by key only (`sshd_config.d/10-backshot1.conf`).
- The fixed host key.
- sshd enabled. openssh-server is installed, but Nobara's preset leaves it
  off, so this is a change from a stock install.
- avahi, which is already enabled.
- firewalld's public zone already allows ssh and mdns.

**Where the script is not the installer:**

- The live session's `swapon` of the new swap volume is left out.
- `/etc/grub.d/30_os-prober` is made non-executable while the script
  builds, then its mode is put back. This keeps the stick and the backup
  drive out of `grub.cfg`.
- The live kernel is the EAC kernel (the ISO's pxeboot vmlinuz). Every
  dracut call Calamares makes without a kernel version gets
  `7.3.7-201.eac.nobara.fc44.x86_64` explicitly.
- MemTotal comes from the stick's kernel. On a machine with more than
  8 GiB, swap and home may differ from the live kernel's figures by a few
  MiB.
- SELinux is disabled in the image (and the kernels lack it), so the chcon
  calls are left out.
- The time zone is Europe/Paris. GeoIP would choose it on the real
  machine.
- 4Kn disks are refused. The layout's arithmetic is the one for 512-byte
  sectors.

## BackShot1

### Blockers (need the user)

**G1: family A, not S (fixed 2026-12-11, option (a)).** GRUB puts
`rd.luks.options=U=discard,x-initrd.attach` on every BLS entry and on
`/etc/kernel/cmdline`. That overrides crypttab's options, so bs1-luks used
to record `family=A`, and `backshot1 cycle` refuses an attended run.

bs1-luks now has a dracut + GRUB-BLS variant of family S. It applies when
`gen=dracut`, `/etc/default/grub` exists and `GRUB_ENABLE_BLSCFG=true`.
At adopt it removes `rd.luks.options=U=...` for the adopted volumes only
(other UUIDs' words stay) from:

- `GRUB_CMDLINE_LINUX_DEFAULT` and `GRUB_CMDLINE_LINUX` in
  `/etc/default/grub`. bko-holt load reruns `grub2-mkconfig`
  (holt/src/load/commands.rs:8549), which rewrites the entries from it.
- `/etc/kernel/cmdline`.
- the `options` lines of `/boot/loader/entries/*.conf`.
- `kernelopts` in `/boot/grub2/grubenv`, if present (padded back to its
  size).
- dracut's `kernel_cmdline` (90-nobara-lvm.conf), then the usual dracut
  remake per kernel.

The originals go to `/etc/backshot1/orig/`, and `--luks-off` puts them back
byte for byte. A second adopt changes nothing. The crypttab line must
already carry every option the words gave (Nobara's does), else it stays
family A. So does any `rd.luks.key`, `rd.luks.crypttab` or `rd.luks.options`
without a UUID. Unit tests: `AdoptGrubBls` and `GrubBlsDrop` in
`test_bs1_luks.py`, and `FamilyS` in `test_nobara_bootstrap.py`.

**G2: bko-holt refuses ID=nobara.** `SUPPORTED` in `holt/src/osrel.rs` has
no nobara row. `supported()` matches by ID, not ID_LIKE. So phase 1's dump
refuses (lib.rs:177), and so does load (load/layout.rs:288-290). The fix is
a `("nobara", "44", "Nobara 44")` row and an osrel test. That is a
`holt/src` change, so it needs the user's approval and an adversarial
review. ultramarine.md and zimaos.md record the same gap.

### Smaller points

- **G3 (checked by the rehearsal):** the initramfs's
  `etc/cmdline.d/01-default.conf` must have no `rd.luks.options` after
  adopt (see G1). systemd-cryptsetup-generator reads `/proc/cmdline`, so
  this is likely harmless either way. The no-drive boot must still prompt
  after 30 s.
- **G4 (handled in the bootstrap):** the erase and the teardown deactivate
  the volume group before `cryptsetup close`. The stick doesn't
  autoactivate LVM.
- **G5 (checked by the bootstrap):** kernel-install falls back to
  `/proc/cmdline` when there is no `/etc/kernel/cmdline`. The replay keeps
  the installer's order (grub2-mkconfig writes `/etc/kernel/cmdline` before
  kernel-install runs), and the script refuses a boot entry that carries
  the stick's words.
- **G6:** the VG name is random. holt recreates the VG under its dumped
  name and UUID, and bs1-restore releases volume groups by UUID. Nothing
  pins the name. `system.devices` stays valid as long as the LUKS UUID and
  the `luks-<UUID>` mapping name are kept. That is still unverified after
  a restore.
- **G7:** nobara_reserve is read-only and has no file system. holt puts
  read-only back after writing, and the tags come back with vgcfgrestore
  (HoltTest1 nob2 found they didn't: `vg_metadata` left every LV's tags,
  and the dump the group's, out of its metadata; fixed 2026-12-13).
  Check dump's warnings and load's plan.txt on the first backup.
  dump takes it as a raw volume ("nothing bko-holt recognises is on it"):
  a backup source at `/.bko-holt/raw/<VG>/nobara_reserve.img`, which
  nothing mounts, so the backup has to stage it. HoltTest1 nob1 (Chopin,
  2026-12-12) failed load's restore stage (exit 4, "the raw images in the
  backup couldn't be checked") because ht1.sh staged raw partitions only.
  ht1.sh now stages raw volumes too (`rawvol_source`, `rawvol_stage`).
  BackShot1 does as well (bs1-common's `rawvol_*`, README "Raw volumes").
  `unhinted_check` lets the source through. Phase 1 makes `/.bko-holt/raw`
  before the manifest. After it, phase 1 streams the LV straight into the
  repository, a snapshot of its own at `/mnt/bs1-src/.bko-holt/raw/VG/LV.img`.
  The LV is read once, to one SHA-256, and the stream must be the dump's
  size; an LV that is open or has a holder (mounted, a VM's disk, a
  dm-crypt on it) isn't streamed. The tree's backup carries the `.sha256`
  files, and the snapshots are then merged into one, which load restores
  from, unless one of them records an incomplete backup (`error_count` or
  `items_incomplete` in its summary, which the merged snapshot's new
  summary would lose; they're kept in `baseline/snapshots-premerge.json`).
  bs1-restore holds
  each restored LV to that SHA-256 before it excuses the diff's removals
  under `.bko-holt/raw`.
  bko-stick-backup streams it the same way (stick-backup.md, "Raw volumes").
- **G7, the A100 run of 2026-12-13:** phase 1 then still staged a sparse
  copy of the LV on mybig512 and backed the copy up. The reserve holds old
  LUKS ciphertext, which neither the sparse copy nor the repository can
  shrink, so the run needed about 101 GiB for the stage plus 101 GiB in the
  repository. It stopped with "the backup drive hasn't room for the backup
  with the staged raw volumes", although the preflight had passed: only the
  stage had been counted. So the LV now streams into the repository with
  nothing staged, and the preflight and phase 1 count it once at its full
  size. For a drive too small even for that, the repository can live on
  Bigfoot's rest-server instead (README "Network repository": `BACKUP_REPO`
  in bs1.conf, the login's password in the drive's `keys/rest-password`).
- **G8:** bs1-adopt falls through to `dnf install -y` for `ID=nobara`, and
  its dracut remake is per kernel. Nothing to change.
- **First boot NVRAM (A100):** the installer's efibootmgr call most likely
  makes no entry (see above), and it sets BootNext to the first BootOrder
  entry. That entry could be mybig512's. For the first boot, unplug
  mybig512 (the passphrase is typed anyway), or choose the NVMe disk in the
  F12 menu. The A100's firmware must offer the NVMe disk's fallback
  `\EFI\BOOT\BOOTX64.EFI`. OVMF does; the A100's firmware is not yet known
  to.
- **GRUB's menu shows for 5 s** (`GRUB_TIMEOUT='5'`, no auto-hide). Typed
  keys that reach it can open GRUB's editor. The rehearsal starts typing at
  45 s.

## Rehearsal (QEMU, on a KVM host)

```
testvm/realworld/nobara-bootstrap-qemu.sh TEST_IMG \
    /bkoscratch/rebuild-inputs/nobara44/Nobara-44-Desktop-2026-12-04.iso WORK_DIR [PORT]
```

Default port 3014. The setup:

- An 8 GiB guest.
- A **128 GiB** NVMe disk, serial BKONOBTEST. The installer's plan refuses
  anything under about 98 GiB; on 128 GiB, root is 52.4 GiB and home is
  9.0 GiB.
- OVMF with Secure Boot supported but off.
- A fake mybig512 drive, staged as for kubuntu: the files in
  `backshot1/nobara/`, the keys in `backshot1/keys/`.

It has four boots, as kubuntu's: rescue (the install and the teardown
checks), nobara (typed; the layout checks against the plan line in
`bootstrap.log`; then bs1-adopt twice, expecting family S), nobara-drive
(nothing typed, `UNLOCK=drive`) and nobara-nodrive (typed after 30 s). The
script's header lists every check.

After adopt it also checks that `rd.luks.options=<UUID>` is gone from
GRUB's defaults, `/etc/kernel/cmdline`, every entry, 90-nobara-lvm.conf and
the initramfs, and the drive boot checks `/proc/cmdline`. The rehearsal
needs the user's approval before it is run.

**Result, 2026-12-11: PASS** on Chopin (`cmp-run.sh --reserve 11 12`, the
stick and drive in the RAM disk, the 128 GiB disk on `/bkoscratch` by
`DISK_DIR`), from the committed scripts at d028b7e2 and the rescue test
image `backotter-live-linux-dev.20261209.f5c0310-amd64.img`. 54 checks ok
over all four boots: bs1-adopt picked `family=S generator=dracut` and the
second run changed nothing; the drive boot opened `luks-<UUID>` from the
drive with nothing typed; the nodrive boot took the typed passphrase after
the 30 s timeout; each boot came from `\EFI\fedora\shimx64.efi` with no
failed unit. Logs: Chopin `/bkoscratch/nobara-wt/logs/` (the bulk deleted).
The run needs about 31 GiB (the install about 22 GiB, the drive with the
ISO about 9 GiB), more than a 30 GiB RAM disk holds.

## The farm guest (nobara44)

`testvm/make-nobara.sh NAME ISO TEST_IMG WORK_DIR` builds the QEMU test
guest nobara44 for HoltTest. It runs the rehearsal above in its guest mode:
`NOBARA_GUEST=NAME` and `NOBARA_GUEST_SETUP=FILE` (the farm's setup
script). Without them the rehearsal is unchanged.

- The install goes onto the same 128 GiB disk (sparse, about 22 GiB
  written; the plan refuses under about 98 GiB), on virtio this time (vda,
  serial BKONOBTEST, partitions vda1 to vda3), with OVMF without Secure
  Boot and the host name NAME. The install VM keeps 8 GiB, so the volumes
  are the rehearsal's. The scratch (stick and drive, about 9 GiB) goes in
  TMPDIR, the disk in WORK_DIR.
- The nobara boot is the disk alone, the passphrase typed. The setup script
  then runs in adopt's place: root and `tester` get one password
  (`/root/root-password` and `/root/tester-password` go),
  multi-user.target becomes the default, and
  `console=tty0 console=ttyS0,115200n8 plymouth.enable=0` goes at the end
  of `GRUB_CMDLINE_LINUX_DEFAULT`, `/etc/kernel/cmdline` and every BLS
  entry's options, then `grub2-mkconfig`. So systemd-cryptsetup asks on the
  serial console, where console-boot.py types the passphrase. No drive or
  nodrive boot; the run prints `INSTALLED`.
- A check boot then boots the guest as `vm-run-options` says, with
  `--snapshot`, and checks it over SSH (`check-boot.txt`). Then the qcow2
  snapshot `fresh-install` is taken.

The guest dir holds `nobara44.qcow2`, `console-passphrase`,
`root-password`, `id_ed25519`, `uefi-vars.fd` and `vm-run-options`:
`--uefi --no-secure-boot --guest-vars uefi-vars.fd --disk-serials BKONOBTEST --memory 4096`.
Unit tests: `Guest` in `test_nobara_bootstrap.py`.

**HoltTest from this branch.** The guest is not registered in Test2 and
has no holds.json line: holds.json only holds back a guest that classes.json
and the specs already name, and registering one (classes.json family F,
guest/spec.json, holt/spec.json, estimates, ram-sizes.tsv, the
holttest1all batch, plan.py's source count, the p2 goldens, a corpus dump
or a hold) is adding a farm guest, which an OS branch doesn't do. So the
gate's HoltTest is a by-hand HoltTest1 run (`ht1.sh`, as kali's K5), from
`~/backotter-work/nobara-wt`, with a bko-holt built from this branch
(`build-holt.sh linux`, `HT_HOLT`), on /bkoscratch (`HT_RAM=0` under
`cmp-run.sh --reserve-ssd`). ht1.sh reads the guest only from
`~/backotter-work/vms/nobara44`, so the run needs a link there to the
build, on that one host, made with the user's OK and removed after. Its
verify phase is the fsmeta/judge comparison. Registration, a vm-store
publish and the corpus dump go to the main machine after the merge.

## Real run (the A100)

Not done yet. When the user says, put `nobara-bootstrap.sh` and the ISO in
`backshot1/nobara/` on mybig512, with `keys/disk-passphrase` beside the
other keys. Boot the A100 from mybig512's rescue system (the other stick
unplugged), then run as root:

```
mkdir -p /mnt/bs1-backup && mount -t ext4 LABEL=bs1-a100 /mnt/bs1-backup   # a100.conf's BACKUP_LABEL
bash /mnt/bs1-backup/backshot1/nobara/nobara-bootstrap.sh S7XMNF0Y787118 \
    /mnt/bs1-backup/backshot1/nobara/Nobara-44-Desktop-2026-12-04.iso \
    /mnt/bs1-backup/backshot1/keys a100
```

It prints the plan, then ends with `BKO-NOBARA-INSTALL-OK`. Unplug mybig512
for the first boot and type the passphrase. Then plug the drive back in and
run `backshot1 stage` and adopt. A hands-free cycle waits on G2.
