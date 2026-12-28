# ZimaOS 1.8.1 on the Thinkpad (BackShot1)

2026-12-11. `testvm/realworld/zimaos-bootstrap.sh` installs ZimaOS 1.8.1
(IceWhale's NAS system, CasaOS's successor) on the A100 from the rescue
stick. It lays out the disk the way ZimaOS's own installer does. The result
is a stock installer-made system for BackShot1, plus an offline seed that
lets root in over SSH by key. `zimaos-bootstrap-qemu.sh` rehearses it in
QEMU. Unit tests are in `testvm/test2/tests/test_zimaos_bootstrap.py`.

**Rehearsed in QEMU on 2026-12-11 (chopin): PASS, all three boots, 52
checks** (see "Rehearsal"). bko-holt and BackShot1 support (below) is built,
and **BackShot1 passed on real hardware on 2026-12-14: g3, not the Thinkpad**
(user), see "Real run".

## The release and how it is checked

- Asset: `zimaos-x86_64-1.8.1_installer.img`, from the GitHub releases of
  IceWhaleTech/zimaos-rauc. 1,833,979,904 bytes, sha256
  `cac2fe96ef5207ee3af2cc3c947119cf4ce35356a980615e32e730c27b1b8ec8`.
  The bootstrap pins both.
- **Provenance is weak.** The sha256 is GitHub's asset digest, so it shows
  only that the file was not corrupted in transit. IceWhale signs nothing
  separately for the installer image.
- The same release's RAUC bundle (`zimaos-x86_64-1.8.1.raucb`) holds the
  same three payload hashes in its CMS-signed manifest:
  - boot.vfat `3748db54...`
  - kernel.img `6c00cb6e...`
  - rootfs `8d4c4004...`

  The manifest was read from the bundle's signature block; the bundle
  itself was not downloaded. The two assets agree.
- **The RAUC signature is not independent provenance.** The signer is
  "IceWhale Technology Development-1", issued by "IceWhale Technology OTA
  Development". The only trust anchor is the keyring inside the same
  release's rootfs (`/etc/rauc/keyring.pem`). Checking the bundle against
  it shows only that the two came from the same hands.
