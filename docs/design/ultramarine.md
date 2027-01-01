# Ultramarine Linux 45 on the Thinkpad (BackShot1)

**Status (2026-12-14): BackShot1 PASS on g3** (run
`ultramarine-45-20261214-183514`: 231,081 files compared, 0 unexpected,
unlocked from the stick; "The run on g3", below). The QEMU rehearsal
(`testvm/realworld/ultramarine-bootstrap-qemu.sh`) had passed on Cinqcent on
2026-12-12 (run 5, 58 checks), with the 2026-12-09 `make-img.sh --test`
image; its runs 1-4 failed on the rehearsal's or the bootstrap's own checks,
not on the install (Rehearsal, below). bko-holt's `ultramarine 45` row is in
(2afa61a5), with a scenario test (b2d391a4, 8233846c). HoltTest1 `um1`
PASSed on Cinqcent on 2026-12-14: fsmeta 0 differences, judge 0 of 819
fields ("The farm guest (ultramarine45)"); the user approved that restore
output on 2026-12-15. The gate in docs/os-branches.md is met; the Mac merged the branch
into main on 2026-12-15 (548c86c6); origin's branch was deleted on 2026-12-26.
The farm guest is registered (7ab746b2) and published (`i26f8171149163b18`,
2026-12-15); its first HoltTest2 run PASSed on 2026-12-26, so its dump is in
the corpus and its Test2 hold is gone ("The farm guest (ultramarine45)").
bs1-adopt's `no_sleep()` left /etc/systemd/sleep.conf.d labelled etc_t, not
systemd_conf_t (Fourth run); fixed on `fix/bs1-sleep-label` (restorecon after the write, and on an unchanged
drop-in), now merged into main.

Ultramarine Linux 45 "Cyberdyne", KDE Plasma edition (FyraLabs, based on
Fedora 45). It is installed on the Lenovo A100 from the BackOtter rescue
system by `testvm/realworld/ultramarine-bootstrap.sh SERIAL ISO KEYS_DIR
HOSTNAME`. The result is laid out the way the ISO's own installer leaves it
for "Use entire disk" with "Encrypt" ticked and every other choice left at
its default. That installer is Anaconda 45.30 with its Web UI
(anaconda-webui 90). Secure Boot is off on the A100, as for every A100 run.
The script prints `BKO-ULTRAMARINE-INSTALL-OK` when it finishes.

- ISO: `ultramarine-45-live-anaconda-x86_64.iso`, 4,304,371,712 bytes,
  sha256 `98963fed…ee612c8`. It is kept on czerny in
  `/bkoscratch/rebuild-inputs/ultramarine45/`. FyraLabs publish only a
  `.sha256sum`, not a signature, and the script checks the hash.
- The study of the installer is on czerny, in
  `/bkoscratch/rebuild-inputs/ultramarine45/reference/`. `NOTES.md` gives a
  file and line for each fact, `src/` holds the installer's sources from the
  ISO, and `xcheck/` holds the cross-check against the farm guest
  fedora44-uefi's GPT, which Anaconda made.

## How the script replays the installer

The script uses the same approach as kubuntu-bootstrap.sh. The ISO's
`LiveOS/squashfs.img` is in fact EROFS (lz4). It is mounted read-only under a
tmpfs overlay and chrooted into, so the live system's own tools do the work:
sfdisk, mkfs.vfat, mke2fs, cryptsetup, mkfs.btrfs, rsync, setfiles. The
target is mounted inside the live root, at the installer's `/mnt/sysroot`.
Its later steps run in a chroot of the new system, as Anaconda's do. The
rescue kernel needs the `erofs` module, which the script loads (`modprobe
erofs`); if EROFS still can't be mounted, the script stops.

The steps below follow the installer's own order: the installation queue,
then the configuration queue (`boss/installation.py`).

1. **Disk (GPT).** The first usable sector is 34, as parted makes it.
   - p1: starts at 1 MiB, 600 MiB (500 MiB growing to its 600 MiB
     maximum), GPT name "EFI System Partition", vfat made with
     `mkfs.vfat -I --mbr=no`.
   - p2: 2 GiB of ext4 made with `mke2fs -t ext4`, no name, no label,
     not encrypted.
   - p3: the rest of the disk, ending on a MiB boundary, no name.

   On the test's 16 GiB disk, p1 spans sectors 2048–1230847, p2
   1230848–5425151 and p3 5425152–33552383, the same as fedora44-uefi.
2. **LUKS2 on p3.** The settings are blivet's:
   - cipher aes-xts-plain64 with a 512-bit key, and cryptsetup's argon2id;
   - `--sector-size 512` only when the disk's logical and physical sector
     sizes differ;
   - blivet's pbkdf memory cap;
   - the persistent allow-discards flag.

   The mapping is named `luks-<UUID>`. Inside it is btrfs with the label
   `ultramarine` and the subvolumes `root` (/) and `home` (/home). There is
   no swap partition (the system uses zram).
3. **The payload.** The live payload's three rsync passes copy the pristine
   image (`live_image/installation.py`):
   - `-pogAXtlHrDx` with its exclude list;
   - `/boot/efi` with `-rx`;
   - the KIWI fixup's `-rx` pass over boot/grub2, etc/sysconfig and
     usr/lib/grub.
