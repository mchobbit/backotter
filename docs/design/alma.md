# AlmaLinux 10 on the Thinkpad, by its own installer

BackShot1 on AlmaLinux needs the Thinkpad (the Lenovo A100) installed the way
a person installs AlmaLinux: Anaconda, "Encrypt my data", the partitions
created automatically, no hand-made layout. `testvm/realworld/alma-bootstrap.sh`
does that, hands-free, from the BackOtter rescue system. Its QEMU rehearsal is
`alma-bootstrap-qemu.sh`. Its unit tests are
`testvm/test2/tests/test_alma_bootstrap.py`.

## The release

AlmaLinux 10.3 (x86_64), `AlmaLinux-10.3-x86_64-dvd.iso`:

- Size: 10 824 908 800 bytes.
- sha256: `f74ae9c4a8e7e3e70147534856ea276f71649d16c70b7d3ec80d0905a7b93982`.
- Source: `repo.almalinux.org/almalinux/10.3/isos/x86_64/CHECKSUM`.
- Verified 2026-12-11: gpgv shows a good signature from "AlmaLinux OS 10
  <packager@almalinux.org>". The key is RPM-GPG-KEY-AlmaLinux-10, fingerprint
  `EE6D B7B9 8F5B F5ED D9DA 0DE5 DEE5 C11C C2A1 E572`, the same as on
  almalinux.org/security.
- The ISO, CHECKSUM and key are kept in `/bkoscratch/rebuild-inputs/alma10/`.
- The script pins the size and sha256 and checks both before it does anything.
- The DVD's own metadata: `.treeinfo` carries only the major version
  (`[release] name = AlmaLinux`, `version = 10`; `[general] arch = x86_64`),
  which the script checks; `.discinfo` and `media.repo` say `AlmaLinux 10.3`;
  the volume id is `AlmaLinux-10-3-x86_64-dvd`. The point release is the sha256's.

## The method: Anaconda, kexec'd from the rescue system

Ways we could have done it:

- **Anaconda by kexec (chosen).** The rescue system is Ubuntu's server live
  system. It has no kexec-tools and no dnf, but it has python3 and a kernel
  with `kexec_file_load(2)`. The script does this:
  1. Copies the DVD's `images/pxeboot/vmlinuz` and `initrd.img` to a tmpfs.
  2. Appends a newc cpio holding the kickstart to the initrd.
  3. Loads both through ctypes (x86-64 syscall 320).
  4. Calls `reboot(LINUX_REBOOT_CMD_KEXEC)`. It does not use
     `systemctl kexec`, because casper's shutdown may wait at "remove the
     medium".

  Anaconda then boots as it does from the DVD:
  - Its dracut finds the ISO on the drive
    (`inst.stage2=hd:UUID=<drive>:/<path>`).
  - It loop-mounts the ISO as `/run/install/repo`.
  - It installs from the DVD's BaseOS and AppStream, with no network and no
    `inst.repo`.
- **A one-time EFI entry.** This would need a boot loader of the ISO's on a
  file system the firmware can read. On the Thinkpad that means either the
  disk being erased or a partition added to mybig512. Rejected.
- **Replaying the install with `dnf --installroot`.** The rescue system has
  no dnf. It would also be a re-creation, not the installer. Kept only as a
  fallback.

The bootstrap itself never writes the target disk. Anaconda erases it.

The disk is picked by serial twice:

- On the rescue: exactly one disk with that serial; not USB; not the disk
  holding the ISO, the keys or `/cdrom`; nothing on it mounted.
- In the kickstart's `%pre`, in the installer's own kernel: the same checks,
  plus "not the drive's disk".

`%pre` writes `ignoredisk --only-use=<that disk>`, `clearpart --all` and the
`autopart` line.

## What Anaconda makes

The kickstart picks what a person picks:

- Workstation (`@^workstation-product-environment`: GNOME, gdm,
  graphical.target). The kickstart needs `xconfig --startxonboot` for the
  last part. Anaconda 40.22.3.57 in text mode
  (`startup_utils.set_default_target`) sets multi-user.target whenever the
  kickstart sets no target, and that comes before its "a graphical login is
  installed" check. With `xconfig --startxonboot`, the services module sets
  graphical.target, as a graphical install does. `%post` checks
  default.target.