- The bootstrap pins and checks these, and refuses on any mismatch:
  - each payload file's size;
  - the three payload hashes, by reading p1-p3 back after the write (the
    installer's own verify_base_installation);
  - legacy-installer's sha256
    (`5a47c7b3...`), so the step-by-step replay below is of that exact
    script;
  - genimage-efi.cfg's names, GUIDs and sizes.

## The installer image

IMAGE is a GPT disk with two partitions:

- **p1 `boot`.** EF00, FAT32, label EFI. It holds GRUB (its own
  grubx64.efi/BOOTX64.EFI), `bzImage` and `rootfs.cpio.xz`. That archive
  is the installer's own root: an xz newc cpio of 2090 entries, Buildroot,
  242 MiB unpacked. It has e2fsprogs with its own `/etc/mke2fs.conf`,
  which adds orphan_file and metadata_csum_seed among others. It also has
  gdisk's sgdisk, parted's partprobe, util-linux's wipefs and blockdev,
  efibootmgr, coreutils, and busybox (gzip, sh).
- **p2 `installer-data`.** 8300, ext4, PARTUUID `3e73355f-...`. Its
  `/data` holds:
  - `boot.vfat.gz`: 128 MiB gunzipped. FAT label casaos-boot, serial
    5A49-4D41 on every install.
  - `kernel.img`.
  - `rootfs.squashfs`.
  - `data.ext4.gz`.
  - `genimage-efi.cfg` and the `*.size` sidecars.

  There is no `archive-overlay.tar`, so the "additional content" path is
  never taken.

The GUI mode is the default. It runs
`/usr/lib/zimaos-installer/legacy-installer` through
`zimaos-installer-backend --install` (`ZIMAOS_INSTALLER_BACKEND=1`). That
runs the target checks, the partitioning, the writes, the formats,
verify_base_installation and register_uefi_boot_entry.

## How the script replays the installer

The script runs the installer root's own tools. It unpacks
`rootfs.cpio.xz` into a private tmpfs with a small Python newc reader,
which leaves device nodes out and refuses any path outside the root, then
chroots into it, as Kubuntu's bootstrap chroots into the ISO's live root.
The payload is bound read-only at `/DATA`, as the installer has it, from
a read-only loop device. The steps below follow legacy-installer's line
numbers:

| Step | legacy-installer | The script |
|---|---|---|
| Payload checks | 229-297 | the same checks, plus the pins |
| Layout | 479-500, 1460-1473 | the same awk (`cfg_size`, `cfg_part_uuid`), compared against the pins |
| Capacity | 756-795 | `capacity_ok`: each partition rounded up to 2048 sectors, plus 34 sectors, plus 80 MiB |
| Clear | 1093-1095 | `wipefs --all --force`, `sgdisk --zap-all`, `sgdisk -o` |
| Partition | 1103-1112 | one `sgdisk -a 2048` call: 8 partitions, names, EF00/8300, fixed GUIDs |
| Offsets | 1117-1135 | one `sgdisk -p` read |
| Write | 529-645, 1162-1196 | `dd bs=4M iflag=fullblock oflag=seek_bytes seek=START*SECTOR conv=notrunc,fsync`, boot.vfat through `gzip -dc` (pv left out) |
| Format | 797-814, 1198-1237 | `mkfs.ext4 -L casaos-overlay -I 256 -E lazy_itable_init=0,lazy_journal_init=0` (p7), the same with `-L casaos-data -m 0` (p8) |
| Verify | 831-902 | p1-p3 read back and hashed, `sgdisk --verify`, `e2fsck -pf` on p7 and p8 |
| NVRAM | 91-162, 1258-1262 | `efibootmgr -c -d DISK -p 1 -L ZimaOS -l '\EFI\BOOT\BOOTX64.EFI'`, first in BootOrder |

The disk afterwards (every partition GUID fixed by genimage-efi.cfg):

| Partition | Name | Size | Content |
|---|---|---|---|
| p1 | casaos-boot | 128 MiB, EF00 | boot.vfat: GRUB 2.12 (unsigned), GRUB.CFG, grubenv (`ORDER=A B`, `A_OK=1`) |
| p2 | casaos-kernel0 | 24 MiB | slot A's bzImage (ext4 image) |
| p3 | casaos-system0 | 6 GiB | slot A's squashfs root (1.6 GB) |
| p4 | casaos-kernel1 | 24 MiB | slot B: empty |
| p5 | casaos-system1 | 6 GiB | slot B: empty |
| p6 | casaos-bootstate | 8 MiB | empty |
| p7 | casaos-overlay | 96 MiB | ext4: the /etc overlay (`/mnt/overlay/upper_etc`) |
| p8 | casaos-data | the rest | ext4: `/var/lib/casaos_data`, bound at `/DATA` (root's home) |

**Boot chain.**

1. GRUB loads grubenv, takes the first slot with OK=1 and TRY<3, and
   bumps its TRY. With no such slot it boots "Slot A (rescue shell)"
   (`systemd.unit=recovery.target`, console only, no sshd) if `A_OK=1`
   (EFI/BOOT/GRUB.CFG). Slot B, with `B_OK=0` after the install, is never
   picked.
2. If MACHINE_ID is empty, it adds `systemd.condition-first-boot=true`.
3. It boots `(hd,gpt2)/bzImage root=PARTUUID=8d3d53e3-... rauc.slot=A`.
4. `/sbin/init` is a bash script. Its get_device needs **exactly one**
   blkid match for that PARTUUID, so a second ZimaOS disk drops it to
   sulogin.
5. It mounts p7 and builds `/etc` as an overlay: the squashfs's `/etc` as
   the lower layer, `upper_etc` as the upper.
6. zimaos-mark-good marks the slot good once its required units are
   active.

The console is tty1 only, with nothing on serial.

**Where the script is not the installer:**

- It erases the old disk first: each partition's signatures, then the
  disk's first 4 MiB and last 1 MiB, as the other bootstraps do.
- It zeroes **p4, p5 and p6 completely**. The installer never writes them,
  so they would keep the old disk's bytes. zimaos-etc-overlay probes the
  other slot (p5 when booted from A) with `blkid -p`, and mounts any old
  squashfs it finds there.
- It refuses while any other disk carries one of the fixed GUIDs. This is
  init's get_device rule, checked before anything is written.
- It deletes NVRAM entries labelled ZimaOS, or naming the old disk's
  partitions, before `-c`. If no entry results, the script fails; the
  installer just goes on without one.
- It refuses unless Secure Boot is off, it is on the rescue stick, and
  the system booted by UEFI. It also repeats every disk check of
  kubuntu-bootstrap.sh and steamos-bootstrap.sh:
  - exactly one disk with the serial;
  - not USB, not removable;
  - not the disk holding the image or the keys, not the stick's;
  - nothing on it mounted;
  - its `/dev/disk/by-id/*_SERIAL` name (the dd writes go through it).
- `disk-passphrase` is not used: ZimaOS has no disk encryption here.
- `--detach` runs it in the background, as steamos-bootstrap.sh's does, so
  a dropped SSH connection cannot stop it halfway (the old disk already
  wiped, no NVRAM entry yet). The cheap checks run in the foreground first.
  The log, pid and exit status are in `/run/bko-zimaos-run/`, and the log
  is copied beside IMAGE at the end (`install-DATE-exitRC.log`).
- A `udevadm settle` timeout is not fatal, as in legacy-installer's own
  `|| true`; the partition checks after each call decide.
- A disk with an active swap partition is refused as "mounted" (lsblk
  shows `[SWAP]`); turn the swap off first.

## SSH (BackShot1's seed)

The image ships these SSH settings:

- **sshd is on.** OpenSSH 10.2p1, sshd.service enabled in the lower
  `/etc`. Its `ExecStartPre=ssh-keygen -A` makes any missing host keys.
- **Root can't get in.** `sshd_config` has no Include and sets
  `PermitRootLogin no`, `PasswordAuthentication yes` and `UsePAM yes`.
  Root's password field is empty and its home is `/DATA`.
- **One address is throttled.** `PerSourceMaxStartups 3`, `PerSourcePenalties
  authfail:20s noauth:10s grace-exceeded:45s max:10m min:5s`,
  `MaxStartups 10:30:20` and `MaxAuthTries 4`.

The seed is written offline, before ZimaOS ever boots. Nothing of ZimaOS
runs on the rescue.

**`/mnt/overlay/upper_etc` on p7.** All files are root-owned, in the
lower's modes. On the first boot, `zimaos-etc-overlay prepare` finds an
upper with no `.etc-state` and imports it as a legacy generation (its
comment: offline rescue tools know only the fixed `upper_etc` path). It
then rebuilds the upper as its own generation: copied, validated (passwd,
group, shadow and hostname readable), then published. The seed therefore
holds only complete regular files and directories, with no empty file, and
never `work_etc` or `.etc-state`. It contains:

- `ssh/sshd_config`: the image's file with three lines replaced in place,
  each under a `# BackShot1 (zimaos-bootstrap.sh), was: ...` comment:
  - `PermitRootLogin prohibit-password`
  - `PerSourceMaxStartups none`
  - `PerSourcePenalties no`

  They are replaced rather than added at the top because sshd keeps the
  first value of a keyword, and any later PerSourcePenalties option turns
  penalties back on. The script refuses if a key is not present exactly
  once as an active line before any Match block, or if the file has an
  Include. Lines inside a Match block are left alone.
- `ssh/ssh_host_ed25519_key{,.pub}`: the fixed host key. zimaos-etc-overlay's
  identity paths carry `ssh_host_*` across generations.
- `hostname`.
- The hidden drive ("Hiding the drive", below):
  `udev/rules.d/61-bs1-hide-drive.rules`, `backshot1/zimaos-hide-drive`, and
  `50-bs1-hide-drive.conf` in `systemd/system/zimaos-local-storage.service.d/`
  and `systemd/system/zimaos-local-storage-first.service.d/`.
- `backshot1/zimaos-first-boot-hostname` and
  `systemd/system/casaos-first-boot.service.d/50-bko-hostname.conf` (see
  "Host name").

**`/DATA/.ssh/authorized_keys` on p8.** The directory is 700 and the file
600. p8's root stays 755 root, so sshd's StrictModes accepts it.

The image's own `/root` is in the read-only squashfs and is not used.

### Hiding the drive

`zimaos-local-storage` mounts every USB partition it can read, read-write. A
testbed's drive is partition 4 of its stick (ext4, labelled `bs1-NAME`) and
holds keys and passwords, so ZimaOS must not have it.

**Tried, no effect: `USBAutoMount=False`** in `/etc/casaos/local-storage.conf`
(the vendor's own setting; 1.8.1 ships only a sample, with it empty). In the
first `G3=1` rehearsal (2026-12-13, cinqcent's
`/bkoscratch/zimaos-g3reh1-records`) 1.8.1 mounted every partition of the stick
all the same, at both boots, each at `/media/LABEL`, `/DATA/.media/LABEL` and
`/var/lib/casaos_data/.media/LABEL`, partition 4 among them. The seed no longer
has it.

**What the seed does instead: the kernel forgets the partition** (`partx -d`,
the BLKPG ioctl). The stick's table on disk is never written.

- `61-bs1-hide-drive.rules` matches a partition of a USB disk whose
  `ID_FS_LABEL` is `bs1-*`, at any event but `remove`. It sorts after
  `60-persistent-storage.rules`, whose blkid reads the label, and before
  udisks's and systemd's rules, which it tells to leave the partition alone.
  Its `RUN` program runs after udev has closed the partition. udev's sandbox
  allows the ioctl but no mount or umount, so the helper only removes.
- `zimaos-hide-drive event NAME` removes the partition. While something has it
  open the kernel says EBUSY: it tries for 5 s, as udev's or a service's look is
  short, then logs that it can't (it is mounted).
- `zimaos-hide-drive start` is the `ExecStartPre` of
  `zimaos-local-storage-first.service` (the `-init` oneshot) and
  `zimaos-local-storage.service`. It settles udev, probes each USB partition
  itself (`blkid -p`) and removes a `bs1-*` one. If none has been hidden yet, it
  looks again until the machine has been up 30 s: a stick the kernel finds only
  after the service has started would be a race. If it can't remove or read a
  partition in five tries, a second apart, it exits 1, and the unit doesn't
  start. `zimaos-local-storage` gets `TimeoutStartSec=120` for this (the image's
  default is 60 s).
- `zimaos-local-storage` also gets `RestartMode=direct`. The image's unit has
  `Restart=always`, and `zimaos.target` Requires it. In the default mode one
  failed start fails the target, and with it mark-good (`zimaos-last.service`),
  for the whole boot, even if the next start 0.1 s later is good. With `direct`
  they wait for the good one (tried with systemd 257 on stand-in units, not on
  ZimaOS). While no start is good, slot A isn't marked good, and the third such
  boot is followed by the rescue shell ("Updates", below): stop, don't restart.

A partition that comes back (a re-read of the table, the stick pulled and
plugged in) gets the same event and goes again. **There the rule races the
service**, which listens to the kernel's events itself. The rehearsal
tries it (`partx -a`, `partprobe`); if the service wins, the helper can't
remove a mounted partition, and the guard fails the boot.

A whole disk with a file system and no partition can't be hidden so. A service
that reads `/dev/sdb` itself could still read the drive.

The script refuses an image without what this needs: `partx`, `blkid`,
`udevadm`, bash, `cat`, `readlink`, `sleep` and `logger` at the paths used, the
blkid rule, the two units with 1.8.1's `ExecStart`, and no drop-in or rule of
the same name. All are in 1.8.1's squashfs (util-linux 2.41.3, systemd 258.7).

These files are in p7, so they are in the backup (p7 goes raw) and come back
with a restore: the restored ZimaOS hides the drive too.

### Host name

`first-boot.d/02-set-default-hostname` runs
`06-generate-device-info --set-default-hostname`. On a board that isn't
IceWhale's, that runs `update_hostname --force` with "ZimaOS", overriding
`/etc/hostname`. It runs on the first boot only, from
casaos-first-boot.service (`ConditionFirstBoot=yes`). Every later boot
keeps upper_etc's hostname.

The seed's drop-in adds `ExecStartPost=/bin/bash
/etc/backshot1/zimaos-first-boot-hostname`. That helper sources the
image's own 06-generate-device-info (which returns before doing anything
when sourced), then runs `update_hostname --force` with the seeded name.
It logs to `/var/log/icewhale/first-boot-hostname.log` and restarts avahi.
The bootstrap first checks that the image has the three things this
relies on.

### Updates

Updates cannot be held offline. casaos-installer.service ("Installer (and
Updater)": channel stable, cache `/var/lib/casaos_data/rauc`, mirrors on
GitHub and Aliyun) is in zimaos-mark-good's `REQUIRED_ACTIVE_UNITS`.
Masking it would stop slot A from being marked good. After three boots
A_TRY reaches 3, and since B_OK=0, GRUB boots slot A's rescue shell
(recovery.target: console only, no sshd), not slot B. A ZimaOS whose slot A
is never marked good (open question 4) shows the same thing: on the fourth
boot SSH never answers. No setting turns off its update checks. Updates install when someone clicks Update in the web
UI, or from `/DATA/.ota/offline`. bs1-common's UPDATERS already lists
`rauc`, but rauc.service (enabled, D-Bus) only installs what it is given;
casaos-installer is the service that fetches and starts updates (lack 7).

## What bko-holt and BackShot1 lack

None of this is built. Every item marked **(restore output)** changes what
a restore writes. Each such change needs the user's approval and an
fsmeta/judge comparison before it lands (CLAUDE.md, "Restore fidelity
comes first").

1. **No supported-OS row.** `holt/src/osrel.rs:174-342` (`SUPPORTED`) has
   no `zimaos` row, and `holt/src/lib.rs:177` (`check_supported`) refuses
   the dump. os-release has `ID=zimaos`, `VERSION_ID=1.8.1` and no
   `ID_LIKE`. **(restore output: the row decides what load does)**
2. **The root and /etc are invisible to the layout.**
   `holt/src/mounts.rs:72-105` lists `squashfs` and `overlay` in PSEUDO,
   so the read-only root and the `/etc` overlay say nothing about the
   layout. The system lives in two raw slots, p3 (a squashfs) and p2 (an
   ext4 image), plus grubenv's state on p1.
3. **No squashfs prober.** `holt/src/probe/mod.rs:70-92` has none, so p3
   and p5 come out as unrecognised content.
4. **No ZimaOS rule for raw partitions.** `holt/src/rawpart.rs:261-270`
   (`rule_for`) gives every OS but GNOME OS `Rule::GENERIC`, and
   `rawpart.rs:83-100` (`MADE`) decides which partitions load makes
   rather than copies. A ZimaOS rule would copy p1-p3 raw, keep p4-p6
   empty (the empty slot B and bootstate), and keep every partition GUID
   and name: GRUB.CFG and init find p3 by PARTUUID, and mnt-boot.mount
   finds p1 by the FAT label casaos-boot. **(restore output)**
5. **The data partition looks unrecognised.**
   `holt/src/load/unrecognised.rs:1-12, 56-60`: with lacks 2-3 unmet, p8
   is a filesystem mounted at `/var/lib/casaos_data` and bound at
   `/DATA`, while `/` is a squashfs, so the plan's tree looks like
   unrecognised content. **(restore output)**
6. **No ZimaOS boot step.** `holt/src/load/commands.rs:7109-7137`
   (`boot_stage`) has branches for ostree, ABRoot, snapcore, Tiny Hat,
   transactional, KDE Linux, GNOME OS and SteamOS, but not ZimaOS.
   ZimaOS would need:
   - p1 restored byte for byte, with grubenv's `ORDER`, `A_OK`/`A_TRY`
     and `MACHINE_ID` kept. A new MACHINE_ID, or an emptied one, re-runs
     first boot (the host name, `01-enable-local-services`).
   - No grub-install.
   - The NVRAM entry made as legacy-installer's register_uefi_boot_entry
     makes it.

   The mount stage (`commands.rs:6012-6060`) and the NVRAM step
   (`commands.rs:9412-9416`) assume a writable root with an fstab.
   **(restore output)**
7. **bs1-common.** `testvm/realworld/backshot1/bs1-common`:
   - `:82` REAL_FS has no squashfs.
   - `:360-403` (internal_mounts) and `:486-532` (check_coverage) will
     count `/`, `/etc` and `/DATA` wrongly.
   - `:596-657` (rawpart_stage) makes its mount point with
     `mkdir -m 700 "$d"` at `:642`, in the running root, which on ZimaOS
     is the read-only squashfs.
   - `:270` UPDATERS lacks `casaos-installer` (see "Updates").
8. **bs1-backup.** `testvm/realworld/backshot1/bs1-backup:217-221` (the
   tree for slot systems: ostree, ABRoot, SteamOS, sysupdate) and
   `:641-648` (the raw stage) have no ZimaOS case.
9. **bs1-verify.** `testvm/realworld/backshot1/bs1-verify:143-160`
   (updaters_quiet) and `:588-600` (the sysupdate slot checks) have no
   ZimaOS slot check: booted slot A, grubenv A_OK=1, the same MACHINE_ID.
10. **bs1-adopt.** `testvm/realworld/backshot1/bs1-adopt`:
    - `:44-54`: bash is there, but the system's package tools are not.
    - `:200-251` (image_system) does not know ZimaOS.
    - `:873-895` (allow_root_key_login) would write sshd_config into
      the overlay, which is fine, but the in-place throttle lines matter
      (see "SSH").
    - `:1184-1195` hard-codes `/root/.ssh`, but root's home is `/DATA`.
      The squashfs's `/root` is read-only, so adopt fails there.
11. **bs1-manifest.** `testvm/realworld/backshot1/bs1-manifest:1-90` has
    no rule for the squashfs root, for the overlay's generation dirs on
    p7 (whose names change each boot that rebuilds), or for the `/DATA`
    bind of p8.
12. **backshot1's connections.** `testvm/realworld/backshot1/backshot1:78-92`
    opens a new ssh connection per call, with no ControlMaster. Against
    the image's `PerSourceMaxStartups 3` and PerSourcePenalties this
    would stall. The seed lifts both; a ZimaOS that resets sshd_config
    would bring them back.

## Plan for BackShot1 and bko-holt (2026-12-12, waiting for the user's approval)

Modelled on three supports: GNOME OS's raw partitions (`holt/src/rawpart.rs`
`mark_with`, `rawpart-stage`, `load::rawvol`, bs1-common `rawpart_stage`) for
p1-p6; Puppy's tree with no `/` (`holt/src/puppy.rs`, `load/puppy.rs`,
BackShot1's scratch tmpfs) for p7 and p8; SteamOS's and sysupdate's slot
records (`bs1-steamos`, `bs1-sysupdate` record and boot-check) for the checks.

Danger today: none. `ID=zimaos` has no SUPPORTED row, so `check_supported`
refuses the dump and bs1-backup stops. The danger is landing the row alone:
the generic path would see no `/` (squashfs is PSEUDO, `mounts.rs:101`),
format p1 as a new FAT with no grubenv, restore p2's ext4 as files, refuse
p3 as unrecognised and want an fstab. So the row lands in the same commit
as the module, reached only through `zimaos::live`/`offline`.

**Step 0 (QEMU facts, before any code).** Add to the rehearsal's facts:
`findmnt` of every mount (is `/mnt/boot` rw, is p2 mounted, where `/var`
lives), `command -v python3 findmnt lsblk blkid getfattr unsquashfs`,
`ls -la /mnt/overlay /mnt/overlay/.etc-state`, and who writes grubenv. Read
`zimaos-etc-overlay` from the 1.8.1 squashfs: does it compare inode or
device numbers? That settles most of open question 6 without a restore.

**Step 0 results (2026-12-12, rehearsal PASS on chopin with the Dec 12
test image; records in chopin's `/bkoscratch/zimaos-step0`):**
- **p7 and question 6, from zimaos-etc-overlay's source**
  (`/usr/libexec/zimaos-etc-overlay`, Python, sha256 2dabcd51...). Its
  `.etc-state/state.json` keeps the active generation's `upper_etc` inode
  (27 here). At boot, `prepare` compares it with `upper_etc`'s inode; a
  different one is taken as "offline rescue tools" replaced it: the upper
  is adopted as a legacy generation and a new one is built, validated and
  published (the path the seed takes on the first boot). So a file-level
  restore of p7 always causes one rebuild on the first restored boot; a raw
  p7 does not. It also hashes the squashfs's inode numbers
  (`lower_identity`), which a raw p3 keeps.
- **`/mnt/boot` (p1) is mounted read-write, `sync`,** for the whole run. A
  live dump needs it remounted read-only (decision 3).
- **p2 is a squashfs** (`casaos-kernel0`, 24 MiB), not ext4, and is not
  mounted.
- **`/var` is a tmpfs.** p7 also holds `var/lib/rauc` and
  `var/lib/zerotier-one` (bind mounts of p7 subdirs). p8 holds `/DATA`,
  `/var/lib/casaos_data` and binds of its hidden dirs: `.log` (`/var/log`),
  `.docker`, `.casaos`, `.icewhale`, `.libvirt`, `.bluetooth`,
  `.extensions`, `.crash/coredump`.
- **Tools on ZimaOS:** python3, perl, rsync, getfattr/setfattr, unsquashfs,
  sgdisk, sfdisk, efibootmgr, e2fsck, fsck.vfat, rauc. Decision 7 is moot:
  BackShot1 needs no tools root.
- zimaos-mark-good and zimaos-etc-overlay are not under those unit names
  (`systemctl cat` found none); mark-good writes grubenv with
  `grub-editenv` at the path in `/etc/rauc/system.conf`.

bko-holt (`holt/src`; changes restore output, so approval plus an
fsmeta/judge comparison):
1. `zimaos.rs` (new). Detection live: os-release `ID=zimaos`, `/` a squashfs
   on `casaos-system0` or `casaos-system1`, the cmdline's `rauc.slot=`
   agreeing with `root=PARTUUID=`. Offline: the eight `casaos-*` names,
   GUIDs and types, os-release from p3 by `unsquashfs -cat` (as Tiny Hat).
   `boot.zimaos` in the layout: the slot; grubenv's ORDER, A/B_OK, A/B_TRY
   and MACHINE_ID, read from p1 with `crate::fatfs` and
   `snapcore::parse_grubenv`, without mounting; the PARTUUIDs GRUB.CFG
   names; the FAT serial and label; whether `upper_etc`, `work_etc` and
   `.etc-state` exist. Refused: a layout other than the installer's eight;
   p1 mounted read-write; p2-p6 mounted read-write (a read-only mount is
   fine: `/` is the booted slot's squashfs, and zimaos-etc-overlay mounts
   the other slot's read-only); offline, a `dump --disk` given another
   disk beside ZimaOS's (`other_disk`: it would be left out of the backup
   without a word; dump the ZimaOS disk alone). A disk is ZimaOS's by the
   fixed PARTUUIDs only; a casaos-* GPT name with PARTUUIDs of its own is
   just another disk. The osrel row
   `("zimaos", "1", "ZimaOS 1.8")`, with a `check_supported` clause for
   1.8.x only.
2. p1-p6 raw, by name and fixed GUID, through `rawpart::mark_with` and a
   ZimaOS rule (`report.rs:2360`; `rule_for` and `MADE` unchanged). p1 raw
   though vfat (grubenv, GRUB files and the FAT serial byte for byte), p2
   (`casaos-kernel0`) a 24 MiB squashfs, not ext4 (step 0), p3 the squashfs, p4-p6 raw too (zeros stage sparse; a
   filled slot B is kept). No squashfs prober: the rule goes by name, so
   other systems' dumps don't change. **(restore output)**
3. p7 and p8 as files, from where ZimaOS mounts them (`/mnt/overlay`,
   `/var/lib/casaos_data`; `/DATA` is its alias); no `/` in the tree.
   Offline through holt's `ro-mount`, as SteamOS. The upper's whiteouts and
   `trusted.overlay.*` xattrs kept as Puppy's; `work_etc` restored empty.
   **(restore output)**
4. `load/zimaos.rs` (new). The GPT exact (names, types, fixed PARTUUIDs,
   numbers, starts). p7's ext4 made with the dump's UUID, label and
   features. p1-p7 sizes exact; only p8 may change size, and only under
   `--fit-largest`/`--fit`. Refused: `--new-uuids`; a target too small; any
   other disk carrying one of the fixed PARTUUIDs (init would drop to
   sulogin). The mount stage puts p7 at `mnt/overlay` and p8 at
   `var/lib/casaos_data`, with no fstab (`commands.rs:6340` own_tree;
   `load/unrecognised.rs:84` own_tree learns ZimaOS). **(restore output)**
5. Boot stage: one early `if let` in `boot_stage` (`commands.rs:7458`).
   Regenerates nothing (no chroot, grub-install or initramfs). Checks the
   restored grubenv keys and GRUB.CFG's `root=PARTUUID` against the dump.
   NVRAM as register_uefi_boot_entry: `efi-dedupe --label ZimaOS`, then
   `efibootmgr -c -d TGT -p 1 -L ZimaOS -l '\EFI\BOOT\BOOTX64.EFI'`, first.
   MACHINE_ID kept, so no first boot. The log on p8 (`.bko-holt/`), never in
   `upper_etc`. **(restore output)**
6. `scenarios/zimaos.rs`: live and offline dumps and plans, every refusal.
   `source open` refuses ZimaOS and points at `dump --disk`, as for Puppy.

Live or offline: p2-p6 are not written while ZimaOS runs, and p1 only at
boot (GRUB's TRY, mark-good). A live dump is sound with `/mnt/boot`
read-only for the run; `rawpart-stage` still fails if an image changed
since the dump. p7 stays files, as every live rw filesystem in BackShot1.

BackShot1 scripts (`testvm/realworld/backshot1`), built after Puppy's
BackShot1 commit (7e80f3c7) reaches origin/main, reusing `puppy_scratch`:
- bs1-common: `is_zimaos` and its `root_mount`; TREE and RO_MOUNTS in a
  scratch tmpfs, so `rawpart_stage` no longer makes its dir in the
  read-only `/`; `internal_mounts` and `check_coverage` from the layout,
  raw partitions counted; `distro_name` zimaos-1.8.1; the package list is
  os-release plus RAUC's slot status.
- Updates: casaos-installer stays out of UPDATERS (always active).
  `zimaos_hold_updates` waits for this boot's mark-good, checks rauc idle
  and `/DATA/.ota/offline` empty, then stops and runtime-masks
  casaos-installer and rauc; `updaters_quiet` judges them by install lines.
- bs1-backup: preflight from the dump; efivarfs mounted; `/mnt/boot`
  read-only for the run and back after; the slots recorded; fails if
  grubenv or the slot moved during the run.
- `bs1-zimaos` (new, after bs1-sysupdate): `record` (slot, grubenv keys,
  p1 files' SHA-256, PARTUUIDs, names, types, FAT serial and label,
  cmdline) and `boot-check` (slot A, A_OK=1, A_TRY=0 after mark-good, the
  same MACHINE_ID, B_OK as before).
- bs1-verify: p2-p6 by SHA-256; p1 by its files (grubenv changes at each
  boot); BootCurrent with efivarfs mounted; the log on p8.
- bs1-adopt: ZimaOS in `image_system` (installs nothing, names what is
  missing); root's key in root's home from `getent passwd root` (`/DATA`);
  the seed's in-place sshd_config lines kept.
- bs1-manifest: p7 and p8 paths mapped to the running ones; churn:
  `.etc-state` generations, `work_etc`, casaos logs, docker under `/DATA`.
- bs1-restore: a tree with no `/`, as Puppy's.

Tests: `zimaos-restore-qemu.sh`, from the bootstrap rehearsal's disk after
boot 3. Offline first (`dump --disk` from the rescue, restore onto a second
blank NVMe with the source detached, boot), then live. Each checks slot A
good, the same MACHINE_ID, no first boot, host name, SSH, BootCurrent, no
legacy re-import, p2-p6 SHA-256s; then fsmeta of p7 and p8 before the first
restored boot, compared with `testvm/realworld/zimaos-judge.py fs` (only
`work_etc` and load's log on p8 may differ; not in `judge.py`, a HoltTest
key input). A farm guest and a HoltTest entry come later, from the main machine.

Size: holt about 2,100-2,600 lines with tests; BackShot1 about 650; the
restore rehearsal about 400. About 4 High build agents, 2 adversarial
reviews, 2-3 QEMU runs.

Decisions (approved 2026-12-12 with the recommendations, except 1 as
noted; 7 is moot after step 0):
1. p7: **decided 2026-12-12 (user): raw in an offline dump (`--disk`),
   files in a live one** (a file restore costs one `/etc` rebuild on the
   first restored boot; step 0).
2. p4-p6 copied raw, not written as zeros.
3. `/mnt/boot` remounted read-only during a live run, if it is rw.
4. Only p8 may change size, under `--fit-largest`/`--fit`.
5. Support 1.8.x only.
6. Hold updates by stopping and runtime-masking casaos-installer and rauc
   after this boot's mark-good.
7. If ZimaOS has no python3 (step 0): a tools root on the drive, as
   FreeBSD's `bs1-tools`.
8. No farm guest from this branch; a rehearsal script instead.
9. The restore log in `/DATA/.bko-holt/` (p8), not on p7.

**After the adversarial review of the dump and load commits (3d584810,
9fef1c97; fixed 2026-12-12 on os/zimaos):**
- **The boot gate needs the raw writes.** The restored marker (live
  `mnt/overlay/upper_etc`, offline `var/lib/casaos_data/.log`) is written
  by the archiver before the raw partitions are, so a text-mode `--through`
  run after a failed raw write takes the restore as done. `zimaos-check`
  now hashes every raw partition (p1-p6, p7 too offline) on the target
  against the dump's SHA-256, besides the GPT and p1's FAT serial, label,
  grubenv keys and GRUB.CFG. Any mismatch exits 1, which fails the boot
  stage before the NVRAM entry is made (it was never a warning step: exec
  fails a stage on any non-zero exit). The check can't tell a
  restore that broke off from a restored system that has booted since (an
  in-place restore onto the machine's old ZimaOS disk that broke off
  leaves the same grubenv; a passed line in p8's load.log survives a
  cut-off `--only restore`), so it never guesses: any raw partition or p1
  file that isn't the dump's exits 1 with one message naming the
  partitions and giving both remedies: if this restore broke off or was
  never booted, run the restore stage again; if the restored ZimaOS has
  booted since, the differences are its own and nothing is restored again.
  Only where the plan makes the NVRAM entry (`zimaos-check --nvram`: not
  `--no-nvram` or `--removable`, UEFI, the dump saw BOOTX64.EFI) does it
  also give the `efibootmgr --create ...` command. A GPT-only mismatch
  gets its own message, no remedy; so does a GRUB.CFG `root=PARTUUID`
  that no partition of the restored GPT has (the GPT's fault, not p1's,
  when p1 is the dump's). It reads about 12 GiB for a real
  install; the step's why says how much, and a line per raw partition
  goes to the boot stage's log. The check reads the target's GPT in the target's
  own logical sector size (sysfs's `logical_block_size`; an image file's
  by where its GPT header is), not the dump's.
- **The check reads past the page cache** (2026-12-14). On g3 a right
  restore failed it: Linux caches `/dev/sda` and `/dev/sda1` apart, the
  partition stage's zeros were still in the disk's cache, and raw-write had
  written p1 through its own node. `zimaos-check` now opens the disk with
  `O_DIRECT` (`FileSource::open_direct`); raw-write has synced by then. (The
  dump reads p1 so too, through p1's own node, and `dump --disk` the disk,
  what their nodes have yet to write flushed first: `Sys::open_part`.) A
  disk that can't be opened so fails the check (exit 3). An image file is
  read as before. The tests of the stale cache need root and a loop device,
  so they are ignored by default: `zimaos_check_past_the_disks_cache`, and
  `superblock_read_past_the_cache` for `md-lbs`, which had the same fault.
  After a change to either read, run holt's library test binary as root with
  `--ignored past_the`.
- **Offline, every disk of the rescue system is looked at.** `dump --disk`
  reads each disk in `/sys/block` for the fixed PARTUUIDs, not only those
  it was given, and refuses (`duplicate`) when another one carries them:
  `/dev/disk/by-partuuid` and ZimaOS's init could take that disk's
  partitions. Only disks the kernel partitioned count, so dm devices,
  loops without partition scanning and zram are skipped; a dm (multipath)
  or md disk's slaves are that same disk. Each disk is read by a process of
  its own (hidden `bko-holt zimaos-read-gpt DEV SS`); one that hasn't
  answered within the shared 10 s is killed and left, never waited on, so
  a read blocked on a dead disk can't hold up the dump's exit. The reader
  prints only the fixed PARTUUIDs it found (at most eight), its output is
  drained as it comes, and it inherits no descriptor past stderr (all
  close-on-exec). A disk that fails to open, reads short before its
  PARTUUIDs are known, or doesn't answer gets a `host_disk_unread`
  warning; one whose primary GPT was read whole but whose backup GPT read
  fell short gets none; one whose PARTUUIDs are only its backup GPT's
  (the primary read short) gets the warning and its PARTUUIDs are looked
  at too. Live and offline, the raw partitions are marked and hashed only
  when nothing is refused (live: `zimaos::live_pre` runs first). The slot's os-release must say `ID=zimaos`.
- **The offline gate's file is recorded.** The dump reads p8 (offline
  through its own read-only mount, as for p7) and records whether `.log`
  is there (`boot.zimaos.data.log`), as GNOME OS records
  `restored_marker_present`. load refuses an offline dump without it (or
  one that couldn't read p8), so the gate always opens after a complete
  restore; an empty MACHINE_ID alone is no longer refused. The dump says
  either case at its end, in `restore_refused` (`data_unread`,
  `data_no_log`).
- **MACHINE_ID in bug reports.** boot.zimaos.boot.grubenv also has
  `machine_id`, the key the redactor learns machine ids by, so a redacted
  dump has no MACHINE_ID (grubenv's or the command line's).
- **The next slot as GRUB.CFG picks it.** `next_boot` follows 1.8.1's
  selection loop (the whole GRUB.CFG is the tests' constant, SHA-256
  4b38b104..., now `zimaos::GRUB_CFG_SHA256`; another GRUB.CFG gets a
  `grub_cfg_unknown` warning): GRUB's numbers as test.c's `grub_strtosl`
  reads them (a non-number is 0, hex and octal prefixes, truncated to a
  32-bit int), an ORDER word that isn't A or B passed over, and with no
  slot good, B's rescue shell if B_OK is 1, else A's if A_OK is 1. If
  neither, `default` stays 99, past the four menu entries, so GRUB boots
  entry 0, slot A's normal boot: `next_boot` says slot A with
  `fallback: true`, the dump warns `next_boot_fallback`, and the offline
  dump reads os-release from p3 instead of refusing (`slot` is a live-only
  refusal now).
- **Only p8 is fitted.** `--fit-largest` and `--fit` change casaos-data
  (p8) whatever the other partitions' sizes; a raw partition is never
  resized (fit refused one before; now it never picks one on ZimaOS).
- **A NAS's data disks (M8).** Another disk mounted on the running
  ZimaOS (a data disk) is not in the backup tree: the live dump warns
  (`other_mount`), and load's plan has a problem (`disk_not_in_backup`)
  for any other used disk in the dump until it is left out with
  `--leave-out-disk`, which bko-rescue and bko-stick-restore offer (or the
  dump is made with `--only-disk`). `--leave-out-disk` works on ZimaOS since
  2026-12-23: before, the problem named it and load refused it. A ZFS
  pool on such a disk goes with it; if a part of the pool is on another
  disk, that one must be left out too (since 2026-12-28 also where the dump
  has the pool's label on the disk, on ZimaOS as on the other systems:
  steamos.md). Mounted over p7 or p8 itself, a data disk
  refuses the live dump (`covered`, since 2026-12-24).

## Open questions

Answers from the 2026-12-11 rehearsal (records in chopin's
`/bkoscratch/zimaos-rh1-pass`):

- **1: no, not in the rehearsal.** sshd stayed enabled and active, and root's
  key still worked 180 s after the boot, on the first boot and the second.
  12 connections in a row all answered. That is offline (slirp, no route to
  IceWhale's servers) and with no web user created; a user who signs in to
  the web UI and turns SSH off is still possible (zimaos's SetSSHStatus).
- **2: yes.** The first boot imported the seeded upper, published a
  generation (`/mnt/overlay/.etc-state/generations`), and the seeded
  `sshd_config`, host key and host name all survived.
- **3: yes** on the first boot; the helper ran once only (the second boot
  logged nothing new). Avahi was not checked.
- **4: yes.** After the first boot, grubenv has `A_OK=1`, `A_TRY=0`,
  `ORDER=A B`; rauc reports slot A good, B bad (empty).
  casaos-installer.service stays active (running) offline.
- **5: yes.** The fixed ed25519 host key was served on both boots.
- **8: no throttling seen** (12 connections in a row).
- **Also learned:** ZimaOS has `/usr/sbin/efibootmgr`, but efivarfs is not
  mounted at boot, so efibootmgr prints nothing until it is mounted.
  The firmware booted the bootstrap's entry (BootCurrent 0002) both times.
  MACHINE_ID (`3a635b64...` in this run) was written on the first boot and
  kept on the second.
- **Still open:** 6 and 7 need a restore; 9 was not seen (one disk only).

The questions as they were asked:

1. **Can ZimaOS's own services turn SSH off at runtime?** zimaos (Go)
   has GetSSHStatus/SetSSHStatus and the strings "no user can be used for
   SSH" and "failed to disable ssh". zimaos-user has "failed to disable
   sshd service" and TerminateSSHSessions. This cannot be prevented
   offline. The rehearsal checks SSH again after SETTLE seconds, on the
   first boot and on a second one.
2. **Does the seeded upper pass validate on the first boot?** It contains
   no passwd, group or shadow, so does prepare fill those in from the lower
   (ensure_accounts)? Does the legacy import keep the modes?
3. Does the first-boot hostname helper run after 02-set-default-hostname
   every time, and does avahi announce the new name?
4. **Is slot A marked good with no web user created?** Does
   casaos-installer.service stay active offline (slirp has no route to
   its mirrors)?
5. Does `ssh-keygen -A` keep the seeded ed25519 key, and does the
   identity carry-over keep it across the first rebuild?
6. **After a file-level restore of p7,** do new inode numbers make
   zimaos-etc-overlay re-import the upper as a legacy generation, and does
   p7 churn? How much of the 96 MiB do the generations use (require_space)?
7. Does `/etc/icewhale/LICENSE`, or deviceid-wrapper's device id, change
   after a restore, and does that matter to the web UI?
8. Is the first SSH connection still throttled anywhere: by PAM, or by
   ttyd, which is PartOf sshd?
9. In QEMU, does the duplicate-PARTUUID rule ever fire? (The rehearsal
   attaches one ZimaOS disk only, so it should not.)

## Rehearsal (QEMU, on a KVM host)

**2026-12-11, chopin: PASS** (3rd run), with the Dec 9 test rescue image
(`images/linux/test/backotter-live-linux-dev.20261209.f5c0310-amd64.img`),
`cmp-run.sh --reserve 20 10` in `/mnt/bko-ram`, `WEAR_TAG=zimaos:rehearse1`.
The first two runs failed in the harness only: the stick has no partprobe
(fixed in 46093af4), and the BootCurrent check used efibootmgr without
efivarfs mounted, whose failure also skipped the third boot (36ecb255). The
bootstrap itself needed no change. Records: `/bkoscratch/zimaos-rh1-pass`
(the second run's: `/bkoscratch/zimaos-rh1-try2`).

```
testvm/realworld/zimaos-bootstrap-qemu.sh TEST_IMG \
    ~/backotter-work/zimaos-wt/dl/zimaos-x86_64-1.8.1_installer.img WORK_DIR [PORT]
```

- **Hardware.** An 8 GiB guest with a 32 GiB NVMe (serial BKOZIMATEST),
  OVMF's Secure Boot build with an empty store (off but supported), and a
  fake mybig512. In the rescue boot only, a 64 MiB USB decoy whose one
  partition carries casaos-system1's fixed GUID. ZimaOS boots with its own
  disk alone.
- **Boot 1, rescue.** First the NVMe is made to look like the Thinkpad's
  after an earlier BackShot1 OS: a GPT with an ESP, a swap partition (not
  active), a LUKS2 partition left open and an ext4 one; stale ext4
  superblocks, outside any old partition, where p4, p5 and p6 will start;
  NVRAM entries OldOS and ZimaOS on the old ESP. Then the bootstrap in the
  foreground must refuse the decoy and leave the old disk alone. The
  decoy's GUIDs are randomised, and the bootstrap runs again with
  `--detach`, the Thinkpad's command, waited on through its exit file.
  Then the checks: no mount, no `/run/bko-zimaos`, no loop device, the
  log on the drive, the LUKS mapping closed, OldOS and the old ZimaOS
  entry gone, the new entry first, p4-p6 starting where the stale ext4
  was and carrying no signature, eight casaos-* partitions.
- **Boot 2, zimaos (the first boot).** Root's SSH by key with the fixed
  host key, then `systemctl is-system-running --wait`: sshd is not ordered
  after casaos-first-boot.service, which sets the host name, so the checks
  wait until startup is done. Then it checks slot A, os-release, the `/etc` overlay, the
  host name, sshd enabled and active, `sshd -T`, root's key in
  `/DATA/.ssh`, grubenv's MACHINE_ID, BootCurrent, and the hostname
  helper's log. Then SSH again after SETTLE seconds, and 12 connections
  in a row.
- **Boot 3, zimaos-again.** The same wait and checks, plus: the helper ran once
  only, and slot A is marked good (`A_OK=1`, `A_TRY=0`).
- **Records.** The facts for the open questions go to `facts-*.txt`, and
  screendumps (`screen-*.png`) replace the missing serial console.
- PORT defaults to 2985.

## Restore rehearsal (QEMU), first run 2026-12-12 (chopin)

`zimaos-restore-qemu.sh` with this branch's bko-holt at abea6b38 (built by
`build-holt.sh linux` on chopin), the Dec 12 test image pinned read-only in
`zimaos-wt/stick/`, `--reserve 20 10`. Records: chopin's
`/bkoscratch/zimaos-restore1`.

- **bootstrap: PASS.**
- **offline: PASS, all 29 checks.** `dump --disk` (p1-p7 raw, p8 as files),
  rawpart-stage, rustic-bko backup and `check --read-data`; load's plan
  refused with the source attached (exit 4, target left blank); with it
  detached, `load --through close --commit`; p1-p7 byte for byte, the GPT
  and grubenv the source's, `zimaos-judge.py fs` on p7/p8; one NVRAM entry
  ZimaOS, first. The restored disk alone then booted slot A from that
  entry with no first boot, the same host name, host key and MACHINE_ID,
  slot A marked good, and no `/etc` rebuild (the generations unchanged).
- **live: stopped (harness).** ZimaOS 1.8.1's kernel has **no XFS**
  (neither built in nor a module: its `lib/modules/6.18.9/kernel/fs` has
  exfat, ntfs3, nfs, smb, udf, hfs/hfsplus, fuse; ext4, btrfs and vfat are
  built in), so the running ZimaOS can't mount mybig512. This holds on the
  A100 too: a live BackShot1 phase 1 can't write to mybig512 from ZimaOS.
  **Decided 2026-12-13 (user): BackShot1 backs ZimaOS up offline only**,
  from the rescue stick (`dump --disk`, which mounts mybig512 itself), the
  path this rehearsal passed. holt's live dump stays as built, but
  BackShot1 doesn't use it on ZimaOS, and the rehearsal's live phase is
  left out by default.

## BackShot1, offline only (2026-12-13, approved by the user with the recommended decisions)

Today BackShot1 backs up only a running system: no OS has a rescue-side
backup. ZimaOS can't mount mybig512 (no XFS), and mustn't mount a testbed's
ext4 drive ("On a testbed", below), so its lane never runs a
script from the drive on ZimaOS. ZimaOS only answers SSH: the controller
pushes what runs there into `/run`, as `backshot1 to-stick --no-drive`
already does. The backup, the restore and the file checks all run on the
stick. No holt change is needed; Puppy's 7e80f3c7 is in (merge f8c22607).

One new script, `testvm/realworld/backshot1/bs1-zimaos` (bash, sources
`bs1-common`), with four words:
- `live` (on ZimaOS, pushed; no drive): the gate and the live record. It
  stops unless os-release says zimaos 1.8.x, the host name is SOURCE_HOST,
  slot A booted, this boot's mark-good is done (A_OK=1, A_TRY=0; it waits
  up to 10 min), rauc is idle, no other slot is pending, `/DATA/.ota/offline`
  is empty, root's key is in `/DATA/.ssh`, and the seed's sshd_config lines
  are there. It prints the command line, grubenv's keys, `rauc status`,
  failed units, sshd's state and BootCurrent.
- `backup [--preflight]` (on the stick, from the drive; `live`'s record on
  stdin): `bko-holt dump --disk` of the internal disk by serial. It stops on
  any refusal, a dump that names the drive, A_TRY other than 0, a fallback
  next boot, or a slot other than the record's. The run is named from the
  layout's os (zimaos-1.8.1). The tree: a private tmpfs (`puppy_scratch`),
  p8 by `bko-holt ro-mount` at `var/lib/casaos_data`; p7 ro-mounted aside
  for the record only. The baseline: live.txt, manifest.tsv of the tree,
  zimaos.txt (grubenv keys, p1-p7 SHA-256, `sgdisk -i` of the eight, FAT
  serial and label, `.etc-state` generations, upper_etc's host name),
  efibootmgr, lsblk, sfdisk, packages.txt (os-release, rauc status),
  unlock.txt `none`. Then `rawpart_stage`, `rustic-bko backup`,
  `check --read-data` and PHASE1_OK. BootNext names the ZimaOS entry.
  Nothing on the internal disk is written.
- `verify-disk RUN` (on the stick, after phase2, before the first boot):
  p1-p7 byte for byte; the GPT, grubenv, FAT serial and label the
  baseline's; p8 ro-mounted and its manifest equal to the baseline's, only
  `.bko-holt/` added; BootNext the entry load made.
- `boot-check` (on the restored ZimaOS, pushed with the controller's copy of
  zimaos.txt and live.txt): slot A, no first boot, host name, sshd,
  MACHINE_ID, mark-good within 10 min, B_OK, BootCurrent the entry, the
  generations unchanged (no `/etc` rebuild), no new failed units, rauc's
  slots as before. Prints BOOT: PASS or FAIL.

Driver (`backshot1`), new words only, so `cycle` and `phase1` stay as they
are: `push_run SCRIPT ARGS` (the `--no-drive` copy as a helper);
`phase1-offline`; `verify-disk NAME`; `boot-check NAME` (the run from the
controller's `$STATE`); `cycle-offline NAME COUNT --erase-serial SERIAL`
(to-stick --no-drive, plan, phase2, verify-disk, reboot, wait-host,
boot-check, the entry count). The boot check's log goes onto the drive at
the next stick step. `stage --rescue` also works on the Linux stick, so the
drive is staged without ZimaOS. Hands-free: the reboots are BootNext's.

Dropped from the live-era bullets: `/mnt/boot`'s read-only remount, the live
tree's binds, UPDATERS and casaos-installer, `zimaos_hold_updates` and
`updaters_quiet` (`live` refuses a busy or pending updater instead),
bs1-adopt on ZimaOS (the bootstrap's seed is the adoption; `live` checks
it), bs1-manifest's churn mapping (files are compared before the first
boot), and `bs1-verify` on ZimaOS. Kept: the slot record and boot check
(now `bs1-zimaos`), the scratch tmpfs, `bs1-restore` unchanged.

Rehearsal: a `bs1` phase in `zimaos-restore-qemu.sh` (default PHASES
`bootstrap offline bs1`; live only when named). ZimaOS with the stick and
the XFS drive attached: `live` and `bs1-to-stick` from `/run`; reboot into
the stick; `bs1-zimaos backup`; `bs1-restore --plan-only`, then in place
onto the same disk; `verify-disk`; reboot; `boot-check`; then a second
round (A_TRY doesn't build up, the entry count holds). Unit tests:
`testvm/test2/tests/test_bs1_zimaos.py`.

Rehearsal 4 (cinqcent, 2026-12-13; `/bkoscratch/zimaos-restore4`, deleted 2026-12-14) got as
far as round 1's `phase2`. It failed after 1 s, with only "Connection closed
by 127.0.0.1 port 2973". The cause was the rehearsal's single address. The
driver tries `root@HOST` before every word it runs on the stick
(`resolve_run` and `run_on_drive` call `on_host`, and `find-rescue` calls
`net_cidr`). In QEMU, HOST is the stick too. The stick's sshd (OpenSSH
10.5p1, Ubuntu's defaults) applies `PerSourcePenalties invaliduser:5
min:15`, and every connection through slirp comes from one source. The
fifth root try came within a few seconds of the first (find-rescue 1,
`plan` 2, `phase2` 2). It switched on a penalty of about 18 s, so the next
login, phase2's `bs1-restore --detach`, was dropped. The same sequence was
replayed against the stick image's own sshd: the fifth try logged
"activating ipv4 penalty of 17.712 seconds ... attempted authentication by
invalid user", and the next login was dropped.

The fix is in the harness only. The ssh shim makes no root login while the
stick answers at the port: a backotter login that finds
`/cdrom/.disk/backotter.json` answers for it, with ssh's 255. `bs1_off`
asks backotter first. A real testbed can hit it too: on g3, 2026-12-13, the
driver's tries as root did reach the stick, which then dropped the controller
for up to 20 s (README.md, "The stick's sshd takes `backotter` alone"). The
driver waits that out: `machine_check rescue` asks a silent stick again every
20 s, three times, and comes before the ZimaOS words' work on the stick.

Size: about 1,100 lines (bs1-zimaos ~450, driver ~120, tests ~200,
rehearsal ~250); 2 High build agents and 1 High review; 1-2 QEMU runs of
about an hour. One A100 round is about 30-40 min, only after the user says
so.

Decisions (recommendation first):
1. Verify split: files and raw partitions on the stick before the first
   boot (`verify-disk`, exact), boot facts on ZimaOS over SSH (`boot-check`).
2. The boot check's result kept in the controller's `$STATE`, copied to the
   drive's attempt dir at the next stick step.
3. No bs1-adopt on ZimaOS.
4. No update masking; `live` refuses while rauc is busy or a slot or OTA
   bundle is pending.
5. Stage the drive with `stage --rescue` on the Linux stick.
6. New driver words, not OS branches inside `phase1`/`verify`/`cycle`.
7. The live record (gate) before phase 1.
8. The rehearsal as a `bs1` phase of `zimaos-restore-qemu.sh`.
9. `cycle-offline` allowed; each round restores the run phase 1 just took.

### On a testbed: the drive on the stick, the network repository (2026-12-13)

The decisions above were for mybig512, an XFS drive of its own. A testbed's
drive is an ext4 partition of the stick, its repositories are on Bigfoot's
REST server, and its stick starts first. What that changed:

- **The drive's partition is hidden from ZimaOS's kernel** ("Hiding the
  drive", above), and `drive-guard` checks it: a word of `bs1-zimaos` and the
  driver, also part of `live` and `boot-check`. Once `zimaos-local-storage` has
  been active for 60 s the partition must be in the stick's own table, not in
  the kernel, mounted nowhere, and never mounted by this boot's kernel. The same
  holds on a100 and x13, but there the stick may be unplugged; a USB drive of
  its own (mybig512) passes when it is there and not mounted (README.md, "The
  drive and ZimaOS"). Rehearsal 5's records have the automounter's mounts in all five
  boots by the end of startup, about 15 s after the kernel's start. If
  something has it, the guard names the mounts, unmounts them and stops all
  the same: a service of ZimaOS's could have read the keys. It also counts a
  mount only the kernel shows (`/sys/fs/ext4/DEV`), one in a container's
  mount namespace, and one that is gone again (the kernel's log); a boot that
  failed it stays failed. No read-only flag or lock is put on the drive, but
  no word of the driver mounts it on ZimaOS (`DRIVE` refuses there).
- **The network repository**, as `bs1-backup` has it: README.md, "ZimaOS",
  "The repository". A half-made one is named and left on the server.
- **ZimaOS's own NVRAM entry** is found by its label even where the firmware
  put its own "UEFI OS" entry for p1 ahead of it.
- **`has_disk` on SATA**: where lsblk has no serial for a disk that says
  `ATA`, the driver compares the disk's own (SCSI page 0x80 in sysfs), whole.
  A USB bridge's number is never taken. `internal_disk` (bs1-common), by
  which the scripts on the machine find the disk, does the same.

## BackShot1 rehearsal (QEMU): PASS 2026-12-13 (cinqcent, rehearsal 5)

`zimaos-restore-qemu.sh`, the `bs1` phase (PHASES=bs1 on rehearsal 4's
bootstrap and offline disks, which passed there; rehearsals 2-4 found the
three fixes below), under `cmp-run.sh --reserve 20 10`, bko-holt built from
os/zimaos at 84cbfb86 (holt/src as at c237f77d), the Dec 12 test image.
Records: cinqcent's `/bkoscratch/zimaos-restore5` (zr5.log: 50 ok, 0 FAIL).

- The real `backshot1` driver, unchanged, did every step: to-stick
  --no-drive, stage --rescue (the drive's bko-holt the build's, by SHA-256),
  phase1-offline (LIVE OK, PHASE 1 OK, the run named zimaos-1.8.1-...,
  266 s), then round 1 word by word (plan, phase2 in place 205 s,
  VERIFY-DISK: PASS, reboot, BOOT: PASS) and round 2 by `cycle-offline ... 1
  --erase-serial` (PASS in 5 min).
- After each round: slot A, no first boot, the host name, host key, sshd,
  MACHINE_ID, A_OK=1/A_TRY=0, BootCurrent the entry load made, B_OK, no
  `/etc` rebuild, one ZimaOS NVRAM entry first in BootOrder, at most one BKO
  rescue entry. Across the rounds the Boot#### count held (10, then 10) and
  grubenv's slot keys stayed the same (A_TRY doesn't build up).
- What the rehearsals found and fixed: ZimaOS automounts the stick's ESP,
  BACKOTTER and ISO read-write (three places each), so `bs1-to-stick` reads
  the ESP where it is mounted (32b788b5); the stand-in mybig512 was too
  small for backup's honest space check (p1-p7 twice plus p8's files,
  28 GiB here; kept as is), now a sparse 40 GiB (84cbfb86); and the
  single-address sshd penalty above, a harness-only fix (6c3089b1).
- Seen, not a problem: ZimaOS never mounts mybig512 (no XFS).

Not covered by that rehearsal: Lenovo's firmware (BootNext, its own entries), mDNS
names on the LAN, the real disk serial and a used NVMe whose slot B may hold
old bytes. Nor, since this PASS: the driver as merged with main (2026-12-13:
`machine_check`, the stick's switch), which has only the fake-ssh tests
(`test_bs1_zimaos.py`, `Restarts`). Rerun PHASES="bootstrap offline bs1" on it
before a real machine; its conf has no `STICK_SWITCH`, so g3's switch stays
uncovered. Next: the rehearsal's g3 mode (`G3=1`: a SATA disk, an ext4 drive on
the stick, the switch, a throwaway REST server on the KVM host), which must
also prove that the drive stays hidden. Its first run (2026-12-13) showed that
`USBAutoMount=False` does nothing, and failed; the hiding came after it and passed
in the next ones ("The g3 rehearsals"), and on g3 ("Real run").

## The g3 rehearsals (QEMU, `G3=1`, cinqcent)

Records: cinqcent's `/bkoscratch/zimaos-g3reh{1,2,3,4}-records`.

| run | date | code | result |
|---|---|---|---|
| g3r1 | 2026-12-13 | c7fa2d68 | FAIL: ZimaOS mounted the keys partition at both bootstrap boots |
| g3r2 | 2026-12-13 | 6b1cf4c7 | PASS, 150 ok, with the partition hidden |
| g3r3 | 2026-12-14 | b0faddfa | PASS, 150 ok, with the check that reads past the page cache |
| g3r4 | 2026-12-14 | 0160fe84 | PASS, 150 ok, with the boot check's two fixes |

Before g3r4 the boot check's `rauc status` comparison had compared nothing:
it used `diff`, which ZimaOS doesn't have, and an empty answer counted as "no
difference". b3624c23 compares in bash and fails when either side is missing;
0160fe84 also wants proof that `casaos-first-boot.service`'s condition was
evaluated. The earlier PASSes hold for everything else.

## Real run: g3, PASS 2026-12-14

Run `zimaos-1.8.1-20261214-001107`, on Bigfoot's REST server; the controller
has its record. One install, one backup, two restores (the user approved the
second).

- **Install, boots, backup: PASS.** 4,471 files, 17.6 GiB read, 1.7 GiB added.
  The backup stage took about 7 min, and the stick's switch was written from
  ZimaOS for the first time.
- **Restore 1: stopped, a false alarm.** `phase2` failed at the boot loader
  step: `zimaos-check` read p1 through the whole disk's page cache and saw old
  zeroes. The disk itself was right. Fixed by 6b3a20a4 and b0faddfa, rehearsed
  (g3r3), then the second restore.
- **Restore 2: PASS, 7 min** (plan to boot check). verify-disk: p1-p7 byte for
  byte, the GPT, file-system ids, and p8's 5,159 manifest rows with 0
  differing. ZimaOS booted by the entry load made, slot A was marked good, and
  partition 4 was hidden at each boot.
- **The boot check was repeated** with the fixed script (0160fe84), twice: on
  the same boot, and after a trip to the stick and back. 14 ok, 0 FAIL, both
  times. A look at `rauc status` by hand agreed.
- TUXEDO's run on the stick is unchanged (SHA-256 of its 42 files).

**Gate (docs/os-branches.md): met (user, 2026-12-14).** The g3 PASS counts as
the A100 run, and the judge's comparison of restore output
(`zimaos-judge.py fs`, "Restore rehearsal") is approved. A farm guest and a
HoltTest entry come later, from the main machine.

g3 is left on ZimaOS. Its boot checks' logs wait on the controller, in
`$BS1_STATE/zimaos/pending`. What follows is the runbook the run used.


**Decision: g3 instead of the A100 (user, 2026-12-13, one run).** One run is
one install, one backup and one restore. A `cycle-offline` round more needs the
user's word. The install ERASES g3's internal disk: TUXEDO's install goes, its
backup and the controller's copy of it stay.

**Not before the g3 rehearsal (`G3=1`) has passed**, with partition 4 hidden at
every ZimaOS boot there.

| `--on` | SERIAL (`INTERNAL_SERIAL`) | drive (`BACKUP_LABEL`, ext4, on the stick) | HOSTNAME (`SOURCE_HOST`) |
|---|---|---|---|
| `g3` | `TTSMA259LX00914` | `bs1-g3` | `g3` |

g3.conf decides, should it differ. Secure Boot must be off: the bootstrap stops
if it is on. Open no ZimaOS web page during the run.

**Step 0, on the controller.** `$W/tools` holds the rehearsed x86-64
`bko-holt` and the `rustic-bko` of
`/home/m/backotter-work/tuxedo-g3/tools` (not that directory's bko-holt,
which has no ZimaOS support). The image comes from chopin's
`~/backotter-work/zimaos-wt/dl/`; check its SHA-256 ("The release and how it is
checked").

```
R=/home/m/git/backotter-os-zimaos/testvm/realworld; D=$R/backshot1/backshot1
W=/home/m/backotter-work/zimaos-g3; K=~/.ssh/backshot1; B=/mnt/bs1-backup/backshot1
IMG=zimaos-x86_64-1.8.1_installer.img; SER=TTSMA259LX00914
export BS1_HOST=g3.local BS1_STATE=$W/state; mkdir -p $BS1_STATE $W/tools
[ -s $BS1_STATE/net ] || echo 192.168.68.185/24 >$BS1_STATE/net
OPTS=(-o BatchMode=yes -o ConnectTimeout=10 -i $K/id_ed25519 -o IdentitiesOnly=yes -o HostKeyAlias=bs1-thinkpad -o UserKnownHostsFile=$K/known_hosts)
rescue() { ssh "${OPTS[@]}" backotter@$(cat $BS1_STATE/rescue-ip) "$@"; }
put() { rescue "sudo -n sh -c 'umask 077; cat >$B/$2'" <"$1"; }
runhash() { rescue "sudo -n sh -c 'cd $B/runs/tuxedo-24.04-20261213-191827 && find . -type f -exec sha256sum {} +'" | sort -k2; }
```

**Step 1. To the stick, stage, record TUXEDO's run.**

```
$D --on g3 to-stick --no-drive
$D --on g3 stage --rescue $W/tools            # mounts partition 4 on the stick
runhash >$W/tuxedo-before.txt; wc -l $W/tuxedo-before.txt     # must not be 0
rescue "lsblk -o NAME,SERIAL,TRAN,SIZE,MOUNTPOINTS"           # sda = the serial, sata, unmounted
rescue "sudo -n mkdir -p $B/zimaos"
put $R/zimaos-bootstrap.sh zimaos/zimaos-bootstrap.sh; put $W/$IMG zimaos/$IMG
rescue "sudo -n sha256sum $B/zimaos/$IMG"                     # cac2fe96...
```

**Step 2. Install. THIS ERASES g3's INTERNAL DISK.**

```
rescue "sudo -n bash $B/zimaos/zimaos-bootstrap.sh --detach $SER $B/zimaos/$IMG $B/keys g3"
rescue "sudo -n sh -c 'cat /run/bko-zimaos-run/exit; tail -n 3 /run/bko-zimaos-run/install.log'"   # repeat until: 0, BKO-ZIMAOS-INSTALL-OK
rescue "sudo -n grep -c hide-drive /run/bko-zimaos-run/install.log"   # 5: the seed's four files, and the rule
rescue "sudo -n efibootmgr"                                   # ZimaOS first
```

**Step 3. First boot.** Only by the driver's `reboot`: it sets the stick's
switch to "internal" (README.md, "g3's switch").

```
$D --on g3 reboot && $D --on g3 wait-host && $D --on g3 drive-guard
```

If `g3.local` doesn't answer, try `BS1_HOST=192.168.68.185`. If that works,
keep it for the run. `drive-guard` must say "the drive bs1-g3 is hidden:
/dev/sdX4 is on the stick, not in the kernel". If it fails, stop: the keys on
the stick count as read. After a mount it fails for the rest of that boot. Don't
pull the stick or re-read its table while ZimaOS is up.

**Step 4. Backup.** Here the switch is first written from ZimaOS, which has not
been tried on g3.

```
$D --on g3 phase1-offline        # ends with RUN=zimaos-1.8.1-STAMP
RUN=zimaos-1.8.1-STAMP           # the name it printed
ls /home/m/backotter-work/backshot1-runs/$SER/$RUN/{repo-password,repo-url,PHASE1_OK}
```

If the controller gets no whole copy, `phase1-offline` stops with the stick still
up: `$D --on g3 save-run $RUN`, and once the `ls` is right, `reboot`, `wait-host`
and `drive-guard` as in step 3. If ZimaOS is up and the `ls` fails, go to the
stick first (`$D --on g3 to-stick --no-drive`), then `save-run`.

A backup that fails may leave a half-made repository on Bigfoot. The log names
its URL. Nothing here deletes it, and nor do you: report it to the user.

**Step 5. One restore.** Stop at the first failure.

```
$D --on g3 to-stick --no-drive && $D --on g3 plan $RUN && $D --on g3 phase2 $RUN &&
$D --on g3 verify-disk $RUN && $D --on g3 reboot && $D --on g3 wait-host &&
$D --on g3 drive-guard && $D --on g3 boot-check $RUN
```

**Step 6. Finish.** `plan` is here only because it mounts partition 4 on the
stick; it changes nothing on the internal disk. The boot check's RESULT reaches
the drive at a later `phase1-offline` or `verify-disk`. Until then it is in
`$BS1_STATE/zimaos/pending`: keep that directory.

```
$D --on g3 to-stick --no-drive && $D --on g3 plan $RUN >/dev/null
runhash | diff $W/tuxedo-before.txt - && echo "TUXEDO's run is unchanged"
$D --on g3 reboot && $D --on g3 wait-host && $D --on g3 drive-guard
```

**Stop and ask if:**
- `drive-guard` fails, at any boot. If it names a mount, the hiding didn't
  hold, and the drive's keys and passwords count as read. If it says the
  kernel has the partition, or the stick isn't found, or the storage service
  isn't active, look at `journalctl -b -t bs1-hide-drive` on ZimaOS, change
  nothing, and don't restart ZimaOS: with that service down the boot isn't
  marked good, and after three of them GRUB starts the rescue shell, without SSH;
- the controller has no whole copy of the run, and `save-run` on the stick
  fails too;
- the disk isn't `sda` with that serial, or the image's hash differs;
- TUXEDO's run's hashes differ;
- the REST server refuses the login;
- BootCurrent isn't ZimaOS's entry: the firmware may have started its own
  "UEFI OS" entry, and `boot-check` then fails though the system is right.
  Don't loosen the check during the run;
- ZimaOS doesn't come back: its screen needs a person.