4. **fstab and crypttab.**
   - fstab is written the way libmount writes it: one space between fields,
     sorted by mount point, starting with a blank line. It has four lines,
     and the image's /var/tmp tmpfs line is gone.
   - crypttab holds one line, `luks-<U> UUID=<U> none
     discard,x-initrd.attach`, and is mode 600.
5. **The boot loader.**
   - A new machine-id, `/etc/sysconfig/kernel` (`DEFAULTKERNEL=kernel-core`),
     `kernel-install add` (the BLS entries, dracut, and the 0-rescue entry),
     then `grub2-mkconfig -o /etc/grub2.cfg`.
   - Then EFIGRUB's steps:
     - NVRAM entries labelled `Ultramarine` are removed, and one is made for
       `\EFI\fedora\shimx64.efi`;
     - `gen_grub_cfgstub` and `/etc/default/grub` (`GRUB_CMDLINE_LINUX=
       "rd.luks.uuid=luks-<U> rhgb quiet"`);
     - grub2-editenv, grub2-set-default and `menu_auto_hide=1`;
     - grub2-mkconfig, which writes `/etc/kernel/cmdline` and every entry's
       options line: `root=UUID=<btrfs> ro rootflags=subvol=root
       rd.luks.uuid=luks-<U> rhgb quiet`.
6. **The configuration queue.**
   - Time zone: the `/etc/localtime` link, UTC in `/etc/adjtime`, hwclock,
     chronyd.
   - Services: graphical.target, and `/etc/sysconfig/anaconda`.
   - Localization: `LANG="en_US.UTF-8"`, vconsole `KEYMAP="us"` and
     `FONT="eurlatgr"`, and localed's `00-keyboard.conf` with the US layout.
   - Firewall: `firewall-offline-cmd --enabled --service=ssh`. The Web UI
     never sets a firewall mode, so it stays DEFAULT. NOTES.md misses this
     step.
   - Root: `chage -d "" root`.
   - Initramfs: depmod, then a host-only `dracut -f`.
   - Because / is btrfs, the boot loader steps run again
     (FixBTRFSBootloaderTask).
   - anaconda-ks.cfg and the logs.
   - The final relabel over restorecon -ir's list of directories.