- The disk; Custom; LVM; "Encrypt my data" (LUKS2); "Click here to create
  them automatically".
- Europe/Paris, US keyboard, en_US.UTF-8.
- Root locked.
- The administrator `tester` (wheel), with a random password in
  `/root/tester-password`.

`autopart --type=lvm --encrypted --luks-version=luks2` is the same partitioning
code as that button, under AlmaLinux's profile (rhel.conf: xfs; `/` up to
70 GiB, `/home` when 50 GiB are left over, swap). It gives:

| part | what | size | on |
|---|---|---|---|
| p1 | ESP, vfat | 600 MiB | /boot/efi |
| p2 | xfs | 2 GiB | /boot |
| p3 | LUKS2 → luks-UUID → VG almalinux_HOST | rest | |
| | LV root, xfs | ≤ 70 GiB | / |
| | LV home, xfs | rest | /home |
| | LV swap | RAM-sized | swap |

The rest is what Anaconda writes on its own:

- The VG is `almalinux_HOST`: autopart names it after the product and the
  host name (blivet's `suggest_container_name`), so `almalinux_thinkpad` on
  the Thinkpad and `almalinux_almatest` in the QEMU rehearsal.
- `/etc/crypttab` is `luks-UUID UUID=UUID none
  discard,x-initrd.attach,link-volume-key=@u::%logon:kdump-cryptsetup:vk-UUID`
  (the last option is for kdump).
- GRUB2 with BLS entries; shim; `\EFI\almalinux\shimx64.efi` in NVRAM.
- `resume=UUID=SWAP-UUID rd.lvm.lv=almalinux_HOST/root rd.luks.uuid=luks-UUID
  rd.lvm.lv=almalinux_HOST/swap` on the kernel's command line.
- dracut with systemd; Plymouth asks for the passphrase.
- SELinux enforcing; kdump as Anaconda leaves it.
- mcelog is installed and enabled. On an AMD CPU (family 0x17 and later)
  EL's mcelog refuses to run (it points to `edac_mce_amd`), so
  `mcelog.service` fails at every boot. BackShot1's failed-unit baseline
  absorbs it. The Thinkpad's CPU vendor decides whether it shows there. The
  QEMU rehearsal passes the host's CPU (`-cpu host`); on an AuthenticAMD host
  its failed-unit check excuses `mcelog.service`, and only that unit.

### What is not the installer's

Each of these has a reason:

- **The passphrase.** `%pre` reads it from `keys/disk-passphrase` on the drive.
  It quotes it with `shlex.quote` (pykickstart splits lines with shlex,
  comments on) and writes the storage lines to `/tmp` in the installer's RAM.
  The passphrase is never on a command line, in the kickstart file, in a log,
  or on the new system. Anaconda's own `/root/anaconda-ks.cfg` blanks it.
  `inst.nosave=input_ks` keeps `/root/original-ks.cfg` from being written; a
  hand install has none either.
- **mybig512's hybrid ISO.** The rescue disk reads as ISO 9660 as a whole,
  because its partitions 1-3 are the rescue image. Dracut's anaconda module
  (`dev_is_on_disk_with_iso9660`) skips every partition of such a disk, so it
  would never find the ISO on p4. When the drive's disk probes as iso9660,
  the cpio carries `/etc/udev/rules.d/61-bko-alma-drive.rules`. That rule
  clears `ID_FS_TYPE` for that disk only, matched by its USB serial and only
  if it is iso9660. Nothing else changes; blivet still protects the drive,
  and `ignoredisk` excludes it.
- **BackShot1's needs (`%post`):**
  - root's `authorized_keys`;
  - `PermitRootLogin prohibit-password` in `sshd_config.d/10-backshot1.conf`;
  - the fixed ed25519 host key from `keys/`;
  - sshd and avahi-daemon enabled;
  - firewalld's `mdns` service, so `HOSTNAME.local` answers before
    bs1-adopt. bs1-adopt adds the same service; doing it twice is harmless.
- **Watching the install.** The logs and a `RESULT` file
  (`BKO-ALMA-INSTALL-OK` or `FAILED`) go to the drive, in
  `backshot1/alma/install-<time>/`. The drive stays read-only except for
  that one copy.
- **No installer sshd on real hardware.** The installer's sshd is not
  started unless the run opts in. AlmaLinux 10.3's lorax templates
  (`70-almalinux/runtime-postinstall.tmpl`) do three things:
  - they blank root's password;
  - they add `install`, UID 0, with an empty password;
  - they install `sshd_config.anaconda` with `PermitRootLogin yes` and
    `PermitEmptyPasswords yes`.

  `sshpw --username=root --sshkey` sets root's hash to `*` (handle-sshpw,
  before sshd starts) but leaves `install` open. So with `inst.sshd`, anyone
  on the Thinkpad's network could get a UID-0 shell in the installer.
  `ALMA_INSTALLER_SSHD=1` adds `inst.sshd` and the `sshpw` line. The script
  refuses it unless `systemd-detect-virt --vm` names a VM. Only the QEMU
  rehearsal sets it, so it can fetch the installer's logs on a timeout;
  there the sshd is reachable only through QEMU's forward on 127.0.0.1.
