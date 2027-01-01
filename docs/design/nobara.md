# Nobara 44 on the Thinkpad (BackShot1)

2026-12-11. `testvm/realworld/nobara-bootstrap.sh` installs Nobara 44 (the
Desktop ISO of 2026-12-04, with Nobara's own Tessel desktop) on the A100 from
the rescue stick. It lays out the disk the way Nobara's own installer does
when a person picks "Erase disk" and "Encrypt system" and changes nothing
else. With `--fs btrfs` it makes the installer's btrfs layout instead
("The btrfs layout" below). Secure Boot stays off. `nobara-bootstrap-qemu.sh` rehearses the
install and BackShot1's adopt and unlock in QEMU. Unit tests are in
`testvm/test2/tests/test_nobara_bootstrap.py`.

**Status:** both layouts rehearsed in QEMU (the default PASS 2026-12-11;
btrfs with a swap file PASS 2026-12-21) and HoltTested (HoltTest1 nob3 of
the default-layout guest PASS on Chopin, 2026-12-13: fsmeta 0
differences, judge 0 of 1139 fields, the user approved the comparison;
HoltTest1 nobb1 of the btrfs guest PASS on cinqcent, 2026-12-21: fsmeta
0 differences, judge 0 of 922 fields). Not run on the A100.
G1 is fixed (bs1-luks makes Nobara family S) and G2 is fixed (bko-holt
supports Nobara 44, adversarially reviewed). The restore keeps the LVM
tags (1fc5aaa3), and the rollback reserve's raw bytes are staged by
ht1.sh and BackShot1 (02d490e4, db2c5831). The gate's hardware run is
done for both layouts, on g3 (any testbed counts, user 2026-12-14):
BackShot1 PASS with the installer's btrfs layout on 2026-12-20 ("Real run
(g3, btrfs)") and with the default layout, LVM with the 100.8 GiB
`nobara_reserve` raw volume, on 2026-12-21 ("Real run (g3, LVM)"). What
The restore-output change for nobara-updater's snapshots was approved by
the user on 2026-12-21 ("Decisions", next); one choice is still open.

## Decisions

1. **Approved by the user, 2026-12-21** ("Then I approve it.", after
   the pros and cons for the end user were set out: never worse than
   before, better where it applies; the leftover recovery entry boots
   nothing either way). The restore-output change: 7f14b913, reviewed in
   fa88f3c6 ("The btrfs layout", gaps (a) to (c)). bko-holt load no
   longer makes nobara-updater's recovery snapshots
   (`.nobara-updater/<job>/{saved,root,displaced}` in the btrfs top
   level, in no backup), which it used to make as empty snapshots of `@`;
   it says so in a note instead. Any other subvolume it makes empty gets
   a note too, `X-*` mount options no longer reach the mount stage, and
   `X-mount.subdir=` and `X-mount.idmap=` are a problem. A change to
   restore output needs the user's approval with an fsmeta/judge
   comparison. The evidence:
   - HoltTest1 nobb1 of the btrfs guest `nobara44btrfsfile` (cinqcent,
     2026-12-21, bko-holt fff23427 built from fa88f3c6): fsmeta 0
     differences (22 from the boot stage); judge: the dumps agree, 0
     differences, 25 ignored, of 922 fields; the restored disk booted by
     itself ("The farm guest", "HoltTest1 of a btrfs guest").
   - BackShot1 on g3 with the default layout (2026-12-21, the same
     bko-holt fff23427): PASS, 0 unexpected differences ("Real run (g3,
     LVM)").
   - BackShot1 on g3 with the btrfs layout (2026-12-20): PASS, but with
     bko-holt d43958bc, built before the change.
   - Not covered by any run: neither the guest nor g3's installs had
     nobara-updater snapshots (no update ran), so the not-made path
     itself is checked only by the unit tests and the scenarios
     (`holt/src/scenarios/nobara.rs`).
2. **Open, the user's choice:** whether the boot stage should delete the recovery
   entries that boot nothing after a restore
   (`/boot/loader/entries/nobara-recovery-<job>.conf`,
   `/boot/nobara-updater/<job>/`, and `nobara_fallback` in grubenv) for
   the jobs whose `root` isn't made. Today load only says to delete them
   in a note, and /boot's restore output is unchanged; deleting them
   would change it.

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

## The btrfs layout (`--fs btrfs`)

Added 2026-12-20. Installed on g3 and passed BackShot1 there the same
day ("Real run (g3, btrfs)"). On 2026-12-21 the QEMU rehearsal of
`--fs btrfs --swap file` passed ("Rehearsal" below), and so did
HoltTest1 nobb1 of the guest built with it ("The farm guest").
`nobara-bootstrap.sh --fs btrfs [--swap suspend|file] SERIAL ISO KEYS_DIR HOST`
replays what a person gets from "Erase disk" with "Encrypt system" on and
btrfs picked in the file-system drop-down, the only other choice
(`partition.conf:216`, `availableFileSystemTypes: ["ext4","btrfs"]`).
Without `--fs` the script does exactly what it did before.

**Sources:**
- The ISO's own files, unsquashed on Chopin in
  `/bkoscratch/bko-nobara-btrfs-src-20261220` (removed afterwards):
  - `usr/share/calamares/modules/{partition,mount,fstab,services-systemd}.conf`
  - `/etc/grub.d/10_linux`
  - nobara-updater's `update_recovery.py`
  - `/etc/timeshift/timeshift.json`
- The C++ code, from Nobara's rpm-sources `baseos/calamares` at cfa8fe9f
  (2026-12-09; spec Release 151, as on the ISO). That is the KaOS tarball
  b005897c with the spec's tarballs and patches 0005..0025 applied in the
  spec's order.
- The Python modules mount, fstab, grubcfg, nobaralvm, bootloader and umount
  from that tree are byte-identical to the ISO's (md5).
- kpmcore-26.08.3 from download.kde.org.

Line numbers below are from the patched tree.

**Swap choices** (`partition.conf:74-79`): `none`, `small`, `suspend` and
`file`. `initialSwapChoice: suspend` (`:157`). There is no
`swapPartitionName`.
- `--swap suspend` is the default.
- `--swap file` is the plain, offered "Swap to file".
- `small` (min(8 GiB, the ramp) × 1.1, capped at 10% of the disk) and
  `none` are not implemented. They are the same code with a smaller or no
  swap partition.

**What the installer does differently from ext4:**
- `doAutopartition` (`PartitionActions.cpp:196-207`) sets
  `nobaraLvmFileSystem` only for ext4 and xfs. So btrfs gets no LVM, no
  nobara_reserve and no rollback LV. It sets only
  `nobaraGuidedStorage=true`.
- The swap is the stock partition module's (`:177-194`, `:208-235`):
  - The partition is made only with `small` or `suspend`, and only if the
    space after the ESP is more than requiredStorage (32 GiB) + 600 MiB +
    the swap.
  - The root ends at `lastUsable − (swap/512 + 1)`, its end on 4 KiB. The
    swap runs from there to the last usable sector.
  - It is made with `createNewPartition`, so it is **not encrypted**. The
    patch's exception in `PartitionLayout.cpp:341-351` would leave a
    LinuxSwap layout entry plain too.
- `partitionLayout` (`partition.conf:375-383`): /boot is ext4, 2 GiB, and
  stays unencrypted (the same exception, `mountPoint == "/boot"`). `/` is
  100% of the rest, in the chosen file system, inside LUKS
  (`createNewEncryptedPartition`, `:354-363`).
- `layoutApply` (`PartitionCoreModule.cpp:1039-1040`) gives the root
  partition the GPT name `root`.

**Disk:**

| Partition | Size | Content | GPT name / type | Mounted at |
|---|---|---|---|---|
| p1 | 600 MiB at 2 MiB | FAT32, as for ext4 | `EFI` / C12A7328 | /boot/efi |
| p2 | 2 GiB | ext4, as for ext4, unencrypted | `boot` / 0FC63DAF | /boot |
| p3 | to the swap (or to the end) | LUKS2 (kpmcore's luksFormat, as for ext4), `luks-<UUID>`, holding btrfs | `root` / 0FC63DAF | / (`@`), /home (`@home`), and with file /swap (`@swap`) |
| p4 | `suspend` only: the suggestion, at least | linux-swap, **unencrypted**, label `swap` | none / 0657FD6D | swap |

On g3 (the same 1,000,215,216-sector disk as the A100; MemTotal
16,639,512,576 B), `suspend` gives:
- p3: 959,038,984 sectors.
- p4: from sector 964,466,184, 35,748,960 sectors (18,303,467,520 B; the
  suggestion is 18,303,463,834 B).

With `file`, p3 runs to sector 1,000,215,143.

**kpmcore's commands:**
- The root: `luks2::create` (as for ext4), then `mkfs.btrfs --force
  /dev/mapper/luks-U` (`btrfs.cpp:137-160`; no features from the layout).
  Then the label job runs `btrfs filesystem label /dev/mapper/luks-U ""`
  (`btrfs.cpp:207-210`; luks forwards it to the inner file system), and the
  check job `btrfs check` (`:131-134`).
- The swap: `mkswap DEV` (`linuxswap.cpp:78-82`), the type set by
  `sfdisk --part-type` (`sfdiskpartitiontable.cpp:170`), then `swaplabel
  --label swap` (`:119-123`). There is no check job.

**mount** (`mount/main.py:126-157`, `:280-323`; `mount.conf:50-59`,
`:108-120`):
1. The btrfs is mounted whole with
   `defaults,relatime,compress=zstd:1,discard=async,X-fstrim.notrim,x-systemd.device-timeout=0`.
2. `btrfs subvolume create` makes `/@` and `/@home`, plus `/@swap` for a
   swap file.
3. It is unmounted.
4. Each subvolume is mounted with `subvol=/@,<options>`. `/@swap` takes the
   btrfs_swap options `defaults,relatime,discard=async,X-fstrim.notrim`.
   The subvolumes come with `/`, so /home is mounted before /boot.

The live session `swapon`s p4 (`:347-353`); the script leaves that out.

**fstab module** (`fstab/main.py`):
- **The swap file** (`:336-370`, `:396-434`, `file` only): `/swap/swapfile`
  is made empty, `chattr +C +m` runs on the live system (no CoW, no
  compression), 512 MiB of zeros are written, then mode 600 and `mkswap`.
  The size is fixed and is not the RAM-based suggestion: a 512 MiB swap
  file, not one for hibernation.
- **fstab** (`:197-304`), in the partitions' disk order:
  - the ESP and /boot as for ext4;
  - one line per subvolume, named by `/dev/mapper/luks-<UUID>` (not
    `UUID=`), with options `subvol=/@,<btrfs options>` and pass 0;
  - p4 as `UUID=… swap swap defaults 0 0`;
  - the swap file as `/swap/swapfile swap swap defaults 0 0`;
  - `tmpfs /tmp` when the root's disk is an SSD. Here that disk is the
    LUKS partition's (e.g. nvme0n1), unlike ext4's `/dev/VG/root`, so an SSD
    does get the /tmp line.
- **crypttab** (`:144-185`, Nobara's `:176-178`): the padded line
  `luks-U UUID=U none luks,discard,x-initrd.attach`. Nothing rewrites it
  (nobaralvm's rewrite is LVM-only).

**The other jobs:**
- **luksbootkeyfile:** /boot is unencrypted, so it skips
  (`LuksBootKeyFileJob.cpp:286-291`). There is no `/crypto_keyfile.bin` and
  no key slot of its own.
- **dracutlukscfg** (`DracutLuksCfgJob.cpp:25-36`, `:126-157`): the root is
  LUKS, so it writes `/etc/dracut.conf.d/calamares-luks.conf` with the
  header and `install_items+=" /etc/crypttab "`. It has no swap line, since
  p4 isn't LUKS.
- **nobaralvm** (`nobaralvm/main.py:44-46`, `:134-184`):
  - create: does nothing.
  - configure: writes only `offline.json`, `storage.json` (`{"fs": "btrfs"}`)
    and `GRUB_DEFAULT=saved`.
  - No `lvmdevices`, no 90-nobara-lvm.conf, no crypttab rewrite.
  - fstrim.timer is still enabled by services-systemd. The btrfs lines
    carry `X-fstrim.notrim` and use discard=async.
- **grubcfg** (`grubcfg/main.py:164`, `:178-196`, `:224-240`, `:294-295`):
  - `GRUB_CMDLINE_LINUX_DEFAULT='quiet rhgb rd.luks.uuid=U rd.luks.options=U=discard,x-initrd.attach splash resume=UUID=<p4>'`.
    The swap file gets no `resume=`: the fstab module's swap entry isn't in
    globalstorage.
  - No `GRUB_ENABLE_CRYPTODISK`: /boot is a separate unencrypted partition.
  - The key order is the same as for ext4.
- **grub2-mkconfig:** its `10_linux` (`:69-79`, `:161-172`) adds
  `root=UUID=<btrfs UUID> ro rootflags=subvol=@` to `/etc/kernel/cmdline`
  and the BLS options. The script checks that the kernel's entry has
  `root=UUID=`, `rootflags=subvol=@` and `rd.luks.uuid=`, that
  calamares-luks.conf is there and 90-nobara-lvm.conf is not, and that there
  is no `GRUB_ENABLE_CRYPTODISK`.
- **Unchanged:** the bootloader (sb-shim), the shellprocess steps (the ESP
  stub still finds /boot's fstab line), users, SSH and the leak check.

**Nobara-specific, at run time, not at install:**
- nobara-updater's recovery (`update_recovery.py:1-4`, `:25`, `:31-115`,
  `:339`) supports "Btrfs or ext4/XFS on LVM". On btrfs it makes recovery
  snapshots at the top level, `.nobara-updater/<job>/root`, outside `@`.
  What lives there, from the ISO's `nobara_updater` package (read
  2026-12-21; the squashfs read in place in the ISO on Chopin, nothing
  kept):
  - `create_recovery` (`update_recovery.py:578-637`) takes a job ID of 32
    lowercase hex digits (`:585`), mounts the top level (`subvolid=5`) at
    `/run/nobara-updater-btrfs` (`:609-611`) and makes
    `.nobara-updater/<job>/` (a plain directory, mode 700, `:614-615`)
    holding two files, `owner.json` and `origin.json` (`:616-620`), and two
    subvolumes: `saved`, a read-only snapshot of the running root
    (`:621`, `:625`), and `root`, a writable snapshot of `saved` (`:622`,
    `:626`). In `root` it rewrites `etc/fstab` to `subvol=` that path and
    writes the marker `etc/nobara-updater-recovery.json` (`:627-629`).
  - The rollback is a boot entry, `nobara-recovery-<job>` with
    `rootflags=subvol=.nobara-updater/<job>/root` (`:278-284`, `:339`), its
    kernel and initramfs copied to `/boot/nobara-updater/<job>/`; GRUB's
    `nobara_fallback` arms it (`select_recovery`, `:640-662`).
  - Recovery finds a snapshot only by that exact path: `validate_saved_recovery`
    (`:438-494`) wants `owner.json`, `origin.json`, the marker, and `root`
    a writable subvolume. After a rollback `update_btrfs.py`
    (`MANAGED`, `:25`; `restore_root_layout`, `:334-430`) renames the
    recovered `root` to the original name and the old root to
    `.nobara-updater/<job>/displaced` (`:383`, `:414-416`), with
    `root-layout.json` beside it.
  - Once the updated (or recovered) system's boot is confirmed,
    `prune_recovery` (`:725-863`) deletes each owned job's `root`, `saved`
    and `displaced` (`:817`), its entry and its /boot directory, then the
    job directory. It returns at once when `.nobara-updater` doesn't exist
    (`:760-761`); a job directory without `owner.json` is skipped. So the
    snapshots last only from an update to its confirmed boot, or while a
    cleanup waits (a subvolume still mounted or referenced).
  - Nothing needs `.nobara-updater` to exist: `create_recovery` makes it
    with `mkdir(parents=True)`, and the cleanup does nothing without it.
- It refuses a snapshot while a swap file sits in the root subvolume. The
  installer's `@swap` layout is the one it accepts.
- Timeshift is installed, but its config has `btrfs_mode: false` and
  `do_first_run: true`: nothing is set up.
- No snapper. The 91nobara-rollback dracut module is LVM-only.

**BackShot1:**
- **Hands-free unlocking: no blocker.** /boot is unencrypted, GRUB asks for
  nothing, and there is no key file.
- bs1-luks makes it family S (dracut with GRUB-BLS): it takes
  `rd.luks.options=U=…` off `/etc/default/grub`, `/etc/kernel/cmdline` and
  the entries.
- The padded crypttab line parses, already has every option the word
  gave, and `--luks-off` restores it byte for byte. Unit tests:
  `FamilySBtrfs` in `test_nobara_bootstrap.py`.
- `rootflags=subvol=@`, `root=UUID=` and `resume=` are left alone.

**Security note (the installer's choice, kept):** with `suspend` the swap
partition is plaintext next to the encrypted root, so swapped pages and
hibernation images are unencrypted.

**bko-holt** (read-only check, 2026-12-20): nothing refuses this layout.
- Dump records the subvolumes, their properties and mounts. Load recreates
  the btrfs with its UUID and the subvolumes in ID order, mounts them with
  fstab's options minus `x-*` and `X-*`, keeps the LUKS UUID (so `luks-<UUID>`
  stays valid), and remakes p4 with its UUID and label. A btrfs-to-btrfs
  restore keeps the NOCOW swap file through rustic-bko. grub2-mkconfig
  then reproduces `rootflags=subvol=@`.
- Gaps, all fixed on os/nobara 2026-12-21 (the user's choice for (a):
  "skip + note"). The restore-output change of (a) awaits the user's
  approval; its fsmeta/judge comparison is HoltTest1 nobb1 of the btrfs
  guest (judge 0 of 922 fields); approved by the user 2026-12-21
  ("Decisions").
  - (a) **Fixed: not made.** Top-level `.nobara-updater/<job>/…`
    snapshots (after an update) are reached by no mount, so the backup
    has none of them. Load used to make them as empty snapshots of `@`
    (`root` as one of the empty `saved`), set `saved` read-only, and say
    nothing (`shared.rs`'s `plan_among` skipped them with no backup path).
    Restored, the recovery entry would have booted an empty root, and
    without `owner.json` (a top-level file, not in the backup) nobara-updater
    would never have pruned them. Now Timeshift's "not made" rule covers
    them (`NotMade` in `holt/src/load/commands.rs`):
    - matched exactly as nobara-updater names them:
      `.nobara-updater/<32 lowercase hex>/{saved,root,displaced}` in the
      top level, mounted nowhere and in no backup path
      (`nobara_updater_snapshot`). A recovery boot's `root`, mounted at /,
      is made as before (as a plain subvolume, with a note, since its
      `saved` isn't);
    - not made, nor their `.nobara-updater/<job>` directories (nothing
      needs them, see above); their IDs burnt by placeholders when a later
      subvolume needs its own; their qgroups and read-only flags left out;
    - one note, counting jobs (each holds two or three subvolumes):
      `btrfs U: N nobara-updater recovery job(s) (JOBS): their snapshots
      are not in the backup; not made`;
    - a second note for the jobs whose `root` isn't made: their entries
      `/boot/loader/entries/nobara-recovery-<job>.conf` and
      `/boot/nobara-updater/<job>/` come back with /boot and boot nothing,
      and `prune_recovery` (no `.nobara-updater`) never removes them; the
      note says to delete them and unset `nobara_fallback` in grubenv if
      set. /boot's restore output is unchanged (deleting them there would
      change it: the user's call);
    - booted into a recovery `root` (at /), a note that its entry boots the
      restored root and that an entry naming a subvolume made empty
      (the usual `@`) boots an empty root;
    - a problem if one was the default subvolume.
    Any other subvolume load still makes empty (mounted nowhere, and no
    mount of the backup's shows it: below none, or covered there by another
    mount) now gets a note too: `btrfs U: N subvolume(s) are made empty,
    the backup having none of their files (…): PATHS`, a covered one with
    where it lies and the mount that covers it. Not one the backup read
    through a mount of its own (by hand at its own path, load/unlisted.rs),
    nor that of a line that isn't mounted (its own note says so), nor one holding subvolumes
    the backup has (openSUSE's `@`, so the golden plans are unchanged; one
    that also holds files of its own is left out too, the layout can't
    tell). Its restore output is unchanged. Unit tests:
    `nobara_updater_snapshots_are_told_apart`,
    `nobara_updater_snapshots_are_not_made`,
    `nobara_updater_displaced_root_is_not_made` (after a rollback: the old
    root, ID 256, is `displaced`, its ID burnt),
    `a_hidden_subvolume_made_empty_says_what_covers_it`, and the general
    note in `timeshift_snapshots_are_not_made` and
    `a_noauto_btrfs_subvolume_shown_by_the_top_level_is_restored_from_there`
    (`load/commands/tests.rs`).
  - (b) **Fixed.** The mount-option filter (`mount_options`) dropped only
    lowercase `x-`, so `X-fstrim.notrim` reached the mount stage's
    `mount -o` (util-linux ignored it). It drops `X-*` too now: libmount
    treats both as userspace-only. Except that util-linux 2.39's
    `X-mount.subdir=` and `X-mount.idmap=` change what the mount shows:
    without them the restore would write the files at the filesystem's root
    or with unmapped owners, so an fstab line with either (`x-` too) is a
    problem (`view_options`; before, the mount stage passed them on, and
    the rescue's libmount acted on them, or ignored them if older). Unit
    tests: `mount_options_are_fstabs_without_ro_and_userspaces_own`,
    `view_options_are_those_that_change_what_a_mount_shows` and
    `fstab_view_options_are_a_problem`
    (`holt/src/load/commands/tests/mount.rs`). (`--reformat`'s
    `generic_options` still keeps only `x-*` in the restored fstab:
    `X-fstrim.notrim` is dropped there and reported, as before.)
  - (c) **Fixed.** `holt/src/scenarios/nobara.rs` covers the layout:
    GPT `EFI`, `boot`, `root`; LUKS2 with 4096-byte sectors (no token, no
    persistent flag) holding the unlabelled btrfs; fstab by
    `/dev/mapper/luks-U` with `subvol=/@` and the installer's
    `compress=zstd:1,discard=async,X-fstrim.notrim,x-systemd.device-timeout=0`;
    `@swap` at /swap with `/swap/swapfile` (`nobara44_btrfs_swap_file`) or
    the plain swap partition p4 labelled `swap` with `resume=`
    (`nobara44_btrfs_swap_partition`); and one updater job's read-only
    `saved` and its `root`. It checks the dump, `--sector-size=4096`, the
    subvolumes made (not the job's), the note, the mount options without
    `x-*`/`X-*`, mkswap's UUID and label, and no read-only flag.

**Checked by the runs** (g3 2026-12-20, the rehearsal 2026-12-21, both
`--swap file`): the live tools made a layout that passed every layout
check; `chattr +C +m` succeeded on the live kernel's btrfs (the script
stops on a failure; the rehearsal checks chattr C); `rootflags=subvol=@`
is on `/proc/cmdline` (the rehearsal checks it); the first boot opened
the root, typed.

**Still unverified:**
- `btrfs check` on the new file system (no run ran it), and mkfs.btrfs's
  defaults against what the installer's own run would give.
- That the ISO's compiled partition module matches the patched source for
  the swap and btrfs paths. Only the Python modules were compared.
- `--swap suspend`: no run has had the swap partition, so the resume from
  p4 and the rehearsal's p4 checks have not run.

The g3 run (2026-12-20) was, from the rescue (g3's disk is SATA serial
`TTSMA259LX00914`):

```
bash $d/nobara/nobara-bootstrap.sh --fs btrfs [--swap file] TTSMA259LX00914 \
    $d/nobara/Nobara-44-Desktop-2026-12-04.iso $d/keys g3
```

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
  (holt/src/load/commands.rs:11588-11618, `update_grub` and `remake_grub_cfg`), which rewrites the entries from it.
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
testvm/realworld/nobara-bootstrap-qemu.sh [--fs ext4|btrfs] [--swap suspend|file] TEST_IMG \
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

**`--fs btrfs [--swap suspend|file]`** (2026-12-21) are
nobara-bootstrap.sh's options, passed through to it; without them, or
with `--fs ext4`, the rehearsal runs exactly the commands it ran before.
With `--fs btrfs` the nobara boot checks the btrfs layout instead of the
LVM one:

- The GPT: EFI and boot as for ext4, then `root` (LUKS2, type 0fc63daf,
  4096-byte sectors). With `suspend` also p4 (no GPT name, type
  0657fd6d, swap labelled `swap`); with `file` no p4.
- Every partition's start and size, the root's and the swap's from
  `bootstrap.log`'s `plan: btrfs` line.
- No LVM: no PV, no LV, no nobara_reserve, no 90-nobara-lvm.conf.
- / and /home are `/@` and `/@home` of the unlabelled btrfs on
  `luks-<UUID>` (compress=zstd:1). The top level's subvolumes are
  exactly `@ @home`, plus `@swap` with `file`.
- The swap in use: p4, or `/swap/swapfile` on `/@swap` (512 MiB, mode
  600, chattr C).
- fstab, judged line by line: the `/dev/mapper/luks-<UUID>` subvol=
  lines with pass 0, the swap's line, and `/tmp` on a tmpfs exactly when
  the disk's `queue/rotational` is 0.
- crypttab's padded line, calamares-luks.conf, GRUB's rd.luks words
  (with `resume=` for p4 only), `root=UUID=` and `rootflags=subvol=@` on
  `/proc/cmdline`, and storage.json `{"fs": "btrfs"}`.

After adopt it expects the same record (family S, dracut). The
installer's padded crypttab line must be kept for `--luks-off`. There is
no 90-nobara-lvm.conf to clean, and no `etc/cmdline.d` file of the
initramfs may carry `rd.luks.options`. The later boots check that / is
`/@` on `luks-<UUID>`. The unit tests (`RehearsalLayout`) run these
checks on nobara-bootstrap.sh's own fstab, crypttab, GRUB defaults and
plan line. The 128 GiB disk has room for `suspend`'s swap partition.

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

**Result, 2026-12-21, `--fs btrfs --swap file`: PASS** on cinqcent
(`cmp-run.sh --reserve 11 12`, the disk on `/bkoscratch` by `DISK_DIR`),
from the committed scripts at 46b091bd and the same rescue test image
(`backotter-live-linux-dev.20261209.f5c0310-amd64.img`). 57 checks ok
over all four boots: bs1-adopt picked family S; the drive boot came up
with `UNLOCK=drive` and nothing typed; the nodrive boot took the
passphrase typed after 30 s; the passphrase is in no file. Logs: cinqcent
`~/backotter-work/nobara-wt/logs/btrfs-20261221-0623c` (the bulk
deleted). `--swap suspend` has not been rehearsed.

**A limit of the rehearsal scripts:** they need a rescue image from
before 2026-12-11, or one whose stick has a `boot.env` default. A first
attempt on 2026-12-21 with the 20261217 test image never came up on SSH:
images since the boot menu (docs/design/boot-menu.md) stop at the menu
and wait for a key, which the rehearsal doesn't send. The scripts don't
write `backotter/boot.env` on the stick they make.

## The farm guest (nobara44)

`testvm/make-nobara.sh [--fs ext4|btrfs] [--swap suspend|file] NAME ISO TEST_IMG WORK_DIR`
builds the QEMU test guest nobara44 for HoltTest. It runs the rehearsal
above in its guest mode: `NOBARA_GUEST=NAME` and `NOBARA_GUEST_SETUP=FILE`
(the farm's setup script). Without them the rehearsal is unchanged.

**`--fs` and `--swap`** (2026-12-21) are the rehearsal's, passed through
to it. NAME is fixed by the layout, so a btrfs build never overwrites
nobara44, and it is also the guest's host name:

| Options | NAME | Layout |
|---|---|---|
| none, or `--fs ext4` | `nobara44` | the default (LVM in LUKS2) |
| `--fs btrfs` (`--swap suspend`) | `nobara44btrfs` | btrfs @ and @home, swap partition vda4 |
| `--fs btrfs --swap file` | `nobara44btrfsfile` | btrfs @, @home and @swap with `/swap/swapfile`: g3's layout |

For ext4 the rehearsal is told no option, and the check boot sends the
same bytes as before (a unit test pins their sha256). For btrfs the check
boot's LVM checks are replaced by the layout's, as the rehearsal's
layout_btrfs makes them:

- / and /home are `/@` and `/@home` of the btrfs on `luks-<UUID>` (crypt,
  compress=zstd:1).
- There is no LVM: no PV, no LV, no 90-nobara-lvm.conf.
- The top level's subvolumes are exactly `@ @home`, plus `@swap` with
  `file`.
- `/proc/cmdline` has `root=UUID=<the btrfs>` and `rootflags=subvol=@`.
- The swap in use is vda4 (labelled swap, named by `resume=`), or
  `/swap/swapfile` on `/@swap` (mode 600, chattr C, with no vda4 and no
  `resume=`).
- crypttab holds the installer's padded line, its only one.

The rest of the check boot is the same for every layout. The rehearsal's
nobara boot checks the layout in full first (partition sizes, fstab, GRUB
defaults). Unit tests: `GuestLayout` (the arguments and names, the
pass-through, the ext4 bytes, the btrfs checks run against a faked
guest). **Built:** `nobara44btrfsfile` (`--fs btrfs --swap file`) on
cinqcent on 2026-12-21, in 22 min, from fa88f3c6; it stays at cinqcent
`/bkoscratch/nobara-wt/nobara44btrfsfile`, unregistered. `nobara44btrfs`
(`--swap suspend`) has not been built.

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

The guest dir holds `NAME.qcow2`, `console-passphrase`,
`root-password`, `id_ed25519`, `uefi-vars.fd` and `vm-run-options`:
`--uefi --no-secure-boot --guest-vars uefi-vars.fd --disk-serials BKONOBTEST --memory 4096`.
Unit tests: `Guest` and `GuestLayout` in `test_nobara_bootstrap.py`.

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
`~/backotter-work/vms/NAME`, so the run needs a link there to the
build, on that one host, made with the user's OK and removed after. Its
verify phase is the fsmeta/judge comparison. Registration, a vm-store
publish and the corpus dump go to the main machine after the merge.

**HoltTest1 of a btrfs guest** goes the same way; building the guest,
the link and the run each need the user's OK. A btrfs guest's name is
its own (`nobara44btrfsfile` below; `nobara44btrfs` alike), so its link
`~/backotter-work/vms/nobara44btrfsfile` never touches nobara44's.

**Result, 2026-12-21: HoltTest1 nobb1 of `nobara44btrfsfile` PASS** on
cinqcent, with bko-holt fff23427 (`build-holt.sh linux` from fa88f3c6),
ht1.sh by hand, the link made and removed as below. fsmeta: 0
differences (22 from the boot stage). Judge: the dumps agree, 0
differences, 25 ignored, of 922 fields. The restored disk booted by
itself through the source's NVRAM entry; boot state running; health OK
(`findmnt --verify`: 1 error and 1 warning, the same as on the source).
The guest has no nobara-updater snapshots (no update ran), so the
not-made path for them is covered only by the unit tests and the
scenarios (`holt/src/scenarios/nobara.rs`), not by this run. Report:
cinqcent `/bkoscratch/holttest1d/nobb1/nobara44btrfsfile/report.txt`.

The commands, on one KVM host `H` (picked with `testvm/pick-host`), from
the branch's copy. cmp-run.sh drops `TMPDIR`, so it goes in with `env`
after cmp-run's arguments. The test image is the rehearsal's (it must be
from before 2026-12-11, "Rehearsal"). On cinqcent on 2026-12-21 it was a
copy in `~/backotter-work/nobara-wt/inputs/`, taken from
`/bkoscratch/tuxedo-wt/inputs/` (no `images/linux/test/` there); check
with `ls` first:

```
# The branch's copy, on H (as for nobara44; never sync-hosts from an OS branch):
rsync -a --delete --exclude .git --exclude target ~/git/backotter-os-nobara/ "$H":backotter-work/nobara-wt/
IMG=/home/m/backotter-work/nobara-wt/inputs/backotter-live-linux-dev.20261209.f5c0310-amd64.img
ssh "$H" "ls -l $IMG"
# The guest (a QEMU run, ~31 GiB: on /bkoscratch), then the link:
ssh "$H" "mkdir -p /bkoscratch/nobara-wt/tmp && cd ~/backotter-work && WEAR_TAG=guest:nobara44btrfsfile \
    ./cmp-run.sh --reserve-ssd 40 9 env TMPDIR=/bkoscratch/nobara-wt/tmp \
    /home/m/backotter-work/nobara-wt/testvm/make-nobara.sh --fs btrfs --swap file \
    nobara44btrfsfile /bkoscratch/rebuild-inputs/nobara44/Nobara-44-Desktop-2026-12-04.iso \
    $IMG /bkoscratch/nobara-wt/nobara44btrfsfile"
ssh "$H" 'ln -sfn /bkoscratch/nobara-wt/nobara44btrfsfile ~/backotter-work/vms/nobara44btrfsfile'
# bko-holt from this branch, into /bkoscratch/nobara-wt/holt-bin:
ssh "$H" 'mkdir -p /bkoscratch/nobara-wt/holt-tmp && cd ~/backotter-work && WEAR_TAG=ht1:nobb1:build-linux \
    ./cmp-run.sh --reserve 3 4 env TMPDIR=/bkoscratch/nobara-wt/holt-tmp \
    HOLT_SRC=/home/m/backotter-work/nobara-wt/holt HOLT_OUT=/bkoscratch/nobara-wt/holt-bin \
    HOLT_LOGS=/bkoscratch/nobara-wt/holt-logs /home/m/backotter-work/nobara-wt/testvm/holttest1d/build-holt.sh linux;
  rm -rf /bkoscratch/nobara-wt/holt-tmp'
# The run:
ssh "$H" 'cd ~/backotter-work && WEAR_TAG=ht1:nobb1:nobara44btrfsfile HT_PORT=2695 HT_RAM=0 \
    HT_HOLT=/bkoscratch/nobara-wt/holt-bin/bko-holt setsid -f ./cmp-run.sh --reserve-ssd 40 5 \
    sudo -E /home/m/backotter-work/nobara-wt/testvm/holttest1d/ht1.sh nobara44btrfsfile nobb1 \
    >/bkoscratch/nobara-wt/ht1-nobb1.log 2>&1 </dev/null'
# After: the report, then the link goes.
ssh "$H" 'tail -n 1 /bkoscratch/holttest1d/nobb1/nobara44btrfsfile/report.txt; rm ~/backotter-work/vms/nobara44btrfsfile'
```

The `--reserve-ssd` sizes are guesses. ram-sizes.tsv has no row for the
guest, and the btrfs disk writes about what the ext4 one does. The run
writes a HoltTest1 row to H's Test2 ledger, but no Test2 cell plans it:
the guest is in no classes.json, spec or holds.json, and it is not
published. Its verify phase is the fsmeta/judge comparison, which needs
the user's approval as nob3's did; nobb1's was approved on 2026-12-21 ("Decisions"). bko-holt's
btrfs-in-LUKS restore (subvolumes, the swap file's NOCOW,
`rootflags=subvol=@`) is what this run checks for Nobara in QEMU. g3's
BackShot1 PASS (below) is the same layout on hardware.

## Real run (the A100)

Not done yet, and not needed for the gate (g3's runs below count). When
the user says, put `nobara-bootstrap.sh` and the ISO in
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
run `backshot1 stage` and adopt; then the cycle runs hands-free (G2 is
fixed), as on g3.

## Real run (g3, btrfs)

### The install (2026-12-20)

`nobara-bootstrap.sh --fs btrfs --swap file` (09085a2d) on g3's disk
(SATA `TTSMA259LX00914`), from the rescue stick: the Calamares 3.3.14
replay of the installer's btrfs choice. 600 MiB ESP, 2 GiB ext4 `/boot`
(not encrypted), LUKS2 with 4 KiB sectors -> btrfs (`compress=zstd:1`)
with the subvolumes `@` (`/`), `@home` and `@swap` (`/swap`, holding a
512 MiB swap file, `chattr +C +m`); no LVM, no `nobara_reserve`. The
user typed the passphrase at the first boot, the only time it was typed.
Then `backshot1 stage` and adopt: family S (dracut + systemd-cryptsetup),
unlocking from the stick's drive (`LABEL=bs1-g3`, `UNLOCK=drive`); an
unattended reboot came up without a prompt. Tools staged: bko-holt
d43958bc (built from os/nobara 09085a2d, whose `holt/` is main
a2ac113f's) and rustic-bko 7098bc27.

### BackShot1: PASS (2026-12-20)

Backup `nobara-44-20261220-183442`, by `backshot1 --on g3 cycle
--phase1 1`: phase 1 and `check --read-data` OK.

Its first round stopped at to-stick (18:43), before anything was wiped:
the drive's staged copy of `bs1-to-stick` had bit flips (`fi` read
`bi`, `/dev/null ||` read `/dev/nunl l|`, mostly in its last KiB), so
bash stopped at an unexpected EOF. They were still there after
`drop_caches`, so they were on the stick's flash, not in the page cache.
The other 22 staged scripts and the bko-holt and rustic-bko binaries
matched their sources, and the kernel log had no MCE, EDAC, USB or ext4
error. Cause unknown: the stick's flash, or the copy at stage time
(16:44). The drive was staged again and every staged file checked by
sha256 against its source (below), then the round retried with `cycle
nobara-44-20261220-183442 1 --erase-serial TTSMA259LX00914`.

Round 1 passed in 16 min: to-stick, the plan (PASS 18:58), phase 2
(18:58 to 19:08, restore `20261220-185828`, PASS), reboot, wait-host and
verify (RESULT PASS 19:11:32). Verify:

- LUKS `luks-2a0b1f09-...` was opened by the drive's key, not typed.
- The btrfs subvolumes are the baseline's three, by path and read-only
  flag (`btrfs-subvolumes-compare.txt`).
- The same swap is in use (the swap file in `@swap`).
- The package list is unchanged; firmware booted the restored ESP's
  entry; the restore's log is on the restored system.
- bs1-manifest compared 414514 files: 20 missing, 23 added, 25 changed,
  1 xattr difference, none unexpected.
- The only failed unit is `tessel-login.service`. It failed before the
  backup too (the baseline's `failed-units.txt`), so it isn't a restore
  finding.

The run's record is on Bigfoot in
`~/backotter-work/backshot1-runs/TTSMA259LX00914/nobara-44-20261220-183442/`,
the logs in `~/backotter-work/nobara-g3/` (`cycle.log`, `cycle2.log`). bs1-all's row
for it is `lib-nobara-g3` (a library row, drive unlock, no reinstall);
`bs-nobara` stays for the default layout.

### Worth watching

- **Bit flips on g3's stick.** A staged script was found corrupt on the
  drive at to-stick (18:43), with nothing in the kernel log; whether it was
  written so at stage (16:44) or changed later is unknown. Until the cause
  is known, a run on g3 should check the drive's staged files against
  their sources before it wipes anything.
  Hardware test, 2026-12-20 21:52-23:13 (user's request), from the
  restored Nobara; all passed, nothing in the kernel log:
  - the 79 staged files re-hashed (caches dropped) 3 h after the re-stage:
    unchanged;
  - 48 GiB of an AES-128-CTR stream written to the drive (26.5 min, about
    32 MB/s), read back twice with caches dropped (5.7 min each, about
    150 MB/s): both equal to the hash g3 took of what it wrote and to the
    hash Bigfoot took of the same stream on its own;
  - the stick's partitions 1-3 read raw twice: equal;
  - 2 GiB in `/dev/shm` hashed 30 times: equal;
  - `memtester 12G 1` (mlocked, 40 min; installed for the test, removed
    after): every test ok, exit 0.

  So the flip didn't reproduce: no sign of failing flash or bad RAM. Left
  open: a one-off (a write at stage time, or the USB link), or a fault
  that a full memtest86+ boot would catch (memtester can't reach the
  kernel's and the page cache's memory). Hashing the drive's staged files
  before each g3 wipe stays the guard.
- **stage doesn't refresh everything on the drive.** After the re-stage
  only `bs1-lane` and `bs1-common-freebsd` differed from the sources:
  older copies that `backshot1 stage` doesn't replace. The Linux restore
  doesn't use the drive's `bs1-lane`, so this run isn't affected. Noted
  only; stage is unchanged.

## Real run (g3, LVM)

The default layout's hardware run, 2026-12-21. Times are the testbed
log's, in UTC (CET is UTC+1).

### The install (2026-12-21)

`nobara-bootstrap.sh` with no `--fs` on g3's disk (SATA
`TTSMA259LX00914`), from the rescue stick, 05:14 to 05:31 (17 min):
600 MiB ESP, 2 GiB ext4 `/boot`, LUKS2 -> LVM, with the plan line
`plan: root=103079215104 home=279638441984 reserve=108242403328
swap=18303942656` (96 GiB root, 260.4 GiB home, 100.8 GiB
`nobara_reserve`, 17 GiB swap; 15.5 GiB of RAM). The user typed the
passphrase at the first boot, the only time it was typed. Then
`backshot1 stage` and bs1-adopt twice: family S (dracut), the second
run unchanged ("the initramfs isn't remade"); an unattended reboot came
up with `UNLOCK=drive`. Tools staged: bko-holt fff23427 (built from
os/nobara fa88f3c6 by `build-holt.sh linux` on cinqcent) and rustic-bko
7098bc27.

### BackShot1: PASS (2026-12-21)

`backshot1 --on g3 cycle --phase1 1 --erase-serial TTSMA259LX00914`.
Backup `nobara-44-20261221-070911`, phase 1 07:09 to 08:27, the
repository on Bigfoot's REST server:

- The reserve streamed from the LV straight into the repository,
  07:11 to 08:01 (100.8 GiB in 50 min, about 35 MiB/s), read once to
  its SHA-256; the file tree's backup took 4 min more, then the two
  snapshots were merged.
- `check --read-data` OK (21 min), `UNLOCK=drive`.

The drive check (46b091bd: the drive's staged files hashed against
their sources) passed before to-stick and before phase 2.

Round 1 passed in 91 min: to-stick (08:27), the plan (PASS 08:49),
phase 2 (restore `20261221-084916`, PASS 09:53), reboot, wait-host and
verify (RESULT PASS 09:58). The reserve came back through `bko-holt
raw-write`: 108242403328 bytes, 1651648 chunks written, its SHA-256
checked against the backup's `.sha256`, read-only again, its LV tag
`nobara.rollback.reserve` kept (the VG's seqno 5, as in the dump).
Verify:

- the hostname, / on the restored sda, boot state running, no unit
  failing that didn't before the backup;
- the same swap is in use;
- firmware booted the restored ESP's entry; the package list is
  unchanged; the restore's log is on the restored system;
- LUKS `luks-10aa0064-...` was opened by the drive's key, not typed;
- `bko-holt dump` works on the restored system;
- bs1-manifest: 20 missing, 24 added, 29 changed, 1 xattr difference,
  0 unexpected each.

The run's record is on Bigfoot in
`~/backotter-work/backshot1-runs/TTSMA259LX00914/nobara-44-20261221-070911/`,
the log in `~/backotter-work/nobara-g3/cycle-lvm.log`. bs1-all's row for
it is `lib-nobara-lvm-g3` (a library row, drive unlock, no reinstall,
the `raw-volume` check); `bs-nobara` stays as this layout's bootstrap.
The round's 91 min and phase 1's 78 are mostly the reserve, sent once
each way at the link's speed.