7. **The first boot.** The copied `/.unconfigured` makes Taidan, the vendor's
   setup screen, run before the display manager, and Taidan can't be driven
   unattended. The display manager is Plasma Login Manager (`plasmalogin`;
   the image's `display-manager.service` links to it). The image has no
   SDDM. So
   the script does Taidan's root steps itself, with fixed answers
   (libtaidan `helper.rs`):
   - creates the user `tester` with `useradd -c tester -m -G wheel`, which
     gives the shell `/usr/bin/zsh` from `/etc/default/useradd`, and adds it
     to video;
   - puts a random password in `/root/tester-password` (mode 600; it is
     never printed);
   - sets the host name, `LANG=en_US.UTF-8` (localed's form), the time zone
     Europe/Paris, and NTP;
   - removes both marker files and disables
     taidan-initial-setup-reconfiguration, so the system boots to Plasma
     Login.

   Root stays locked.
8. **For BackShot1.**
   - root logs in by key only (`sshd_config.d/10-backshot1.conf`);
   - the fixed host key is installed;
   - sshd and avahi-daemon are enabled (both are in the image);
   - firewalld's mdns service is added if the zone lacks it.

   No network is needed.

The passphrase is read only by cryptsetup, from the key file on its stdin.
It is never printed, logged, copied or put on a command line. At the end the
script checks that it is in no file under /etc, /root, /boot, /var/log,
/home, /tmp or /var/tmp, and that the initramfs carries no
crypto_keyfile.bin.

The system is left exactly as a stock installer would leave it:
- dracut's systemd-cryptsetup asks for the passphrase at boot, through
  Plymouth;
- there is no key file, and the script adds no BackShot1 hook.

bs1-adopt then picks **family S** (dracut with systemd). Two facts make that
work:
- The command line carries only `rd.luks.uuid`, which doesn't override
  crypttab. The unit test checks this against bs1-luks's own `over` regex.
- `lk_tab_edit` rewrites crypttab to the line below. The unit test runs
  bs1-luks itself, and `lk_put` keeps the file's mode 600.

  ```
  luks-<U>\tUUID=<U>\t/backshot1/keys/disk-passphrase:LABEL=mybig512\tdiscard,x-initrd.attach,keyfile-timeout=30s
  ```

### Shared files that need a change (not this session's)

**bko-holt refuses Ultramarine today, so the BackShot1 cycle would stop at
its first backup.** Ultramarine's os-release says `ID=ultramarine`,
`VERSION_ID=45`, `ID_LIKE=fedora`. `holt/src/osrel.rs` matches only ID
against its `SUPPORTED` table ("Derivatives don't count by their
`ID_LIKE`"), and the table has `fedora 45` but no `ultramarine` row. So
`check_supported` fails in `bko-holt dump` (holt/src/lib.rs, called by
bs1-backup's `bko-holt dump --only-disk`), and `load/layout.rs` refuses it
on restore too. The install, the first boot and bs1-adopt all work without
it; the rehearsal stops after bs1-adopt and bs1-verify, so it would not show
this.

The fix, a source change for a High-effort subagent and the user's OK:
- a row `("ultramarine", "45", "Ultramarine 45")` in `SUPPORTED`;
- an osrel test or scenario like the other derivatives' (bazzite, pika,
  anduinos, neon, elementary);
- then the usual holt build and promotion before the A100 run.

### Where the script is not the installer

- **SELinux labels.** The rescue kernel has no SELinux, so files the script
  makes get no label when they are made. The relabel works around this:
  1. It unmounts the target's /dev, /proc, /sys and /run first.
  2. From the live root, it runs the image's `setfiles` (restorecon's
     engine), with `-r /mnt/sysroot`, the contexts checked against the
     image's binary policy (`-c`), over restorecon -ir's list.
  3. It runs setfiles again over every file still without a
     `security.selinux` xattr.
  4. It stops if any file is still unlabelled, except a file the policy
     gives no label (`<<none>>`, so restorecon leaves it alone) that the
     image has too, of the same type and unlabelled as well. That is only
     `/var/lib/nfs/rpc_pipefs`, which stays as the image has it.

  The ESP is skipped, as restorecon skips a file system that has no labels.
- **os-prober.** grub2-mkconfig runs with `GRUB_DISABLE_OS_PROBER=true`, so
  the rescue system and the backup drive stay out of grub.cfg. The script
  checks that grub.cfg has no `(on /dev/…)` entries.
- **rsync output.** The rsync passes' file lists go to a log in RAM, and only
  the totals are printed.
- **Stand-ins.**
  - The time zone is Europe/Paris. The installer would geolocate it, and
    Taidan would ask.
  - No NetworkManager profile is written. The installer would copy the live
    session's; NetworkManager makes one for the wired port at boot.
  - `/root/anaconda-ks.cfg` and `/var/log/anaconda/*` are notes saying this
    script wrote the system. The first line of anaconda-ks.cfg is still
    `# Generated by Anaconda 45.30`.
  - Taidan's answers are the fixed ones above. Its keyboard page is left at
    the installer's US layout, and its optional dnf, codec and theme steps
    are skipped.

### To check on the first real install (only the rehearsal or a real run can)

- That the rescue kernel mounts the image's EROFS (lz4, big pclusters).
- That setfiles labels everything offline on the rescue kernel. The
  rehearsal checks this by booting enforcing with no AVC denials and by
  `restorecon -nv` finding nothing to change.
- That NVRAM entries survive on the A100's firmware: the efibootmgr entry,
  and the fact that `efibootmgr -B` removes only `Ultramarine` entries. The
  A100 currently holds about 40 entries.
- That Plymouth's prompt takes the typed passphrase, and that once adopt has
  run, the drive's key opens the volume (UNLOCK=drive).
- That the boot reaches Plasma Login with Taidan gone, and that firewalld
  lets in ssh and mdns.

### Safety checks before the erase

- The target is found by serial only; it must be the one disk with that
  serial, not USB, not mounted, and hold neither the ISO, the keys nor the
  rescue system. The device behind each path comes from `findmnt -v`, so a
  btrfs subvolume or bind mount's `[/fsroot]` suffix can't hide it.
- `mkdir` of the work dir is the lock: a second run stops before it sets its
  EXIT trap, so it can't tear down the first run's mounts.
- What sits on the disk's partitions (an old LUKS volume, an LV or md array
  the rescue activated) is taken down children first; any that also sits on
  another disk stops the run instead.

## Rehearsal (QEMU, on a KVM host) — not yet run

**First run (2026-12-11, czerny): stopped in the rescue boot by a wrong
check, not a bad initramfs.** The bootstrap's "checking the boot setup"
looked for `luks-<U> UUID=<U>` in the initramfs's crypttab. dracut 111's
host-only filter (`modules.d/70crypt/module-setup.sh`) keeps the line
(`x-initrd.attach` forces it in), but it rewrites the device field to
`/dev/disk/by-uuid/<U>`. The saved disk's initramfs holds
`luks-<U> /dev/disk/by-uuid/<U> none discard,x-initrd.attach`, and
systemd-cryptsetup with its generators is there. The check now wants
exactly that line (`initrd_crypttab_text`). Saved state:
czerny:/bkoscratch/um45-rehearsal-fail-20261211.

```
ultramarine-bootstrap-qemu.sh TEST_IMG ISO WORK_DIR [PORT]
```

Pick the host with `testvm/pick-host`; the ISO is already on czerny. The
rehearsal uses:
- TEST_IMG, a rescue image from `make-img.sh --test`;
- a 40 GiB NVMe disk with serial `BKOUMTEST`, and the host name `umtest`;
- a fake mybig512: a USB disk with GPT and one 12 GiB XFS partition, staged
  over SSH like the real drive;
- OVMF's Secure Boot build with an empty key store (so Secure Boot is off)
  and 8 GiB of RAM;
- port 2997 by default;
- `DISK_DIR=` to put the NVMe disk image on a cooler disk.

It boots four times:

1. **rescue** runs the bootstrap. It then checks the teardown: no mounts, no
   LUKS mapping and no loop devices left behind, and the NVRAM entry is
   there.
2. **ultramarine**: the passphrase is typed blind (Plymouth). Checks:
   - no failed units (but mcelog.service where mcelog refuses the host's AMD
     CPU, see "Third run"); SELinux enforcing with no AVC denials;
   - the firmware booted `\EFI\fedora\shimx64.efi`;
   - the GPT layout and sizes; the btrfs subvolumes and their compression;
     LUKS2 with allow-discards and argon2id; only zram for swap;
   - fstab and crypttab exactly as the installer writes them;
     `/etc/default/grub`, `/etc/kernel/cmdline` and the BLS entries; the
     ESP's files; the dracut modules in the initramfs;
   - graphical.target and Plasma Login Manager as the display manager,
     running, with Taidan gone; tester in wheel with zsh;
     root locked;
   - sshd, avahi and firewalld running, with ssh and mdns allowed;
   - labels as restorecon expects them, and the passphrase in no file.

   Then bs1-adopt runs twice. The second run must change nothing. The
   record must read `family=S generator=dracut volumes=luks-U:U:S
   label=mybig512 path=/backshot1/keys/disk-passphrase fstype=xfs`, crypttab
   must match `want_crypttab` and still be mode 600, and the installer's
   crypttab must be kept for `--luks-off`.
3. **ultramarine-drive**: nothing typed; it must reach SSH and report
   UNLOCK=drive.
4. **ultramarine-nodrive**: the passphrase is typed after the 30 s
   keyfile-timeout. Expect UNLOCK=attended and no passphrase leak.

**Second run (2026-12-11, czerny): stopped in the rescue boot by a wrong
label check.** After both setfiles passes,
`/var/lib/nfs/rpc_pipefs` was still unlabelled ("1 files still have no
SELinux label"). The disk was fine: it was a copy of the image as it is.
- The image (EROFS, KIWI-built) has exactly two unlabelled entries:
  `/tmp/.XIM-unix`, which the copy leaves out, and `rpc_pipefs`
  (`dump.erofs`: xattr size 0). The policy maps
  `/var/lib/nfs/rpc_pipefs(/.*)?` to `<<none>>`, so setfiles and
  restorecon have no label for it.
- What the installer does: `rsync -X` copies no label, because EROFS lists
  none. rsync 3.4/3.5 sets no xattrs on a new item whose source has none
  (`xattr_diff`), so there is no `lremovexattr(security.selinux)` failure.
  The directory keeps the label the live kernel gave it at mkdir (the live
  boots with `enforcing=0`, but SELinux is on), and `restorecon -ir /var/lib`
  leaves it alone. That label depends on the live session's context and
  rsync's timing, so the script can't reproduce it. It leaves the directory
  as the image has it. At run time the directory is `unlabeled_t` (the
  initial SID `file`), and init_t may mount over it
  (`non_security_file_type`, `init_create_dirs`).
- The fix: the final check asks the image's policy through libselinux
  (`selabel_lookup` on the target's file_contexts). It lets a file off only
  when the policy says `<<none>>` and the pristine image has the same file,
  of the same type, also without a label. Every other unlabelled file still
  stops the run. On the saved disk this lets off `rpc_pipefs` alone. Saved
  state: czerny:/bkoscratch/um45-rehearsal-fail2-20261211.
- An fsmeta/judge comparison against a real install will differ on this one
  directory's `security.selinux`: the real install has the mkdir-time
  label, and this script leaves none.

**Third run (2026-12-11, czerny): the install and its boot were right; two
checks were wrong.** The bootstrap exited 0, the disk booted from NVRAM
with the passphrase typed, and 29 checks passed. Two failed, so by design
bs1-adopt and the later boots were skipped:
- `mcelog.service` failed. Its journal on the saved disk says "AMD
  Processor family 25: mcelog does not support this processor. Please use
  the edac_mce_amd module instead." Czerny's CPU is a Ryzen (family 25),
  and `-cpu host` passes it to the guest. The image ships mcelog enabled
  (mcelog-213, as Fedora does), and it decodes Intel machine checks only.
  The A100's N100 is Intel, so it runs there. The rehearsal's
  `no_failed_unit` now excuses `mcelog.service`, and only that unit, when
  the guest's CPU is AuthenticAMD and the journal shows that refusal (as
  alma-bootstrap-qemu.sh does). The drive and nodrive boots use it too.
- The display-manager check asked for `sddm.service`, but Ultramarine 45's
  KDE has none: the image ships `plasma-login-manager` and its
  `display-manager.service` links to `plasmalogin.service`. The journal
  shows plasmalogin starting with no Taidan. The other conditions held:
  graphical.target, both markers gone, the trigger disabled. The check now
  asks for that link and for plasmalogin to be running. `plasma-setup`, in
  the image but not enabled, stays off.
- The `umount: /mnt/bs1-backup: no mount point specified` after the checks
  was harmless: bs1-adopt, which mounts the drive, never ran. The rehearsal
  now unmounts only a mounted drive and says when bs1-adopt is skipped.
  Saved state: czerny:/bkoscratch/um45-rehearsal-fail3-20261211.

**Fourth run (2026-12-12, czerny): install, boot and bs1-adopt were right;
two checks in the adopt step were wrong.** 41 checks passed, the second
bs1-adopt changed nothing, and the passphrase leaked nowhere. Two failed,
so the drive and nodrive boots did not run:
- `sshd -T` printed `PermitRootLogin prohibit-password`: this OpenSSH
  spells the keyword in mixed case, and the check wanted lower case. The
  check now takes either spelling (as pearOS's and KaOS's do); the value
  stays exact.
- The SELinux check failed on restorecon's own "No such file or
  directory" for `/usr/local/lib/backshot1`, which family S never makes.
  The saved disk, mounted read-only, had every file under the other
  paths (crypttab, `/etc/backshot1`, `/etc/dracut.conf.d`, `/etc/ssh`,
  `/root/.ssh`) labelled as its own file_contexts wants. The check
  (`labels`) now runs restorecon only on paths that exist and keeps its
  output in `restorecon-adopt.txt` (the boot's own check in
  `restorecon-ultramarine.txt`).
- Not covered by the check, and found on the disk: bs1-adopt's
  `/etc/systemd/sleep.conf.d` and its `90-backshot1.conf` are
  `unconfined_u:object_r:etc_t:s0`. The policy wants
  `system_u:object_r:systemd_conf_t:s0` (`/etc/systemd/.+\.conf\.d`), as
  the shipped `system.conf.d` has. `no_sleep` creates them with
  `mkdir -p` and `printf >`, and no restorecon follows. etc_t is readable
  by logind, so nothing breaks, but `restorecon -R /etc` would relabel
  them. Fixed on `fix/bs1-sleep-label` (2026-12-15): `no_sleep` now runs
  `restorecon -v` on the drop-in, and on its directory when that holds
  nothing else, after writing it and also when it is unchanged (machines
  adopted before the fix); never `-R`, and a failure is only a note. The
  rehearsal's `labels adopt` check now covers the path, and `sleep_labels`
  checks that the directory and the drop-in exist and are `systemd_conf_t`
  (`sleep-labels.txt`). Rehearsed with these checks on 2026-12-26 (czerny,
  e02628973, the rescue test image `20261225.d5ed3d3`): PASS, every boot.
  On the real SELinux system both are
  `unconfined_u:object_r:systemd_conf_t:s0` (restorecon without `-F` keeps
  the user), and `restorecon -nvR` finds nothing to change. Records:
  czerny:/bkoscratch/um45-rehearsal-sleep-20261226.
- Also on the disk, not seen by the check: two AVC denials at boot
  (`nnp_transition` and `connectto` for `udevadm settle` in
  `ultramarine-dgpu-detect.service`). They are the image's own at every
  boot. `ausearch -ts boot` missed them, as it would any denial: under ssh
  it reads its empty stdin, not the log, without `--input-logs`. Since
  2026-12-24 the check has that and excuses these two, with the
  `SELINUX_ERR` between them, alone (`no_denial`).
  Saved state: czerny:/bkoscratch/um45-rehearsal-fail4-20261212.

## The farm guest (ultramarine45)

`testvm/make-ultramarine.sh NAME ISO TEST_IMG WORK_DIR` builds the QEMU test
guest ultramarine45 for HoltTest. It runs the rehearsal above in its guest
mode: `ULTRAMARINE_GUEST=NAME` and `ULTRAMARINE_GUEST_SETUP=FILE` (the farm's
setup script). Without them the rehearsal is unchanged. First built on
Cinqcent on 2026-12-14 (the install took 469 s, the disk 6.2 GiB).

- The install goes onto a 32 GiB disk (sparse, about 6 GiB written; the
  rehearsal's is 40 GiB), on virtio (vda, serial BKOUMTEST, partitions vda1
  to vda3), with OVMF without Secure Boot and the host name NAME. The scratch
  (stick and drive, about 6 GiB) goes in TMPDIR, the disk in WORK_DIR.
- The ultramarine boot is the disk alone, with a bootindex, the passphrase
  typed. This firmware has an "EFI Internal Shell", which nobara44's first
  build ended up in. The boot's checks are the rehearsal's, the NVRAM entry
  `Ultramarine` included.
- The setup script then runs in adopt's place:
  - root and `tester` get one password, and `/root/tester-password` goes;
  - multi-user.target becomes the default;
  - `console=tty0 console=ttyS0,115200n8 plymouth.enable=0` goes at the end
    of `GRUB_CMDLINE_LINUX` (where Anaconda puts the arguments),
    `/etc/kernel/cmdline` and every BLS entry's options, then
    `grub2-mkconfig`, which may write the last two again from the first.

  So systemd-cryptsetup asks on the serial console, where console-boot.py
  types the passphrase. The files are written in place, so they keep their
  modes and SELinux labels; `restorecon -v` then names any it had to change.
  No drive or nodrive boot; the run prints `INSTALLED`.
- A check boot then boots the guest as `vm-run-options` says, with
  `--snapshot`, and checks it over SSH (`check-boot.txt`). Then the qcow2
  snapshot `fresh-install` is taken.
- Chopin and Cinqcent have AMD CPUs, so `mcelog.service` fails at every boot
  there ("Third run", above) and the guest's state is `degraded`. The checks
  excuse that unit alone. ht1.sh holds the restored boot to the source's
  state and failed units, so the same failure on both is no difference.

The guest dir holds `ultramarine45.qcow2`, `console-passphrase`,
`root-password`, `id_ed25519`, `uefi-vars.fd` and `vm-run-options`:
`--uefi --no-secure-boot --guest-vars uefi-vars.fd --disk-serials BKOUMTEST --memory 4096`.
Unit tests: `Guest` in `test_ultramarine_bootstrap.py`.

**HoltTest1 `um1`: PASS, approved by the user 2026-12-15** (Cinqcent, 2026-12-14, bko-holt of d402e1c1,
sha256 `ebcc3d5305ad...`, rustic-bko `7098bc27ea65...`). fsmeta: 0
differences, 13 from the boot stage (the kernel's initramfs, grub.cfg, the
BLS entries, load's log, and the directories those are in). judge: 0
differences and 19 ignored (times, usage, btrfs subvolume UUIDs, zram) of
819 fields. The restored disk booted through the Ultramarine NVRAM entry,
its state the source's, `degraded`. Records: Cinqcent
`/bkoscratch/holttest1d/um1/ultramarine45/`; the guest was kept in
`/bkoscratch/ultramarine-wt/vms/ultramarine45` there until 2026-12-26, its
`vms/` link and the ISO's copy removed before.

**Registered in Test2 (2026-12-15, on main after the merge)**, the way
main registered tuxedo (b89ae639, ef745b5a) and deepin25 (aa44d14d):

- `testvm/test2/classes.json`: holt family F (Fedora's, beside fedora44 and
  kinoite44: a Fedora 45 remix with LUKS2, btrfs, shim and GRUB with BLS
  entries) and `holt.uefi` (108 HoltTest2 sources); make-ultramarine.sh
  left `policy.unmapped_ignore`, since guest/spec.json's harness names it.
- `holt/spec.json`: `ultramarine45`, UEFI, nvboot-efivars.sh and
  console-boot.py (systemd-cryptsetup asks on ttyS0 for console-passphrase).
- `guest/spec.json`: `ultramarine45` for GuestTest2 (113 guests): a mutable
  dnf system, so vm-update's Linux.dnf updates it, and the committed
  vm-update types console-passphrase at systemd's prompt. /etc/fedora-release
  links to ultramarine-release, so in-guest.sh removes mcelog, which fails on
  the AMD hosts. Its source rule is S-none, not S-dnf: S-dnf reads
  /etc/yum.repos.d/fedora-updates.repo, and Fedora 45 keeps its repository
  files (fedora-repos 45's, Terra's, RPM Fusion's, ultramarine.repo) in
  /usr/share/dnf5/repos.d, with /etc/yum.repos.d empty (um1's fsmeta). Until
  S-dnf reads that directory too (a guest_judge.py and check-image.sh change,
  which re-keys every GuestTest2 cell), the source check is off for it.
  `established` is false until its first GuestTest2 run.
- `estimates.tsv`: holt 6.45 gm (um1's 387 s), guest 13.98 gm (as
  kubuntu2604's, until measured). `holttest1d/ram-sizes.tsv`: D 14 / MEM 5
  (um1's peaks 10.2 GiB and 2.7 GiB; the peak rule alone gives 12 and 4;
  the first HoltTest2 run's, 10.2 and 2.5 GiB, change neither).
- `holttest1all.batch`'s 1F line, the holttest1d README's 1F row, plan.py's
  source count (108), `rebuild-one.sh`'s `ultramarine45` recipe (the ISO in
  rebuild-inputs/ultramarine45, czerny's; the rescue test image
  kubuntu2604-rescue's, cinqcent's; reserve 8 10), with a test.
- The p2 world has the guest; the goldens were re-blessed (`T2_GOLDEN=bless`:
  the new cells, totals, shifted row ids and gate:selftest's spec digest).
- `holds.json` held it until its first HoltTest2 PASS gave
  holt/tests/corpus its dump (released 2026-12-26, below). The first run was
  the owner's, under the farm claim, on Chopin, which has the folder in
  `vms/ultramarine45`:
  `T2_UNHOLD=ultramarine45 testvm/test2/t2 HoltTest2 ultramarine45 --hosts chopin`.
  After the PASS: its dump (holt/tests/corpus/README.md, Adding a source),
  its measured peak in ram-sizes.tsv, then the hold went.
- `janitor-rules.tsv` parked Cinqcent's `/bkoscratch/ultramarine-wt` (the
  guest's first copy, um1's bko-holt and logs) for 30 days, above
  `/bkoscratch/*-wt`'s 21. It was deleted on 2026-12-26 (below), and its row
  with it.

**First HoltTest2 run: PASS (2026-12-26).** `t2h-20261226T1923-f27e` on
Chopin, from Bigfoot, base 583c022fe, bko-holt code `9e8d230fc832`, ledger
row `chopin-20261226T201255Z-dbb04148`: fsmeta 0 differences, 13 from the
boot stage; the dumps 0 differences, 20 ignored, of 825 fields; the restored
disk booted through the `Ultramarine` NVRAM entry with SELinux enforcing, its
state the source's, `degraded`. Peaks 10.2 GiB of RAM disk and 2.5 GiB of
memory, 402 s.

The corpus dump went in the same day, from that run (corpus README, "Adding
a source"): collected and built twice on Chopin in a private directory (the
same sha256, 21 identifiers, a plan of 142 lines, check_plan ok), `--scan` 0
findings on all six farm hosts and leakscan 0 on Bigfoot, the plans too.
golden_plans' report differed in ultramarine45 only (new, no invariant
broken); plan.txt and plan.json blessed, no other guest's files changed. The
hold's line is out of holds.json, so HoltTest2 runs ultramarine45 without
`T2_UNHOLD`. bko-mondo's matrix and model results, which read the corpus,
have the guest's disks too. A guest with a dump is also a BackShot2 source;
at D 14 this one is slimmed there (testvm/backshot2/README.md, "Slimming"),
and no BackShot2 run has prepared it yet.

**HoltTest from this branch.** On os/ultramarine the guest was not
registered in Test2: that is adding a farm guest, which an OS branch doesn't
do (docs/design/nobara.md,
"The farm guest (nobara44)"). The gate's HoltTest is a by-hand HoltTest1 run
(`ht1.sh`) from `~/backotter-work/ultramarine-wt`, with a bko-holt built from
this branch. ht1.sh reads the guest only from
`~/backotter-work/vms/ultramarine45`, so the run needs a link there, on that
one host, removed after. Everything runs on one host, Cinqcent or Chopin:
the run's D is over the small hosts' RAM disks. From Bigfoot, in this
worktree:

```
H=m@cinqcent.local      # or chopin: what pick-host prints
testvm/pick-host --reserve 14 5 --needs rescuer-uefi --needs debs --hosts cinqcent,chopin
rsync -a --delete --exclude .git --exclude target --exclude /logs --exclude /um-rehearse.sh ./ "$H":backotter-work/ultramarine-wt/
ssh "$H" 'mkdir -p /bkoscratch/ultramarine-wt/iso /bkoscratch/ultramarine-wt/vms && cd /bkoscratch/ultramarine-wt/iso &&
  rsync -a m@czerny.local:/bkoscratch/rebuild-inputs/ultramarine45/ultramarine-45-live-anaconda-x86_64.iso . &&
  echo "98963feddad68572145d038ea129a5fe394a371a3f806b36a5b41ea70ee612c8  ultramarine-45-live-anaconda-x86_64.iso" | sha256sum -c'
```

`--exclude /logs` keeps the rehearsals' logs in Cinqcent's copy.

**1. The guest.** TEST_IMG is the rehearsal's image (sha256 `c9cdeab0…`), on
Cinqcent as below and on Chopin as
`/bkoscratch/rebuild-inputs/nobara44-rescue/rescue-test.img`:

```
ssh "$H" 'mkdir -p /mnt/bko-ram/ultramarine-guest && cd ~/backotter-work &&
  WEAR_TAG=ultramarine45:guest setsid -f ./cmp-run.sh --reserve 8 10 env TMPDIR=/mnt/bko-ram/ultramarine-guest \
    /home/m/backotter-work/ultramarine-wt/testvm/make-ultramarine.sh ultramarine45 \
    /bkoscratch/ultramarine-wt/iso/ultramarine-45-live-anaconda-x86_64.iso \
    /bkoscratch/rebuild-inputs/kubuntu2604-rescue/rescue-test.img \
    /bkoscratch/ultramarine-wt/vms/ultramarine45 >/bkoscratch/ultramarine-wt/make-ultramarine45.log 2>&1 </dev/null'
ssh "$H" 'tail -n 16 /bkoscratch/ultramarine-wt/make-ultramarine45.log'    # ends in Done: ..., or make-ultramarine: WHY
```

`TMPDIR` goes inside the reservation (cmp-run.sh's `sudo -E` drops it), and
cmp-run.sh runs from `~/backotter-work`, so the paths are absolute. A failure
leaves `failed-<time>/` in the guest dir; move the dir away before a rebuild.

**2. bko-holt**, this branch's, as the promoted one has no ultramarine row:

```
ssh "$H" 'rmdir /mnt/bko-ram/ultramarine-guest; mkdir -p /mnt/bko-ram/ultramarine-holt && cd ~/backotter-work &&
  WEAR_TAG=ht1:um1:build-linux ./cmp-run.sh --reserve 3 4 env TMPDIR=/mnt/bko-ram/ultramarine-holt \
    HOLT_SRC=/home/m/backotter-work/ultramarine-wt/holt HOLT_OUT=/bkoscratch/ultramarine-wt/holt-bin \
    HOLT_LOGS=/bkoscratch/ultramarine-wt/holt-logs /home/m/backotter-work/ultramarine-wt/testvm/holttest1d/build-holt.sh linux;
  rm -rf /mnt/bko-ram/ultramarine-holt; ls -l /bkoscratch/ultramarine-wt/holt-bin/bko-holt'
```

**3. HoltTest1 `um1`**, all four phases, in the RAM disk:

```
ssh "$H" 'test ! -e ~/backotter-work/vms/ultramarine45 && ln -sn /bkoscratch/ultramarine-wt/vms/ultramarine45 ~/backotter-work/vms/ultramarine45
  cd ~/backotter-work && WEAR_TAG=ht1:um1:ultramarine45 HT_RAM=1 HT_PORT=2697 HT_HOLT=/bkoscratch/ultramarine-wt/holt-bin/bko-holt \
    setsid -f ./cmp-run.sh --reserve 14 5 sudo -E /home/m/backotter-work/ultramarine-wt/testvm/holttest1d/ht1.sh ultramarine45 um1 \
    >/bkoscratch/ultramarine-wt/ht1-um1.log 2>&1 </dev/null'
ssh "$H" 'tail -n 5 /bkoscratch/ultramarine-wt/ht1-um1.log; tail -n 1 /bkoscratch/holttest1d/um1/ultramarine45/report.txt'
ssh "$H" 'rm ~/backotter-work/vms/ultramarine45'      # once it is done
```

- `um1` ran under `--reserve 16 5`; its peak was 10.2 GiB of RAM disk and
  2.7 GiB of memory, so 14 5 does. If the RAM disk has no room, `HT_RAM=0` under
  `cmp-run.sh --reserve-ssd 14 5` works on /bkoscratch, as Nobara's did.
- The records are in `/bkoscratch/holttest1d/um1/ultramarine45/`. Verify is
  the fsmeta/judge comparison: the user approves `report.txt`,
  `logs/fsjudge.txt` and `logs/judge.txt`.
- Registration, a vm-store publish and the corpus dump go to the main
  machine after the merge (registration: above, 2026-12-15; the dump:
  2026-12-26).

## Real run

The commands below are the A100's; another testbed has its own label,
serial and host name (`testvm/realworld/backshot1/*.conf`).  First put the
files on the testbed's drive:
- `ultramarine-bootstrap.sh` and the ISO in `backshot1/ultramarine/`;
- `keys/disk-passphrase` beside the other keys.

Boot the A100 from the rescue stick, with no second BackOtter disk plugged
in, and run as root:

```
mkdir -p /mnt/bs1-backup && mount -t ext4 LABEL=bs1-a100 /mnt/bs1-backup   # a100.conf's BACKUP_LABEL
bash /mnt/bs1-backup/backshot1/ultramarine/ultramarine-bootstrap.sh S7XMNF0Y787118 \
    /mnt/bs1-backup/backshot1/ultramarine/ultramarine-45-live-anaconda-x86_64.iso \
    /mnt/bs1-backup/backshot1/keys a100
```

It ends with `BKO-ULTRAMARINE-INSTALL-OK`. The first boot asks for the
passphrase on screen. After that:
1. Run `backshot1 stage`, then the adopt step (family S).
2. Reboot once with the drive plugged in and nothing typed.
3. Run the cycle, as for the other Fedora-family runs
   (`testvm/realworld/backshot1/README.md`).

The rehearsal's ultramarine, ultramarine-drive and ultramarine-nodrive
boots cover these steps.

### The run on g3 (2026-12-14): PASS

The user asked for g3 (GMKtec NucBox G3 Pro, i3-10110U, SATA disk
`TTSMA259LX00914`). Local times; the logs' own are an hour earlier (UTC).
Logs on Bigfoot: `~/backotter-work/ultramarine-g3`, and the run's record in
`~/backotter-work/backshot1-runs/TTSMA259LX00914/ultramarine-45-20261214-183514`.
bko-holt was built from 78305652 (sha256 `e273c82bfa5a...`), rustic-bko is
`7098bc27ea65...`.

- **The install**, 19:09 to 19:12:49: `BKO-ULTRAMARINE-INSTALL-OK`, run on
  the rescue stick by `setsid`, apart from the SSH session. The firmware
  followed the new `Ultramarine` entry, first in `BootOrder`.
- **The first boot**: the passphrase typed once, `running`, no failed unit,
  SELinux enforcing.
- **Adopt, twice**: family S, one volume; the second left the initramfs
  alone. After a restart with nothing typed: `UNLOCK=drive`, no failed unit.
- **The backup**: 213,293 files, 8.2 GiB, 3.9 GiB in Bigfoot's REST server,
  all of it read back without error.
- **The restore**, 19:48 to 19:52:52: `RESULT: PASS`. The plan wrote to sda
  alone.
- **bs1-verify: `RESULT: PASS`.** 231,081 files compared: 16 missing, 19
  added, 24 changed, 2 with other xattrs, none unexpected. The drive's key
  opened the volume, the firmware booted the restored entry, the package
  list and the btrfs subvolumes are unchanged, and no unit failed.
- **SELinux denials.** The two of `ultramarine-dgpu-detect.service` (Fourth
  run) were there before the backup. `backshot1 xcheck`'s `selinux` check,
  which failed on any denial then, wasn't run. It parked BackShot1All's row
  on them on 2026-12-31; since then it excuses these two, on Ultramarine alone.
- Nobody logged in at the desktop between the backup and verify: a login
  adds files under /home/tester, which verify would call unexpected.

**Published (2026-12-15).** Chopin's copy (`~/backotter-work/vms/ultramarine45`,
the qcow2's sha256 `5fe0ce51…` equal to Cinqcent's) went in with
`VM_STORE_FLOOR_REFLINK=1 testvm/vm-store publish ultramarine45 --no-relink`
(the user's choice): the plain publish was refused by the floor (6.11 GiB more
would have left 162.76 GiB on /bkoscratch/bko-store, under 200 GiB), the
reflinked copy takes 0.00 GiB new. Version `i26f8171149163b18`, the first.
Cinqcent's `/bkoscratch/ultramarine-wt`, with its copy of the guest, was
deleted on 2026-12-26 with the user's OK (its qcow2's sha256 equal to
Chopin's published copy). `vm-store link ultramarine45` ran there the same
day: `vms/ultramarine45` is the published version, the qcow2's sha256 the
same. `vm-store relink-caches ultramarine45` ran on Chopin on 2026-12-27 (exit
0): Cage, Czerny and Clementi got new links; Cinqcent and Copland already had
theirs. All five cache hosts are on `i26f8171149163b18`.