- **Checks.** Before rebooting, `%post` checks: SELinux enforcing; the
  crypttab line; dracut's systemd, crypt and lvm modules and crypttab in the
  initramfs; BLS entries and `rd.luks.uuid`; the ESP's files; no
  original-ks.cfg.

## BackShot1's unlock: family S, no change needed

dracut with its systemd module is bs1-luks family S:

- crypttab's key field becomes `/backshot1/keys/disk-passphrase:LABEL=mybig512`
  with `keyfile-timeout=30s`.
- `lk_remake` reruns `dracut --force` for each kernel.
- `rd.luks.uuid` does not override crypttab. The `over` pattern matches only
  `rd.luks.options`, `rd.luks.key` and `rd.luks.crypttab`.

The unit tests run `lk_tab_line` and `lk_tab_edit` on Anaconda's line, and the
`over` pattern on an EL10 command line. bs1-luks needs no extension. Gentoo's
systemd LVM-on-LUKS2 and Fedora 45 already passed family S on dracut.

## Rehearsal

`alma-bootstrap-qemu.sh TEST_IMG ISO TOOLS_DIR WORK_DIR [PORT]` sets up:

- A fake mybig512: the rescue image plus XFS p4 at 16 GiB, made as in
  rescue-disk.md R4, with the hybrid MBR put back. It is a USB disk with
  serial BKOMYBIG512, and the rescue boots from it, as on the Thinkpad.
- A blank 80 GiB NVMe (BKOALMATEST). It must be over 50 GiB, or Anaconda
  makes no /home.
- OVMF's Secure Boot build with an empty store, and 8 GiB of RAM.

It runs in this order:

1. **The rescue.** Stage the script, ISO and keys over SSH. Check that a
   wrong serial and the drive's own serial are refused. Run `ALMA_NO_EXEC=1`
   (load, unload, disk still blank). Then do the real run.
2. **The install.** Watch Anaconda's virtio log port until it reboots
   (QEMU `-no-reboot`; timeout 90 min).
3. **First boot**, with the passphrase typed (Plymouth). Check:
   - the layout, crypttab, BLS and command line, dracut modules, ESP files
     and BootCurrent;
   - SELinux enforcing and no AVC;
   - sshd, avahi and firewalld;
   - no passphrase in `/etc`, `/root`, `/boot`, `/var/log` or the drive's
     logs;
   - `RESULT` says `BKO-ALMA-INSTALL-OK`.
4. **`bs1-qemu.py --luks-typed --luks-monitor`** on the installed disk. It
   must PASS and say `(LUKS: S)`.

Planned on czerny, in about 1 to 1.5 h once the ISO is there:

```
cd /mnt/bko-ram && WEAR_TAG=alma:rehearse DISK_DIR=/bkoscratch/alma-wt \
  ~/backotter-work/cmp-run.sh --reserve 6 12 ~/backotter-work/alma-wt/testvm/realworld/alma-bootstrap-qemu.sh \
  <rescue test img> /bkoscratch/rebuild-inputs/alma10/AlmaLinux-10.3-x86_64-dvd.iso <tools> /mnt/bko-ram/alma-wt
```

The bulk goes in `/bkoscratch/alma-wt`: 80G and 32G sparse disks and bs1's
work dir, about 25 GiB written. Delete it on a pass.

### Result (2026-12-12): PASS on czerny

Run 6 passed every step, from `~/backotter-work/alma-wt` (og1/20261211)
under `cmp-run.sh --reserve 6 12`. The rescue image was copland's
`centos10-rescue/rescue-test.img` of 2026-12-11. The tools were bko-holt
0.2.6 built from 90f06230 (static, toolchain 1.94.1) and rustic-bko
0.12.0+backotter.7.

- The installer ran 340 s from the kexec to its reboot.
- The first boot was typed. bs1-adopt chose family S. The boot with the
  drive said UNLOCK=drive, and the boot without it asked after the wait.
- Run `almalinux-10.3-20261212-052106`: 131,604 files compared, 0
  unexpected. The restored system opened from the drive (UNLOCK=drive) and,
  without it, asked.

Runs 1 to 5 failed. Their logs are in czerny's `/bkoscratch/alma-wt/fail-*`.
Each was fixed:

1. The DVD's `.treeinfo` says `version = 10`, not 10.3. The check now takes
   the major; the sha256 pins the point release (73bd36ce).
2. The rehearsal's dry run kexec'd for real: `ALMA_NO_EXEC=1 $RUN` bound the
   variable to `cd` (f5f882b7; on this branch 7c972757).
3. Two wrong expectations. Autopart's VG is `almalinux_HOST`. `mcelog.service`
   fails at every boot on an AMD CPU (e30a8c47).
4. bko-holt dump refused AlmaLinux. 90f06230 adds AlmaLinux 10 beside Rocky
   Linux 10. Its adversarial review found no restore difference. Not decided
   yet: AlmaLinux Kitten, image mode (bootc) and a Btrfs install also pass the
   row, untested.
5. bs1-verify: EL10's cups-filters touches
   `/etc/foomatic/hashes.d/hashes.new` at every boot
   (foomaticrip-upgrade.service; systemd counts a `.new` file as a backup,
   so the "run once" condition never holds). It is REMADE, mtime only
   (5ad2220d).

## HoltTest guest

**The exception (user, 2026-12-12).** An OS branch adds no farm guests
(docs/os-branches.md). As for KaOS and Peppermint OS, the user allowed one:
an `alma` guest for HoltTest1, built on ONE farm host only and kept there,
never put in the vm-store (no `vm-store publish`, no other host's copy). It
is Anaconda's system as `alma-bootstrap.sh` leaves it, booted once.

**How it is built.** `GUEST_OUT=DIR alma-bootstrap-qemu.sh TEST_IMG ISO -
WORK_DIR [PORT]`, DIR `~/backotter-work/vms/alma` on that host (TOOLS_DIR is
bs1-qemu.py's, unused here: `-`). It is the rehearsal's install (the same
`alma-bootstrap.sh` and kickstart, the same serial checks: `BKOALMATEST`, a
wrong serial and the drive's own refused, the dry run), with these
differences:

- **The disk is virtio-blk** (`TARGET_BUS=virtio`, `/dev/vda`, partitions
  vda1 to vda3, the serial given to the device; still 80 GiB, so autopart
  makes `/home`). EL's dracut is host-only, so an NVMe install's images
  have no `virtio_blk`, and ht1.sh boots every guest on virtio. The
  rescue's `lsblk` and the kickstart's `%pre` find the disk by that serial
  as they find the NVMe's; its `TRAN` is empty, not `usb`.
- **The firmware is vm-run's `--uefi --no-secure-boot`:** `OVMF_CODE_4M.fd`
  on a plain q35 (no SMM), with `OVMF_VARS_4M.fd`'s store, for every boot.
  Anaconda's `efibootmgr` makes "AlmaLinux" in the store HoltTest boots
  from. Shim boots with Secure Boot off as well, and nothing in ht1.sh
  needs it on; with it on, the rescue's kernel would be locked down and
  `alma-bootstrap.sh` refuses to kexec.
- **The boots:** rescue and the installer as in the rehearsal (8 GiB);
  then `alma` without the drive and with the guest's 4 GiB (vm-run's
  `--memory 4096`, for GNOME and kdump's reservation; vm-run's default is
  2 GiB), the passphrase typed (Plymouth), with the rehearsal's checks but
  the drive's `install-*/RESULT` (the `%post` runs with `--erroronfail`, so
  an install without `BKO-ALMA-POST-OK` never reboots). No bs1-qemu.py:
  BackShot1 changes the system, and HoltTest restores the installer's.
- The store is not replaced before that boot. Peppermint's first guest
  build fell into OVMF's shell on its rescue boot's store (ac8b9f7a, on
  os/peppermint), because its installer made no entry. Anaconda's
  `efibootmgr -c` puts "AlmaLinux" first in BootOrder, and the boot's check
  that the firmware booted `\EFI\almalinux\shimx64.efi` would fail if it
  didn't.

When every check passes and systemd powered the guest off by itself, it
reads the store back (virt-fw-vars: "AlmaLinux" for
`\EFI\almalinux\shimx64.efi` on a partition, which is ht1.sh's `GV_ENTRY`).
It then makes DIR as `DIR.part` and renames it. It refuses a DIR or
`DIR.part` that exists, before it makes anything. DIR holds what ht1.sh
reads of a guest's folder:

| file | what |
|---|---|
| `alma.qcow2` | the installed disk after the clean power-off (`qemu-img convert`) |
| `uefi-vars.fd` | the store, with "AlmaLinux" (`EFI/BOOT/BOOTX64.EFI`, shim's fallback, is on the ESP too) |
| `vm-run-options` | `--uefi --no-secure-boot --memory 4096` |
| `id_ed25519`, `.pub` | root's login key (the kickstart's `authorized_keys`; `PermitRootLogin prohibit-password`) |
| `luks-passphrase` | the volume's passphrase, as typed (24 lower-case letters and digits, no final newline) |

ht1.sh boots the source and the restored disk each on a copy of
`uefi-vars.fd`. It types `luks-passphrase` on the keyboard through QEMU's
monitor every 30 s from 25 s until SSH answers, and gives it to
`vm-mount --key` and to load's `--key-file`. The guest keeps the host name
`almatest` (VG `almalinux_almatest`) and the rehearsal's fixed host key.

**Where.** ram-sizes.tsv's `alma` row is an estimate, D 11 M 5: ~4.5 GiB
in `/` after the install, so a ~2 GiB repository and a ~5 GiB restored disk
(LUKS data doesn't compress), as Peppermint's pep1 (1.9 GiB, peak 8.3 GiB)
and ubuntu26-luks (8.0 GiB); MEM as kdelinux's 4 GiB guest. D 11 is over
the small hosts' 10 GiB RAM disks, so the guest belongs on a big host,
built where HoltTest1 will run it. The ISO (`/bkoscratch/rebuild-inputs/
alma10/`; the script checks its sha256) and a rescue test image (the
rehearsal's: copland's `centos10-rescue/rescue-test.img`) go to that host's
`/bkoscratch/alma-wt/inputs/`. From Bigfoot, in this worktree:

```
H=$(testvm/pick-host --reserve 11 12 --needs rescuer-uefi --needs debs) &&
  rsync -a --delete --exclude .git --exclude target ./ "$H":backotter-work/alma-wt/ &&
  ssh "$H" 'test ! -e ~/backotter-work/vms/alma && mkdir -p /mnt/bko-ram/alma-guest /bkoscratch/alma-wt/guest &&
    cd ~/backotter-work && WEAR_TAG=alma:guest setsid -f ./cmp-run.sh --reserve 6 12 \
      env TMPDIR=/mnt/bko-ram/alma-guest GUEST_OUT=/home/m/backotter-work/vms/alma DISK_DIR=/bkoscratch/alma-wt/guest \
      /home/m/backotter-work/alma-wt/testvm/realworld/alma-bootstrap-qemu.sh \
      /bkoscratch/alma-wt/inputs/rescue-test.img /bkoscratch/alma-wt/inputs/AlmaLinux-10.3-x86_64-dvd.iso - \
      /mnt/bko-ram/alma-guest/w >/bkoscratch/alma-wt/guest-build.log 2>&1 </dev/null'
```

- `--reserve 6 12` is the rehearsal's: QEMU's 8 GiB in memory; the 80 GiB
  disk and the fake mybig512 (~12 GiB written: the ISO) on `/bkoscratch`.
- `TMPDIR` and the script's variables go through `env`, inside the
  reservation (cmp-run.sh's `sudo -E` drops TMPDIR). cmp-run.sh runs from
  `~/backotter-work`, so every path is absolute.
- It ends with `PASS` (the folder made), or `FAILED:` and the checks. On a
  PASS remove `/mnt/bko-ram/alma-guest` and `/bkoscratch/alma-wt/guest`; on
  a failure move them to `/bkoscratch/alma-wt/fail-guest-N`.
- PORT is the rehearsal's 2993 unless given (the guest's build uses no
  2994: no bs1-qemu.py), so one build or rehearsal per host at a time.

**bko-holt.** AlmaLinux 10 is in `osrel.rs` since 90f06230 (on main), and
the promoted holt-bin (`COMMIT` 25848b09) has it, so ht1.sh needs no
`HT_HOLT`; check the host's `~/backotter-work/holt-bin/linux/COMMIT` first.
To run this branch's own build instead, as Peppermint did:

```
ssh "$H" 'mkdir -p /mnt/bko-ram/alma-holt && cd ~/backotter-work &&
  WEAR_TAG=ht1:alma1:build-linux ./cmp-run.sh --reserve 3 4 env TMPDIR=/mnt/bko-ram/alma-holt \
    HOLT_SRC=/home/m/backotter-work/alma-wt/holt HOLT_OUT=/bkoscratch/alma-wt/holt-bin \
    HOLT_LOGS=/bkoscratch/alma-wt/holt-logs /home/m/backotter-work/alma-wt/testvm/holttest1d/build-holt.sh linux;
  rm -rf /mnt/bko-ram/alma-holt'
```

**The run**, all four phases (`HT_PORT` a free by-hand port from 2690 to
2699, `alma1` the run's name):

```
ssh "$H" 'cd ~/backotter-work && WEAR_TAG=ht1:alma1:alma HT_PORT=2695 HT_HOLT=/bkoscratch/alma-wt/holt-bin/bko-holt \
    setsid -f ./cmp-run.sh --reserve 11 5 sudo -E /home/m/backotter-work/alma-wt/testvm/holttest1d/ht1.sh alma alma1 \
    >/bkoscratch/alma-wt/ht1-alma1.log 2>&1 </dev/null'
```

Without `HT_HOLT=...` it takes the promoted holt-bin. The records end up in
`/bkoscratch/holttest1d/alma1/alma/` (`report.txt`, whose last line is
`RESULT:`; `logs/fsjudge.txt`; `logs/judge.txt`). Like any by-hand ht1.sh
run it writes a HoltTest1 row to that host's Test2 ledger; no Test2 cell
plans it, since the guest isn't in classes.json. Its first passes' peaks
replace the ram-sizes.tsv estimate.

**What to watch** (none of it excused yet):

- judge.py's BOOT_STAGE already covers what load's EL path writes:
  dracut's images (`^boot/initramfs-…`, `var/lib/dracut`), grub2-mkconfig's
  `/boot/grub2` and the BLS entries' options (`^boot/loader`), `/boot`'s
  times and bko-holt's log, with the policy's SELinux labels for what it
  wrote (setfiles on `/boot`, `/var/log/bko-holt`, `/etc/kernel`). Not
  excused: anything on the ESP (`esp_stage`: load installs no loader
  beside `/boot/grub2`), a mode change (EL's initramfs images are 0600,
  as dracut makes them), `/etc/kernel/cmdline`, and `/etc/lvm/devices`
  (load puts it back as restored). rocky10 and
  rocky10-lvm (the same EL10 dracut, grub2 and BLS) pass under these
  rules. No judge rule is planned: a judge.py change re-keys every
  HoltTest cell.
- alma1 (2026-12-12) failed judge on the LUKS2 header alone:
  `config_flags` `allow-discards` absent and `sequence_id` 3 for the
  source's 4. Anaconda makes the flag persistent (`--persistent
  --allow-discards`: one more header write), and load made no flag.
  Fixed in load (2f162e59): for a LUKS2 source with persistent flags,
  the open after luksFormat is `cryptsetup open --persistent <flag
  options>` (allow-discards, same-cpu-crypt, submit-from-crypt-cpus,
  no-read-workqueue, no-write-workqueue, high_priority). That is one
  header write, as the installer's, so the sequence_id matches too
  (confirmed by alma2). A flag load can't set is refused before
  anything is written. The rescue's own mapping gets the flags as well.
  Right after that open, a read-back step (bko-holt's own LUKS2 probe on
  the device, no luksDump) holds the new header's `config.flags` to
  exactly the source's set, order aside, and fails the assemble stage
  naming both sets otherwise: cryptsetup's open prints "Device activated
  but cannot make flags persistent." and still exits 0, and it writes
  only the flags the kernel reports active. Plan line:
  `# check: /dev/vdb3's LUKS2 header has exactly the source's persistent
  flags (allow-discards) (read back by bko-holt's own probe)`. A
  flagless or LUKS1 source gets no such step, nor does a kept header
  (luksHeaderRestore). alma2 ran before this check existed; alma3
  (2026-12-12, cinqcent, bko-holt ed723d2095fe from 23576cb5) ran it on
  real cryptsetup and passed: `RESULT: PASS`, fsmeta 0 differences (15
  from the boot stage), judge 0 differences of 965 fields. Records:
  cinqcent `/bkoscratch/holttest1d/alma3/alma`.
- kdump's own image (`initramfs-…kdump.img`, made at the source's first
  boot) is rebuilt by kdumpctl at a boot that finds it older than what it
  watches: on the restored boot, after fsmeta, so only the dumps could see
  it.
- ht1.sh's SELinux check (enforcing, no relabel pending, no kind of AVC
  denial that the source's own boot lacked) holds `alma*` since 2026-12-27,
  as `rocky*`. The runs so far (alma1 to alma3) were without it. The
  rehearsal checks enforcing and no AVC on the source.
- No holt scenario for AlmaLinux yet: its EL10 path is Rocky 10's, which
  is a HoltTest guest already. One pinning autopart's LUKS2 header
  (argon2id, the key slot and the volume key kept) would be kaos.rs's
  counterpart, if the run shows a need.

### HoltTest1 result (2026-12-12, approved by the user)

The guest was built on cinqcent (`~/backotter-work/vms/alma`, from eaeb9d9d;
not in the vm-store): the passphrase-typed boot passed every rehearsal check.

- **alma1** (promoted holt-bin 0b642f729731): `RESULT: FAIL (1)`, the
  LUKS2 persistent flag above; everything else passed.
- **alma2** (this branch's bko-holt 2f5fd2a582df, from ffd266f1, with
  2f162e59's fix; adversarial review: nothing blocking): `RESULT: PASS`.
  The refusals and the dry run wrote nothing; partition, assemble, format,
  mount, restore, boot and close passed; the restored disk booted alone
  through the source's NVRAM entry ("AlmaLinux", `\EFI\almalinux\shimx64.efi`),
  boot state as the source's, fstab, swap and the LUKS volume up.
  fsmeta: 0 differences, 15 from the boot stage (the rebuilt initramfs,
  `/boot/grub2/grub.cfg`, bko-holt's load log, `/tmp` and `/var/tmp`, and
  five sockets of the running session). judge: 0 differences of 965
  fields, 14 ignored (usage counters, XFS's allocated-inode count, LVM's
  creation host, time and seqno, the rebuilt initrd's size, the dumps'
  times); `config_flags` and `sequence_id` now match. RAM disk peak 7.0 GiB.
  Records: cinqcent `/bkoscratch/holttest1d/alma2/alma`.
  The user approved this restore output (fsmeta/judge) on 2026-12-12.

Review notes for later (not blocking): an unknown flag refuses the whole
restore (a policy choice);
`testvm/compare/compare.py`'s `luks_format` and its README still say load
leaves the flags out; and a resumed load (`--through`, bko-rescue's Go on)
skips an assemble stage whose devices exist, so after a failed flag
read-back the mapping left open makes the rerun skip the check (the
existing resume design, as for the format stage's read-backs; the
review of 23576cb5).

## Real run (the Thinkpad)

Copy these to mybig512's XFS (`LABEL=mybig512`):

- `testvm/realworld/alma-bootstrap.sh` → `backshot1/alma/alma-bootstrap.sh`
- `AlmaLinux-10.3-x86_64-dvd.iso` → `backshot1/alma/`
- `backshot1/keys/disk-passphrase` (`printf '%s'`, no newline), next to the
  existing `authorized_keys` and `ssh_host_ed25519_key{,.pub}`.

On the rescue system, as root:

```
mkdir -p /mnt/bs1-backup && mount -t ext4 LABEL=bs1-a100 /mnt/bs1-backup
bash /mnt/bs1-backup/backshot1/alma/alma-bootstrap.sh S7XMNF0Y787118 \
  /mnt/bs1-backup/backshot1/alma/AlmaLinux-10.3-x86_64-dvd.iso /mnt/bs1-backup/backshot1/keys a100
```

- The script prints `BKO-ALMA-KEXEC`, then SSH drops.
- No SSH while Anaconda installs. Watch the screen, or read the drive's
  `install-<time>/` afterwards.
- BackShot1All's row `bs-alma` (g3) does this by `backshot1 bootstrap
  --kexec` and `wait-install` (docs/design/bs1-all.md); not run yet
  for AlmaLinux (CentOS's passed in QEMU 2026-12-14).
- It reboots into AlmaLinux. That first boot needs the passphrase typed
  (Plymouth), as does every boot until bs1-adopt sets up family S.

### Result (2026-12-12): PASS on the A100

Driven from Bigfoot (`BS1_HOST=192.168.68.54`, a conf with the drive's
`STICK_SERIAL=FC27186B4E209`, so `stage` keeps it and `to-stick` picks the
117 GB stick with mybig512 plugged in too).  The first install was rebooted
by hand about 3 minutes in: with `inst.text quiet` the screen sits still
while packages install, which looks like a hang.  Leave it about 10 minutes.
The second ran through (kexec 14:13, typed passphrase, up 14:20).  bs1-adopt
set family S; the next boot unlocked from the drive.  Phase 1:
almalinux-10.3-20261212-143523, 121,226 files, 4.5 GiB.  `cycle ... 1`:
PASS in 5 min, 131,598 files compared, 0 unexpected, UNLOCK=drive, LUKS UUID
kept, SELinux enforcing.  bko-holt 90f06230, rustic-bko 0.12.0+backotter.7.

## Unverified until the rehearsal

- That `kexec_file_load` works on the rescue kernel with the AlmaLinux
  kernel, and that EFI runtime services (efibootmgr in Anaconda) work in the
  kexec'd kernel. On real hardware the A100's graphics and NIC must also
  come up after kexec.
- The udev rule in the installer's initramfs.
- crypttab's exact options (`discard` is expected).
- No AVCs from the `%post` additions.
- The effects of kdump's "auto" reservation.
