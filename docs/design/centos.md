# CentOS Stream 10 on real hardware (g3), by its own installer

**The QEMU rehearsal PASSES** (rehearsal 4 from 212c3f21 and rehearsal 5
from 56719a7e, 2026-12-12, copland; see "Rehearsals 4 and 5"), and **the
real run PASSES** on the testbed g3 (2026-12-14, run
`centos-10-20261214-103720`; see "The run on g3"). The user chose g3 for it,
not the A100 (2026-12-14); it counts as the
gate's A100 run (user, 2026-12-14). Elsewhere, "the A100" or "the Thinkpad" is the
machine planned until then. How it got
there: the first QEMU rehearsal (2026-12-12,
on copland) installed CentOS Stream 10 and booted it to GDM, but its second
boot failed on SSH: a fault of the rehearsal's QEMU, now fixed (see "First
rehearsal"). The second answered on SSH and failed three checks before
bs1-adopt (see "Rehearsal 2"). Two of the causes are fixed in the
rehearsal. The third is stock CentOS Stream 10: systemd's gpt-auto
generator opens /home a second time. The user chose option A (2026-12-12):
bs1-adopt now names /home's crypttab line `home`, gpt-auto's name, so one
unit opens it with the drive's key. The third passed through bs1-adopt, but
the drive boot hung (see "Rehearsal 3"): under SELinux, the booted system's
systemd-cryptsetup-generator may not make /home's key drive directory.
bs1-adopt now has the initramfs make it.

bko-holt supports CentOS Stream 10 on this branch (see "bko-holt
support"). Its HoltTest1 guest is built and on cinqcent (see "HoltTest
guest"). HoltTest1's verify FAILS there (2 checks), by the order the volumes
open in and /home's mapping name alone; the user approved the restore output
knowing that (2026-12-14; see "The evidence for the restore output").

BackShot1 on CentOS Stream needs the testbed installed the
way a person installs CentOS Stream: Anaconda, "Encrypt my data", the
partitions created automatically, no hand-made layout. This one uses
Anaconda's "Standard Partition" scheme: LUKS2 on plain partitions, no LVM.
`testvm/realworld/centos-bootstrap.sh` does that, hands-free, from the
BackOtter rescue system. Its QEMU rehearsal is `centos-bootstrap-qemu.sh`. Its
unit tests are `testvm/test2/tests/test_centos_bootstrap.py`.

The method is the one `alma-bootstrap.sh` (docs/design/alma.md) uses. Its
code is reused, not shared: the AlmaLinux files are not touched.

## The release

CentOS Stream 10 (x86_64), `CentOS-Stream-10-20261207.0-x86_64-dvd1.iso`:

- Size: 10 988 158 976 bytes.
- sha256: `108b8940f2dd2fb307237b74da3f27e293714c3a1147f41728fad9f6a334640c`.
- CentOS publishes no signature file for the ISO. The script pins the size
  and sha256 and checks both before it does anything. The rehearsal checks
  every RPM in the ISO's BaseOS and AppStream (5703: 964 and 4739) against
  the CentOS Official key, fingerprint
  `99DB 70FA E1D7 CE22 7FB6 4882 05B5 55B3 8483 C65D`. It uses the key file
  the installed system carries
  (`/etc/pki/rpm-gpg/RPM-GPG-KEY-centosofficial*`, the one that holds that
  key alone: `-SHA256`; `-PQC` is another key), imported into an empty
  keyring of the check's own. With that key alone in the keyring,
  "digests signatures OK" means the key signed the RPM. A count other than
  5703 is a HARNESS line: the check broke, and it never passes.
- CentOS Stream 10 is built for x86-64-v3. The script refuses a CPU without
  avx, avx2, bmi1, bmi2, f16c, fma, abm (LZCNT), movbe or xsave. g3's
  i3-10110U has AVX2 (read on g3, 2026-12-14); the script checks the rest.
  The rehearsal runs QEMU with `-cpu host`.

## The method: Anaconda, kexec'd from the rescue system

This is as in alma.md:

- The rescue system has python3 and a kernel with `kexec_file_load(2)`, but
  no kexec-tools. The script loads the ISO's `images/pxeboot/vmlinuz` and
  `initrd.img`. The initrd has a newc cpio appended that holds the
  kickstart, `bko-centos.ks`. Then `reboot(LINUX_REBOOT_CMD_KEXEC)`.
- The installer's command line is
  `inst.stage2=hd:UUID=<drive>:<ISO path> inst.ks=file:/bko-centos.ks inst.text inst.nosave=input_ks quiet`.
  - No `inst.repo`: the DNF source is the image that dracut mounted.
  - No `console=`: Anaconda copies it to the new system (anaconda.conf's
    `preserved_arguments`).
  - No `inst.sshd` on a real machine. The installer's root has an empty
    password (lorax's `runtime-postinstall.tmpl`), and its
    `sshd_config.anaconda` allows root, passwords and empty passwords.
    `sshpw --sshkey` only adds a key; it sets no password. So with the
    installer's sshd up, anyone on the LAN could log in as root, with the
    drive (keys, host key, passphrase, backups) mounted. `--installer-sshd`
    adds `inst.sshd` and the `sshpw` key line for the QEMU rehearsal only,
    whose port QEMU forwards on the host's loopback. anaconda-sshd.service
    starts only with `inst.sshd` (or on s390).
- dracut's anaconda module skips every partition of a disk that reads as
  ISO 9660 as a whole, which mybig512 does (p1–p3 are the rescue image, a
  hybrid ISO). A udev rule in the appended cpio drops that disk's
  `ID_FS_TYPE`, matched by its USB serial. See "The drive's disk in stage2"
  below: this may not be enough.
- `--dry-run` does everything up to the load, then unloads. It prints
  `BKO-CENTOS-KEXEC-DRY`. It is an argument, not an environment variable, so
  sudo cannot drop it; the old `CENTOS_NO_EXEC` is refused if it is set.
- Once the installer's kernel is loaded, any exit before the hand-over (an
  error, Ctrl-C, a dropped SSH session) unloads it again. Otherwise a later
  plain `reboot` of the rescue would boot Anaconda (`systemctl reboot` kexecs
  into a loaded kernel) and erase the disk. The drive's flush and its
  read-only remount come before the load, so nothing slow is left after it.
  If `reboot(LINUX_REBOOT_CMD_KEXEC)` fails in the detached child, the child
  unloads the kernel.
- The kickstart has `text` and `xconfig --startxonboot`. Text mode alone
  leaves the new system on multi-user.target (rhel-10's
  `startup_utils.initialize_default_systemd_target`), while a hand install
  from the DVD boots to GDM. The services module's `process_kickstart` turns
  `xconfig.startX` into graphical.target, and that task runs before `%post`.
  The chroot `%post` checks `systemctl get-default`.

The checks before the kexec are those of kubuntu-bootstrap.sh and
alma-bootstrap.sh:

- Exactly one disk has the serial. It is not USB. It does not hold the ISO,
  KEYS_DIR or the rescue system. Nothing on it is mounted.
- It is at least 64 GiB. Below that, Anaconda makes no /home.
- The ISO and KEYS_DIR are on one xfs, ext4 or vfat file system.
- The ISO's size and sha256 match, and its `.treeinfo` says CentOS Stream 10
  x86_64.
- The lockdown is none, and kexec is not disabled.

The kickstart's `%pre` finds the disk by serial again, in the installer's
own kernel. It also checks that the disk has the size the script saw, and
that it is not the disk holding the drive (`lsblk -nslpo`, list output, as
the script's own `holder()`).

### The drive's disk in stage2 (a known risk)

The udev rule lives only in the installer's initramfs. After switch-root,
stage2's udev probes the disks again with the stock rules, so blivet sees
mybig512 as a whole-disk iso9660 again, while its p4 is mounted at
/run/install/isodir and holds the loop-mounted ISO. rhel-10's
`dracut/anaconda-diskroot` explains why dracut skips such partitions: blivet
does not recognize them, and "it will fail if one of its partitions is
already mounted" (bug 1878784). The rule gets dracut past its guard but does
nothing about that failure. The first rehearsal, whose fake mybig512 copies
the case exactly, showed that blivet copes: the install finished with no
traceback, and `installer-drive-errors.txt` was empty. If it ever does fail (a
storage traceback before `%pre`'s disk work, RESULT FAILED or the install
timeout), the fallbacks are:

1. Carry the rule into stage2: a dracut pre-pivot hook in the appended cpio
   copies it to `/run/udev/rules.d`, which survives switch-root and which
   stage2's udev reads. blivet would then see p4 as an ordinary mounted
   partition, the usual case of an ISO on a USB disk.
2. Put the ISO and keys on a second USB disk that is not a hybrid ISO.

The rehearsal puts the installer-log lines that name the drive's disk with
an error in `installer-drive-errors.txt`, to tie a failure to this cause.

## What Anaconda makes

The storage lines are written by `%pre` into the installer's RAM and read by
`%include`:

```
ignoredisk --only-use=<disk>
zerombr
clearpart --all --initlabel --disklabel=gpt --drives=<disk>
autopart --type=plain --encrypted --luks-version=luks2 --passphrase=<shlex-quoted>
```

This is what a person gets on Installation Destination with the disk
selected, "Encrypt my data", Custom, "Standard Partition", "Click here to
create them automatically", and the old partitions deleted. The evidence is
Anaconda's rhel-10 branch:

- **The profile.** `pyanaconda/modules/storage/partitioning/automatic/utils.py`
  and `platform.py`, with CentOS's profile (`centos.conf`, which inherits
  `rhel.conf`) gives:
  - `file_system_type = xfs`;
  - `default_partitioning`: `/ (min 1 GiB, max 70 GiB)`,
    `/home (min 500 MiB, free 50 GiB)`, `swap`;
  - `efi_dir = centos`.
- **The specs.** `get_default_partitioning` marks every spec
  `encrypted=True`, swap included. /home is dropped when the disk lacks
  50 GiB of free space.
- **The partitions.** For a plain scheme, `schedule_partitions` wraps each
  encrypted request's partition in its own `LUKSDevice` named
  `luks-<partition name>`, which blivet renames `luks-<LUKS UUID>`. With
  `--type=plain` there is no implicit LVM.
- **The platform partitions** are never encrypted:
  - the ESP: vfat, 500 MiB growing to at most 600 MiB, at /boot/efi;
  - /boot: xfs, 2 GiB.
- **The defaults.** anaconda.conf has `luks_version = luks2`. The
  `--luks-version=luks2` is written anyway.
- **The kickstart parser.** pykickstart reads `autopart --type=plain` as
  `AUTOPART_TYPE_PLAIN`. It splits command lines with
  `shlex.split(line, comments=True)`, so `%pre` quotes the passphrase with
  python3's `shlex.quote`. A unit test round-trips one with `'`, `#`, `"` and
  `\` in it.

So the disk gets, on GPT:

| Partition | Encrypted | Contents |
| --- | --- | --- |
| ESP | no | vfat, 500–600 MiB, /boot/efi |
| /boot | no | xfs, 2 GiB |
| / | LUKS2 | xfs, at most 70 GiB, `luks-<UUID>` |
| /home | LUKS2 | xfs, the rest, `luks-<UUID>` |
| swap | LUKS2 | swap, RAM-sized, `luks-<UUID>` |

All three LUKS2 volumes share the one passphrase. Their partition numbers
are blivet's choice, so every check finds a volume by its mount point.

blivet also gives / and /home the Discoverable Partitions types: Linux
root (x86-64), `4f68bce3-…`, and Linux /home, `933ac7e1-…` (storage.log:
"Discovered partition type UUID … for mount '/home'"). The swap's is plain
Linux data. See "Rehearsal 2" for what that does at boot.

Expected beyond the layout (rehearsal 2 saw all of it):

- crypttab has three lines, `luks-<UUID> UUID=<UUID> none discard`, and the
  root's line has two more options:
  `discard,x-initrd.attach,link-volume-key=@u::%logon:kdump-cryptsetup:vk-<UUID>`.
  - `x-initrd.attach` is Anaconda's. Its storage module adds it to the
    volume that holds / ("adding x-initrd.attach option for LUKS device
    containing / volume").
  - `link-volume-key` is kdump-utils'. The kdump addon runs
    `kdumpctl setup-crypttab` before `%post`, so that kdump.service finds
    the root's volume key in root's keyring and can hand it to the crash
    kernel.
- GRUB2 with BLS entries.
- `rd.luks.uuid=luks-<UUID>` for the volumes the initramfs opens: / and the
  swap (`resume=`).
- dracut with systemd. The passphrase is asked through Plymouth.
- shim at `\EFI\centos\shimx64.efi` in NVRAM.
- "Server with GUI" (`graphical-server-environment`, the DVD's default).
- SELinux enforcing, firewalld.
- Europe/Paris, `us` keyboard, en_US.UTF-8.
- root locked. `tester` is in wheel, with a random password in
  `/root/tester-password` (mode 600).

### The passphrase

The passphrase is never printed, logged, copied or put on a command line by
the script. Each place it could end up is covered:

- **The kickstart.** It holds no secret. `%pre` reads the passphrase from
  `/run/install/isodir/<keys>/disk-passphrase` and writes the storage lines,
  umask 077, to `/tmp/bko-centos-storage.ks` in the installer's RAM. A later
  `%post` deletes that file.
- **`/root/anaconda-ks.cfg`** is written without it. The automatic
  partitioning module's `setup_kickstart` sets
  `data.autopart.passphrase = ""`, with the comment "Don't generate sensitive
  information".
- **`/root/original-ks.cfg`** is not written: `inst.nosave=input_ks`.
- **Anaconda's logs.** Neither the kickstart manager nor `read_kickstart`
  logs the kickstart's text, and `%include`'s content is recorded nowhere.
- **The new system's files.** A `--erroronfail` `%post` fails the install if
  the passphrase is in any file under the new system's /etc, /root, /boot,
  /var/log or /tmp (where the chroot `%post`'s own log is).
- **`/var/log/anaconda`.** Anaconda copies its logs there after `%post`
  (CopyLogsTask), so the rehearsal's no_leak check covers them on the
  installed system.
- **The drive.** The logs that go to the drive's `install-<time>/` (every
  `/tmp/*.log`, `/tmp/syslog` and the chroot `%post`'s log) are grepped
  first. Any log that holds the passphrase stays behind and is named in
  `SKIPPED`, and `RESULT` is then `FAILED-LEAK`: Anaconda copies those same
  logs to the new system's /var/log/anaconda after `%post`, so that system
  must not be used or backed up. On a real machine, `RESULT` is the only check
  of this.

### What is not the installer's

The `%post` sections add what BackShot1 needs, as alma.md:

- root's authorized_keys;
- `PermitRootLogin prohibit-password` in `sshd_config.d/10-backshot1.conf`;
- the fixed ed25519 host key, mode 600 root:root;
- `restorecon` on those files;
- sshd and avahi-daemon enabled;
- firewalld's mdns service, so HOSTNAME.local answers before bs1-adopt;
- tester's random password.

The chroot `%post` then checks Anaconda's work and fails the install if it
is not what BackShot1 expects:

- SELinux is enforcing.
- crypttab has three `luks-U UUID=U none` lines.
- fstab has /, /home and swap.
- There is no LVM.
- The initramfs has dracut's systemd and crypt modules and a crypttab.
- BLS entries exist and `rd.luks.uuid=` is on the command line.
- The ESP has EFI/centos's shim, GRUB and grub.cfg, and EFI/BOOT/BOOTX64.EFI.
- There is no original-ks.cfg.
- tester is in wheel.

- The default target is graphical.target.

If all of that holds, and no installer log holds the passphrase, the result
on the drive is `BKO-CENTOS-INSTALL-OK`.

## BackShot1's unlock: family S

dracut with its systemd module is bs1-luks family S. This is the same as
Fedora 45 and AlmaLinux, but with three volumes instead of one:

- Each crypttab line's key field becomes
  `/backshot1/keys/disk-passphrase:LABEL=mybig512`, with
  `keyfile-timeout=30s` and `discard` kept.
- `lk_remake` reruns `dracut --force` for each kernel. The initramfs's
  crypttab then gives / and the swap (early: `lk_early` counts swap devices)
  the drive's key.
- /home is a late volume. systemd-cryptsetup in the booted system opens it,
  with the same key spec, through its keydev mount.
- Under SELinux, the initramfs makes that mount's directory,
  `/run/systemd/cryptsetup/keydev-home` (see "Rehearsal 3"). The booted
  system's generator may not make it there. BackShot1's dracut module
  `98backshot1-keydev` (asked for in 90-backshot1.conf) writes
  `/usr/lib/tmpfiles.d/backshot1-keydev.conf` into the image only. Its
  lines are `d /run/systemd/cryptsetup 0700 root root -` and one line for
  each late volume, here `keydev-home`. The initramfs's
  systemd-tmpfiles-setup makes them, and /run carries them into the booted
  system. bs1-adopt checks the remade image has the lines. `--luks-off`
  removes the module.
- /home's line is renamed `home` (the user's option A, 2026-12-12; see
  "Rehearsal 2"). systemd-gpt-auto-generator opens /home's partition as
  `home`, because blivet gives it the Linux /home type. crypttab's
  `systemd-cryptsetup@home.service`, in /run/systemd/generator, then
  replaces gpt-auto's copy, in generator.late. One unit opens /home, with
  the drive's key. How it works:
  - **When it applies.** bs1-luks's `lk_ga_volume` renames a family S
    volume's line only when all of these hold. The sources are
    systemd-gpt-auto-generator(8) on the image (systemd 257) and upstream
    v257's code.
    - The volume opens late.
    - systemd is init, and the generator is installed and not masked
      (systemd.generator(7)). This is not a container.
    - `systemd.gpt_auto` is not false. The SystemdOptions EFI variable is
      read first, as PID 1's copy in /run/systemd/efivars (there is none
      under Secure Boot), then /proc/cmdline. `rd.systemd.gpt_auto` counts only in
      the initrd, which never looks for /home.
    - The partition is on the root's disk, found as `blockdev_get_root`
      finds it: one device-mapper level down, on a single disk. The disk is
      GPT.
    - The partition's type is Linux /home (`home`) or Linux server data
      (`srv`). It has no no-auto attribute, and it is the first partition of
      that type.
    - /var, /var/tmp and swap are left out: their rules were not verified.
  - **What changes.** Only crypttab's name field. fstab mounts /home by its
    XFS UUID.
  - **When it refuses.** The install is attended (family A) when the old
    name or the volume's UUID is used elsewhere: on the command line, in
    fstab, kdump.conf, dracut's configuration, GRUB's defaults,
    /etc/kernel/cmdline, the BLS entries or /etc/systemd/system. Unit names
    count too (`luks\x2d…`), in file contents and in path names. Stock EL10
    uses neither. It is also attended when crypttab has two lines for the
    volume.
  - **A behaviour change.** An S install whose /home-typed partition fstab
    mounts as `/dev/mapper/luks-<UUID>` used to be adopted. It is now
    family A (attended). Anaconda's fstab mounts by file system UUID, so
    stock EL10 is not affected.
  - **Either name.** Whichever unit won this boot's race, the line is found
    by its UUID. It is renamed in place: no second line is added.
  - **The record.** It names the volume `home:<UUID>:S`, so
    `bs1-verify --unlock` reads `keydev-home`. It also has
    `renamed='home:<UUID>:luks-<UUID>'`, but only for an actual rename.
  - **Undo.** `--luks-off` puts the original crypttab back. The rehearsal
    runs it last, in the no-drive boot, and checks that crypttab is as
    installed.
- `rd.luks.uuid` does not override crypttab. The `over` pattern matches only
  `rd.luks.options`, `rd.luks.key` and `rd.luks.crypttab`.
- The root's kdump options stay. `lk_tab_edit` drops only `keyfile-*`
  options, so the line becomes the drive's key with
  `discard,x-initrd.attach,link-volume-key=…,keyfile-timeout=30s`.
  - systemd-cryptsetup links the volume key into the keyring whatever
    opened the volume, so kdump still finds it.
  - kdump's own initramfs empties its crypttab (99kdumpbase), so the
    drive's key spec never reaches the crash kernel.
  - `kdumpctl setup-crypttab` leaves a line alone when the line already has
    its option.

`bs1-verify --unlock` reads each volume's
`/run/systemd/cryptsetup/keydev-NAME` mount from this boot's journal. All
three volumes (/home's as `home`) are expected to say `drive` with the drive
in, and `typed` without it.

The unit tests check:

- the `over` pattern against an EL10 command line with two `rd.luks.uuid=`;
- with bash 4, `lk_tab_line` and `lk_tab_edit` on three Anaconda lines, and
  that a second edit reproduces the first;
- with bash 4, the same on EL10's real lines (the root's with the kdump
  options), against the line the rehearsal expects after bs1-adopt;
- with bash 4, /home's line renamed `home` on those lines, whichever name
  /home is open as, and a second edit reproduces it.

test_bs1_luks.py covers the rest:
- `lk_ga_name` on a fake sysfs, lsblk and generator directory. Its negative
  cases include `systemd.gpt_auto=0` (on the command line or in the EFI
  variable), a masked generator, a container, another disk, a root on LVM,
  a multi-device btrfs root, MBR, the no-auto attribute and a second /home.
- `luks_adopt` and `--luks-off` on EL10's files, with either name won, the
  reruns and the reboot. The negative cases are `gpt_auto=0`, a Linux data
  partition, an early /home, another family, and the refusals.

The Mac has only bash 3.2, so that bash 4 test skips here. The same two
functions were run by hand under bash 3.2 on 2026-12-11. They gave
`none discard` for each line, and three tab-separated lines ending
`discard,keyfile-timeout=30s`.

For the kdump options, no shared BackShot1 file needs a change. For /home,
bs1-luks gained the gpt-auto rename, and, under SELinux, the key drive
directory made in the initramfs. Other installs, and family S volumes
that gpt-auto does not open, are handled as before.

## Rehearsal

`centos-bootstrap-qemu.sh TEST_IMG ISO WORK_DIR [PORT]` sets up:

- A fake mybig512, as in alma.md: the rescue image plus XFS p4 at 16 GiB,
  with the hybrid MBR put back. It is a USB disk with serial BKOMYBIG512,
  and the rescue boots from it.
- A blank 80 GiB NVMe (BKOCENTEST, host `centest`).
- OVMF's Secure Boot build with an empty store.
- 8 GiB of RAM and `-cpu host`.

It runs four boots, as kubuntu.md's rehearsal:

1. **rescue.** The script, ISO and keys are staged on the drive as
   `backshot1/centos/` and `backshot1/keys/`. A wrong serial and the drive's
   own serial must be refused. `--dry-run` must leave the disk blank with
   nothing loaded. Then the real run. Every run here passes
   `--installer-sshd`. Anaconda is watched through its virtio log port until
   it reboots (`-no-reboot`, timeout 90 min). On a timeout, the installer's
   /tmp logs are fetched over its sshd.
2. **centos.** The disk and the drive, booted from NVRAM, with the
   passphrase typed. Checks:
   - the boot finished and no unit failed. Two stock failures are excused,
     each only on its own evidence (`no_failed_unit`; see "Rehearsal 2"):
     - mcelog.service, when the CPU is AuthenticAMD and mcelog's journal
       says it refuses it;
     - before bs1-adopt, the loser of /home's race between crypttab's
       unit and gpt-auto's, when its journal says the device was in use;
   - CentOS Stream 10 and the host name;
   - Enforcing, and no AVC/USER_AVC/SELINUX_ERR;
   - the layout in the table above (five partitions, three LUKS2, no LVM;
     /home may be open as gpt-auto's `home`);
   - gpt-auto's `systemd-cryptsetup@home.service` is in effect
     (generator.late), and which name won this boot is written to
     `home-race.txt`;
   - crypttab exactly as EL10 writes it (above), BLS and rd.luks.uuid, the
     initramfs modules, the ESP files, and BootCurrent = shimx64;
   - graphical.target and gdm;
   - sshd, avahi-daemon and firewalld (ssh, mdns);
   - root locked, and tester's password file;
   - anaconda-ks.cfg has `autopart --type=plain --encrypted --luks-version=luks2`
     with no `--passphrase` on it, and there is no original-ks.cfg. (Only the
     autopart line is checked: anaconda-ks.cfg also carries the input's
     `%pre` and `%post` bodies, which name the passphrase's file. no_leak
     looks for the passphrase itself.);
   - SELinux labels;
   - no_leak over /etc, /root, /boot and /var/log, and over the drive's
     install logs;
   - `RESULT`;
   - every one of the ISO's 5703 RPMs signed by the CentOS Official key
     (any other count is a HARNESS line);
   - then BackShot1's scripts staged as `backshot1 stage` does, and
     `bs1-adopt` twice:
     - the record is family S, dracut, all three volumes (/home's as
       `home`), xfs, `renamed=home:<UUID>:luks-<UUID>`;
     - each crypttab line has the drive's key, with its options kept
       (the root's kdump options too) and `keyfile-timeout=30s`;
     - /home's line is named `home`, and the log says so;
     - the initramfs crypttab has it for / and swap;
     - the second run is "unchanged; the initramfs isn't remade".
3. **centos-drive.** Nothing typed. No unit failed, and no race is excused.
   /home is on `/dev/mapper/home`, opened by crypttab's
   `systemd-cryptsetup@home.service` (/run/systemd/generator) with its
   `keydev-home` mount. `bs1-verify --unlock` says `UNLOCK=drive`, and each
   volume `drive`.
4. **centos-nodrive.** The disk alone. The passphrase is typed after the
   30 s keyfile-timeout. The result is `UNLOCK=attended`, each volume
   `typed` (/home's as `home`), and no_leak. Then `bs1-adopt --luks-off`,
   from /run: crypttab is as the installer left it, and /etc/backshot1 is
   gone. It adds no boot.

To be run only after the user says so, on a host picked with
`testvm/pick-host --reserve 6 12 --guest …`. It runs from a branch-work copy
(`~/backotter-work/centos-wt`), with the ISO from the rebuild inputs:

```
cd /mnt/bko-ram && WEAR_TAG=centos:rehearse DISK_DIR=/bkoscratch/centos-wt \
  ~/backotter-work/cmp-run.sh --reserve 6 12 ~/backotter-work/centos-wt/testvm/realworld/centos-bootstrap-qemu.sh \
  <rescue test img> /bkoscratch/rebuild-inputs/centos10/CentOS-Stream-10-20261207.0-x86_64-dvd1.iso /mnt/bko-ram/centos-wt
```

`KEEP_SCREEN_ON=HDMI-A-1` (through `env`, after the reservation) rehearses
`--keep-screen-on`: boot 2 then checks the kernel arguments, the dconf
settings and the labels it leaves on the installed system. QEMU has no such
connector, so the picture itself isn't tested.

The ISO is in `/bkoscratch/rebuild-inputs/centos10/` on the farm. The bulk
goes in `/bkoscratch/centos-wt`: an 80G and a 32G sparse disk, about 25 GiB
written. Delete it on a pass.

The virtio NIC sits at one fixed PCI slot (`NIC_SLOT`, `addr=0x10`, so
`enp0s16`) in every boot. See below for why.

When a boot of the installed system never answers on SSH, the rehearsal
leaves three things:

- `ssh-probe-<boot>.log`: the last line of each failed probe's ssh error;
- `screen-<boot>-timeout.png`: a last screendump;
- `usernet-<boot>.txt`: QEMU's slirp table (`info usernet`).

The installed boots also take screendumps later on (up to 450 s).

### The driver's rehearsal (`BS1_KEXEC`): PASS 2026-12-14

`BS1_KEXEC=1` has the install made by the real `backshot1`, run on the QEMU
host, with the arguments of BackShot1All's row `bs-centos`: `bootstrap
--kexec`, then `wait-install`. The VM restarts from the installer into the
installed system by itself, and the checks above follow. `BS1_KEXEC=only`
stops after the driver's part. The script's header has the whole list.

```
cd /mnt/bko-ram && WEAR_TAG=centos:kexec ~/backotter-work/cmp-run.sh --reserve 6 12 \
  env BS1_KEXEC=1 DISK_DIR=/bkoscratch/centos-wt/kexec \
  ~/backotter-work/centos-wt/testvm/realworld/centos-bootstrap-qemu.sh <rescue test img> \
  /bkoscratch/rebuild-inputs/centos10/CentOS-Stream-10-20261207.0-x86_64-dvd1.iso /mnt/bko-ram/centos-wt/kexec
```

- **Boot order.** The stick has no bootindex, so OVMF goes by its NVRAM: the
  stick while the disk is blank, then Anaconda's entry. A BootNext naming the
  stick is planted first; `bootstrap --kexec` must delete it.
- **When the passphrase is typed:** after QEMU's `RESET` event, the
  installer's restart. A kexec gives none.
- **The other ending.** Then the stick is booted first, on a copy of the
  NVRAM: `wait-install` must say that the installer passed, but that the
  machine is on its stick again.
- **No other machine can be reached:** the driver has its own state, locks
  and keys in `WORK_DIR/driver`, and its ssh refuses every address but the
  VM's forwarded port.
- **No `--installer-sshd`**, as on a real machine. A stuck installer leaves
  `anaconda-rescue.log` and the screendumps.
- **What it can't show:** g3's stick switch (`STICK_SWITCH`), a firmware
  that prefers the stick, the search for the machine by name or MAC
  (`BS1_HOST` is set), the copy of the ISO from a farm host, and `bs1-all`
  itself.

**First run, 2026-12-14, copland, `BS1_KEXEC=1`, at dd782eb7: PASS**, all
checks. `bootstrap --kexec` took 37 s (the ISO was on the drive already) and
said `KEXEC=seen`. The installer restarted the VM 369 s after the hand-over,
and `wait-install` passed 64 s after that. With the stick booted instead it
exited 1, as it must. The later boots, `bs1-adopt` and `--luks-off` passed
too. Logs: copland `/bkoscratch/centos-kexec`.

### First rehearsal (2026-12-12, copland, from fb95b14b)

- **Boot 1 (rescue) passed.** Every check held. The ISO's `.treeinfo` read
  `CentOS Stream 10 x86_64`. The installer finished and rebooted in 370 s.
  `anaconda-rescue.log` had no traceback and no passphrase, and
  `installer-drive-errors.txt` was empty: the stage2 blivet risk did not
  trigger. On the drive, `RESULT` said `BKO-CENTOS-INSTALL-OK`, and the
  `%pre` and all three `%post` scripts logged their OK lines. The chroot
  `%post` read graphical.target, so Server with GUI is in the DVD's comps.
- **Boot 2 (centos) failed:** "the installed disk never answered on SSH".
  QEMU ran its full 600 s (13:32:13 to 13:42:19). The SSH wait did not give
  up early.
- **The installed system came up.** Its logs were read afterwards (vm-mount
  `--ro`, the passphrase as key). The one round typed at 30 s opened /,
  swap and /home: there was no second prompt, and GDM's session started at
  41 s. sshd was listening on port 22 at 41 s. The host key, authorized_keys,
  the sshd_config.d drop-in and their SELinux labels were as the `%post`
  made them, firewalld allowed ssh, and sshd, firewalld and avahi were
  enabled. `/var/log/secure` showed no SSH connection at all. The typer's
  later rounds show there as failed GDM logins for tester, as expected. Its
  log was empty: it prints nothing unless something goes wrong.
- **The cause: the NIC changed its name between boots.**
  - Anaconda wrote one connection, `enp0s6.nmconnection` with
    `interface-name=enp0s6`, the installer's name for the NIC.
  - In boot 2 the NIC was `enp0s5`. QEMU hands out PCI slots in the order
    the devices are given, and the rescue boot's `virtio-serial-pci`
    (Anaconda's log port) came before the NIC, which pushed it one slot on.
  - Server with GUI installs NetworkManager-config-server, whose
    `00-server.conf` sets `no-auto-default=*`. So NetworkManager made no
    "Wired connection" for enp0s5, and the NIC stayed `disconnected` with no
    address. slirp's port forward had nothing to reach.
  - The AlmaLinux rehearsal has the same QEMU lines and passed. Its
    Workstation environment has no config-server, so NetworkManager's
    automatic connection covered the renamed NIC.
  - The fix is in the rehearsal only: the NIC's slot is fixed, as above.
    The kickstart is unchanged, because the Thinkpad's installer and its
    installed system see the same hardware. A Thinkpad NIC that comes up
    under another name after the install would get no connection either.

### Rehearsal 2 (2026-12-12, copland, from 38b5a4cb)

Its evidence was read afterwards: the run's work dir, and the installed
image mounted read-only (vm-mount `--ro`, the passphrase as key). The
installed system has no persistent journal, so its logs are
`/var/log/messages` and `/var/log/anaconda/`.

- **Boot 1 (rescue) passed again.** The installer took 370 s.
- **Boot 2 (centos) answered on SSH 50 s after power-on**, with the fixed
  host key: the NIC at its fixed slot fixed rehearsal 1's fault. The boot
  finished `degraded`. These checks passed:
  - CentOS Stream 10, the host name, Enforcing, no AVC;
  - the ESP (600 MiB vfat) and /boot (2 GiB xfs), five partitions, GPT,
    no LVM; the swap in use;
  - crypttab (the old, looser check); BLS entries with `rd.luks.uuid=` for
    / and for the swap; dracut's systemd and crypt modules and a crypttab in
    the initramfs; the ESP's files; BootCurrent = shimx64;
  - graphical.target and gdm; sshd, avahi-daemon and firewalld;
    `permitrootlogin prohibit-password`, root locked; tester; anaconda-ks.cfg;
    the SELinux labels; no_leak; the drive's `RESULT` and its logs.
- **Three checks failed**, so bs1-adopt and boots 3 and 4 did not run:
  "no unit failed" (mcelog.service and
  `systemd-cryptsetup@luks-f64bd032-….service`), "Anaconda's plain layout"
  (/home open as `home`), and the RPM signatures ("( of )").

**Cause 1: mcelog refuses copland's AMD CPU. VM only; fixed in the check.**

- The journal: "mcelog: ERROR: AMD Processor family 25: mcelog does not
  support this processor. Please use the edac_mce_amd module instead." Then
  "CPU is unsupported", exit 1. Copland is an AMD Ryzen 7 255, and QEMU
  runs with `-cpu host`.
- The unit is EL10's stock one. It has
  `ConditionPathExists=!/sys/module/edac_mce_amd/initstate`, so on AMD
  hardware, where edac_mce_amd loads, it is skipped. A VM loads no
  edac_mce_amd, so it runs and fails.
- The A100 is an Intel N100, which mcelog supports, so there it starts
  (docs/design/steamos.md has the A100's hardware).
- Nothing on the installed system changes. The rehearsal's `no_failed_unit`
  excuses mcelog.service only when the CPU is AuthenticAMD and its journal
  says mcelog refuses it, as the AlmaLinux and Ultramarine rehearsals do. A
  failed mcelog on an Intel CPU still fails the check.

**Cause 2: gpt-auto opens /home a second time. Stock CentOS Stream 10, and
the A100 would do the same. Needs the user's decision.**

- **Who opened /home as `home`:** systemd-gpt-auto-generator (systemd
  257-41.el10). Its unit opened `/dev/disk/by-diskseq/1-part5`, the device
  path gpt-auto uses. blivet gave /home's partition the Discoverable
  Partitions type Linux /home (`933ac7e1-2eb4-4f13-b844-0e14e2aef915`).
  gpt-auto opens a LUKS partition of that type, on the root's disk, as
  `home`, whatever crypttab says.
- gpt-auto's man page (on the image) warns of exactly this: it "might
  create conflicts if the same partition is listed in /etc/crypttab with a
  different device mapper device name". It finds "the other partitions on
  the same physical disk as the root partition", with no boot loader
  support needed. So the A100, booted by GRUB from its NVMe, gets the same.
- **Why crypttab's unit failed:** both units started at 15:19:17. Both
  tried the passphrase cached from the initramfs's prompt.
  `systemd-cryptsetup@home` opened the partition first. crypttab's
  `luks-f64bd032-…` then got "Cannot use device … which is in use (already
  mapped or mounted)" and failed, and so did cryptsetup.target's
  dependency. fstab mounts /home by its XFS UUID, so it mounted from
  whichever won. Which unit wins is a race, so it can change from boot to
  boot.
- **It is not ours.** Nothing in the kickstart, the bootstrap or the
  rehearsal opens a volume. The command line names only / and the swap.
  fstab has no mapper names. A person's install, from the same Anaconda
  with the same profile, gets the same partition types.
- **What it does to BackShot1** (from the code and this boot's ordering;
  not run yet):
  - In this boot, sysinit.target waited for cryptsetup.target: "Reached
    target sysinit.target" came right after its dependency failed.
  - After bs1-adopt, crypttab's unit has the drive's key, but gpt-auto's
    `home` unit has none. With nothing typed, it would ask for a
    passphrase, with `TimeoutSec=infinity`. cryptsetup.target, sysinit.target
    and sshd would wait on it, so the drive boot would not answer.
  - bs1-adopt also names each volume by its open (dm) name. When `home`
    won the race in the adopt boot, `lk_tab_line` finds crypttab's line by
    UUID, but `lk_tab_edit` matches by name. It would then append a second
    line, `home UUID=… <key>`, and leave `luks-<UUID> … none discard`
    unchanged. The record would name `home`. (Fixed with option A: the
    renamed line is matched by its old name, its new name or its UUID.)
- **What changed then:** the rehearsal accepts /home open as either name.
  `no_failed_unit` excuses the race's loser in boot 2 only, and only when
  its journal says "in use".
- **The decision: A (the user, 2026-12-12).** It is built as above, in
  "BackShot1's unlock: family S". Boot 2 now records which name won the
  race and checks that gpt-auto's unit is in effect, so bs1-adopt runs.
  The later boots check that crypttab's `home` unit opened /home. The
  options were:
  - **A (recommended):** bs1-luks, family S. When a late volume's partition
    has a type gpt-auto opens (Linux /home as `home`; /srv, /var, /var/tmp
    and swap likewise) and gpt-auto is on, bs1-adopt renames that volume's
    crypttab line to gpt-auto's name.
    - crypttab's `systemd-cryptsetup@home.service` (in
      /run/systemd/generator) then overrides gpt-auto's copy (in
      generator.late). One unit opens /home, with the drive's key.
    - It changes only crypttab, which family S edits anyway. The disk and
      the command line stay as Anaconda left them.
    - It is a shared-script change with unit tests, and the rehearsal's
      record and crypttab checks follow it.
  - **B:** the kickstart adds `systemd.gpt_auto=0` to the kernel command
    line (`bootloader --append`). The install then differs from a person's
    by one kernel argument, and BackShot1 needs no change.
  - **C:** the kickstart's `%post` gives /home's partition the plain Linux
    data type. The install then differs from a person's in the partition
    table.

**Cause 3: the RPM check ran rpmdb under SELinux. Fixed in the check.**

- rpm-signatures.txt: "error: can't create transaction lock on
  /tmp/tmp.…/usr/lib/sysimage/rpm/.rpm.lock (Permission denied)". The check
  ran as root. The script stopped there, so it printed no count.
- `/usr/bin/rpmdb` is labelled `rpmdb_exec_t`. The policy has
  `typetransition unconfined_t rpmdb_exec_t process rpmdb_t`, so
  `rpmdb --initdb` from root's shell runs in the confined rpmdb_t. That
  domain may write `tmp_t`, not the `user_tmp_t` directory that root's
  `mktemp -d` makes. The audit log has no AVC for it: the denial is not
  audited.
- The fix is in the check. It does no `rpmdb --initdb`. `rpmkeys` (bin_t:
  it stays unconfined) makes the database itself on its first `--import`.
  The check then confirms the keyring holds that one key (`rpmkeys --list`),
  and compares the RPMs that pass with the list of all of them.
- This was tried with the image's own rpm 4.19.1.1 (chrooted into the
  read-only image, no SELinux): 5703 of 5703 OK, in 29 s.
- The host side counts. Any count other than 5703, none included, is a
  HARNESS line that fails the run.

### Rehearsal 3 (2026-12-12, copland, from 671c1a4e)

The evidence was read afterwards:
- the work dir, by grep and tail;
- the installed image, mounted read-only (vm-mount `--ro`);
- the image's SELinux policy, from its CIL modules under
  /var/lib/selinux/targeted/active;
- the drive's XFS, mounted read-only.

A throwaway qcow2 overlay of the image was then used to run the image's own
systemd-cryptsetup-generator and dracut in a chroot. The overlay was
deleted afterwards. The journal is not persistent, and the drive boot
never reached rsyslog. So the cause comes from the policy and the code, not
from the boot's log.

- **Boots 1 and 2 and bs1-adopt passed.** gpt-auto's `home` won boot 2's
  race. The RPM check passed: 5703 of 5703.
- bs1-adopt passed every check:
  - /home's line became `home`, with the drive's key and
    `keyfile-timeout=30s`;
  - the initramfs's crypttab gives / and the swap the drive's key;
  - a second bs1-adopt changed nothing.
- **The drive boot (centos-drive) never answered on SSH.** The probes timed
  out for 405 s. The console log ends at GRUB's "Booting". Every
  screendump shows Plymouth's spinner, with no passphrase prompt.
- **How far it got.** The initramfs did open / and the swap with the
  drive's key: nothing was typed, and the root file system's
  `/var/lib/systemd/random-seed` was written 8 s after GRUB. That is the
  booted system's systemd-random-seed. No file of the boot's after that
  is on the disk. /var/log/messages ends with boot 2's shutdown, so the
  boot stopped before rsyslog, in sysinit.

**Cause: SELinux stops systemd-cryptsetup-generator from making
`/run/systemd/cryptsetup/keydev-home`. Stock policy. The A100 would hang
the same way.**

- systemd v257's generator (src/cryptsetup/cryptsetup-generator.c,
  `generate_device_mount`) mounts a line's key device on
  `/run/systemd/cryptsetup/keydev-NAME`, and mkdirs that directory itself.
  Only EEXIST is allowed. Any other error fails `create_disk`, and the line
  gets no unit. The other lines are still done.
- In the booted system the generator runs as
  `systemd_cryptsetup_generator_t`
  (`typetransition initrc_domain systemd_cryptsetup_generator_exec_t`).
  EL10's policy (the image's CIL) gives that domain, and its attributes
  (`systemd_generator`, `daemon`, `domain`), only `getattr open search` on
  /run/systemd's `init_var_run_t`. There is no `add_name` and no `create`.
  The domain is not permissive.
- / and the swap open in the initramfs, which has no SELinux policy. There
  the generator made their directories, and /run carries them into the
  booted system. There, mkdir finds them (EEXIST, which Linux returns
  before any permission check), so their lines get units. This is why
  AlmaLinux's rehearsal, with a single early volume, passed.
- /home opens late, so `keydev-home` did not exist. In the booted system
  crypttab's `home` line got no unit. So the unit in effect was
  gpt-auto's `systemd-cryptsetup@home.service`, from generator.late, with
  no key. fstab's /home (`x-systemd.device-timeout=0`) and
  `dev-mapper-home.device` (`JobTimeoutSec=infinity`) wait with no time
  limit, and sysinit.target and sshd wait with them.
- gpt-auto's unit then needs a passphrase. No prompt is seen in the
  screendumps. Either the boot waits on that prompt, or the job waits
  without one. Which of the two was not settled. Either way nothing opens
  /home unattended.
- **Ruled out:**
  - The initramfs has xfs, usb-storage, uas and sd_mod. Its crypttab gives
    / and the swap the key, and the initramfs evidently opened them.
  - The drive's key files have no SELinux label, so they read as
    `unlabeled_t`. systemd-cryptsetup is `bin_t` and so runs as `init_t`,
    which may read `unlabeled_t` files and directories, and may mount on
    `init_var_run_t`. The only denial on the path is the generator's.
  - The image's own generator, run in a chroot without SELinux, writes the
    expected units for all three lines.

**Fix (bs1-luks, `lk_kd_setup`).**

- On family S with dracut, when SELinux is on and a volume opens late,
  bs1-adopt adds the dracut module `98backshot1-keydev`
  (`add_dracutmodules`, `check` 255).
- **When SELinux counts as on.** Either selinuxfs is mounted
  (`/sys/fs/selinux/enforce`), or /etc/selinux/config's last `SELINUX=` is
  `enforcing` or `permissive`. An adopt run in a boot with `selinux=0`
  must still serve the next normal boot. The module is not added on every
  S:dracut install with a late volume: one without SELinux needs no
  module, and keeping it out leaves those installs as they were.
- That module writes `/usr/lib/tmpfiles.d/backshot1-keydev.conf` into the
  image only, not into the root's tmpfiles.d. Its lines are
  `d /run/systemd/cryptsetup 0700 root root -` and
  `d /run/systemd/cryptsetup/keydev-NAME 0700 root root -` for each late
  volume, with the generator's own mode.
- The initramfs's systemd-tmpfiles-setup makes the directories. The booted
  system's own tmpfiles never read the file.
- **Why search is enough.** At switch-root, systemd's mount_setup relabels
  /run after it loads the policy. So the directories are `init_var_run_t`
  in the booted system, like the rest of /run/systemd. The generator's
  mkdir stops at EEXIST, which Linux returns before any permission check,
  so it needs no more than search.
- **Newer policies.** Some label a new `cryptsetup` directory in
  /run/systemd by name (`init_pid_filetrans`). They are still hit whenever
  an early volume exists: the initramfs made the directory, and the
  relabel made it `init_var_run_t`.
- **Kernel updates.** Later kernel and dracut updates keep the module,
  because 90-backshot1.conf asks for it. That is intended:
  `--luks-off` removes both.
- **Checks.** bs1-adopt says so ("SELinux: the initramfs makes …").
  `lk_check` fails when the remade image lacks a line. It also fails when
  the image has no `systemd-tmpfiles` or no
  `sysinit.target.wants/systemd-tmpfiles-setup.service`, since then
  nothing would run the file.
- The module's `depends()` names systemd alone, on purpose. An old dracut
  whose systemd module lacks systemd-tmpfiles still builds, and the check
  above refuses that image.
- **Names.** A late volume whose name is not plain (`[A-Za-z0-9._:-]`) makes
  the install attended. systemd's `keydev-NAME-umount.service` must be a
  valid unit name, so `+` and `@` are out.
- **Not handled:** a late `header=FILE:DEV` line's `headerdev-NAME`. Under
  a policy that labels /run/systemd/cryptsetup by name, and with no early
  volume, the module's `d /run/systemd/cryptsetup` line makes that
  directory `init_var_run_t`, so the generator couldn't add
  `headerdev-NAME` to it. bs1-adopt makes no headerdev directory.
- Other families, other generators and installs without SELinux are
  unchanged.
- Tried on the image: its dracut built an image with the module and the
  file. Its systemd-tmpfiles made `keydev-home`, mode 0700, from that file.

**What the rehearsal checks now.**

- In adopt:
  - bs1-adopt says the initramfs makes `keydev-home`;
  - the remade image's tmpfiles.d file makes it, for /home alone;
  - the image has systemd-tmpfiles and
    `sysinit.target.wants/systemd-tmpfiles-setup.service`;
  - the second adopt's sums include the module.
- After `--luks-off`: the module is gone.
- **Capture.** A boot whose SSH never answers now also gets an Esc through
  QEMU's monitor after the last screendump, and then
  `screen-NAME-details.png`. That is Plymouth's details view, with
  systemd's status lines ("A start job is running for …", or a
  passphrase prompt), which `rhgb quiet` hides. The installed system's
  configuration is not touched.

### Rehearsals 4 and 5 (2026-12-12, copland): PASS

Rehearsal 4 ran 212c3f21 (the keydev module), rehearsal 5 ran 56719a7e (its
review fixes: the stricter initramfs check, SELinux from its config). Both
ended `PASS`, exit 0, with 71 and 72 checks ok and no FAIL or HARNESS line:

- rescue, the refusals, `--dry-run`, the kexec and the install (370 s);
- the installed system's checks, and all 5703 BaseOS and AppStream RPMs
  signed by the CentOS Official key, now under SELinux on the installed
  system;
- in boot 2 crypttab's unit won the /home race both times (rehearsal 3 saw
  gpt-auto's win), so the rename has run from both starting points;
- bs1-adopt twice: the rename, the keydev module in the remade initramfs
  and, in rehearsal 5, systemd-tmpfiles and its `sysinit.target.wants` link
  found in CentOS's real image;
- centos-drive: `UNLOCK=drive`, each volume `drive`, /home as `home`,
  opened by crypttab's `systemd-cryptsetup@home.service` from
  /run/systemd/generator with the keydev-home mount, and no failed unit:
  gpt-auto's leftover dependencies did no harm;
- centos-nodrive: `UNLOCK=attended`, each volume `typed` after the 30 s
  keyfile-timeout; then `--luks-off` put crypttab back byte for byte.

Each run's logs are in copland's `/bkoscratch/centos-runN-wt`; the disk
images were deleted.

### The rehearsal with `--keep-screen-on` (2026-12-14, copland, from b34710f2)

The install and boot 2 passed but for two checks, so bs1-adopt and the last
two boots didn't run. gdm's `idle-delay` read 300 and its
`sleep-inactive-ac-type` 'suspend', the schemas' defaults. **The check was
wrong, not the install** (a throwaway overlay of the installed disk, booted):

- The check ran `gsettings` as gdm in root's SSH environment. There
  `XDG_DATA_DIRS` starts with `/root/.local/share/flatpak/exports/share`,
  where gdm may not look. dconf stops at that error: "Unable to open
  …/dconf/profile/gdm: Permission denied … using the null configuration".
  tester's `user` profile is in /etc/dconf, which is looked in first.
- The running greeter (GDM 47: user gdm) has `DCONF_PROFILE=gdm` and a
  `XDG_DATA_DIRS` of its own. Its gnome-shell has /etc/dconf/db/gdm open, and
  `gsettings` in its environment gives 0 and 'nothing'.
- Left alone for 414 s, the greeter kept the output on (mutter's
  PowerSaveMode 0, the connector's dpms `On`). With the two dconf files
  removed and gdm restarted, it was off at 360 s (PowerSaveMode 3, `Off`).

The check now asks in the running greeter's own environment, and that its
gnome-shell and gsd-power have the gdm database open. `centos-bootstrap.sh`
is unchanged. Try 2, from 9779fe03 with that check, PASSES (82 checks). Both
tries are in copland's `/bkoscratch/centos-screen-wt/try1` and `try2`.

## bko-holt support

CentOS Stream 10 has its own row in `holt/src/osrel.rs`'s SUPPORTED:
`("centos", "10", "CentOS Stream 10")`. It is taken by its `ID` only,
never by `ID_LIKE`: ID=rhel, a rebuild whose `ID_LIKE` names centos, and
`centos-stream` are refused, as are CentOS Linux 7 and 8, Stream 9 and any
11. Load then uses the EL10 path that Rocky 10 and AlmaLinux 10 use. It
picks its tools by the target's files (grub2-mkconfig, dracut, setfiles),
not by the ID. Dump and load both refuse a system that has no row.

**The audit of the dump and load path** (the layout was covered already;
one restore-path change came later, for the swap's crypttab line, below):

- **Three LUKS2 volumes on plain partitions, no LVM.**
  - The assemble stage runs one `luksFormat` per partition. Each keeps
    the source's UUID (`--uuid`), cipher, key size, sector size (4096),
    data offset, metadata and keyslot sizes and argon2id cost.
  - Each volume is opened under its crypttab name, `luks-<UUID>`. The open
    is found by dm name or by `UUID=` (load's `crypttab_entry`).
  - /home may have been open as gpt-auto's `home` at the dump. It is
    still opened as crypttab's `luks-<UUID>` for the restore, so the plan
    is the same whichever unit won the race (`centos10_home_race_plans_the_same`).
- **GPT types are kept.** sfdisk gets every partition's `type=` and
  `uuid=`, plus the table's `label-id`. That includes /home's Linux /home
  (`933ac7e1-…`) and the root's Linux root (x86-64) (`4f68bce3-…`). So
  the restored /home is gpt-auto's `home` again, race included.
- **LUKS UUIDs and persistent flags are kept.** Anaconda's persistent
  `allow-discards` goes back through `cryptsetup open --persistent
  --allow-discards` right after `luksFormat`: one header write, so the
  `sequence_id` matches too (2f162e59 and 23576cb5, from AlmaLinux's
  alma1). The header's flags are then read back by bko-holt's own probe.
  The installer's header has no tokens.
- **crypttab is restored as a file,** with its kdump options. Load reads
  only the name and the device. `discard`, `x-initrd.attach` and
  kdump-utils' `link-volume-key=@u::%logon:kdump-cryptsetup:vk-<UUID>`
  come back byte for byte; the dump records them.
- **dracut runs in the chroot with the restored crypttab.**
  `DRACUT_EACH_KERNEL_TAB` (a source with a crypttab) remakes each kernel's
  image with that image's own modules, the resume module, `95resume.conf`
  and the crypttab lines it had. kdump's own image is rebuilt by kdumpctl
  at a later boot.
- **GRUB, BLS and the ESP** take the EL arm: grub through shim, from
  `BootCurrent`, grub2-efi-x64 and shim-x64.
  - The ESP's files (EFI/centos's shim, GRUB and stub grub.cfg, and
    EFI/BOOT/BOOTX64.EFI) are restored as they were. There is no
    grub2-install.
  - `grub2-mkconfig -o /boot/grub2/grub.cfg` is remade. The BLS entries
    and their options are restored.
  - The NVRAM side runs `efi-dedupe`, then one `efibootmgr --create
    --label 'CentOS Stream' --loader '\EFI\centos\shimx64.efi'`.
- **SELinux:** the restored files keep their labels (the backup's xattrs).
  `setfiles` then labels only the files the boot stage wrote and the mount
  points load made. There is no `/.autorelabel`.

**Tests.**
- `osrel.rs`'s `centos10` covers the row, the parse of CentOS Stream
  10's os-release, the refusals and never-by-ID_LIKE. `almalinux10` now
  finds centos supported by its own row. `refuses_other_systems` checks
  that the message is `supported_names()` whole, not a hard-coded list.
- `holt/src/scenarios/centos.rs` covers the installed layout as rehearsal
  2 saw it, dumped and planned:
  - every type and PARTUUID;
  - three `luksFormat` with their UUIDs, and the persistent flag opened
    under crypttab's names and read back;
  - the xfs and swap UUIDs, /home mounted from `luks-<UUID>`;
  - in the boot stage, dracut, then grub2-mkconfig, then efi-dedupe, then
    "CentOS Stream", then setfiles, with no grub2-install.
  - `luksFormat`'s every figure pinned: key size, offset, argon2id's
    memory, parallelism and iterations, hash, metadata and keyslot sizes.
  - `centos10_backshot1_adopted`: the system after bs1-adopt, which the
    A100 run backs up. Every crypttab line has the drive's key
    (`/backshot1/keys/disk-passphrase:LABEL=mybig512`) and
    `keyfile-timeout=30s`; /home's line is `home`; three `--key-file`s.
    No problem; /home's volume is made, opened, formatted and mounted as
    `home`; no keyslot step for the drive's key; nothing in the plan
    touches 90-backshot1.conf, the 98backshot1-keydev module or
    /etc/backshot1, which come back as files with the backup; the boot
    stage is the installer's system's.
- `refuses_other_systems` checks the refusal message whole, and every
  SUPPORTED row has its own `assert!(supported(ID, VERSION_ID))` line.
- Redaction: `release_label` keeps CentOS Stream's DVD label
  (`CentOS-Stream-10-BaseOS-x86_64`), as it keeps AlmaLinux's.
- The full suite runs once per change, with `testvm/holt-warm test
  linux-og-centos`.

**The swap's crypttab line in the remade initramfs** (found 2026-12-13;
fixed 2026-12-14, the approach and then its restore output approved by the
user, on the evidence below). dracut
107-11.el10, CentOS Stream 10's (read from the pinned ISO's RPM):

- Host-only, 90crypt's `module-setup.sh` filters `/etc/crypttab` into the
  image. A line goes in when its options have `force` or
  `x-initrd.attach`, or when its device is a crypto_LUKS device in
  `host_fs_types`. Nothing else, `install_items` aside, puts crypttab in.
- `host_fs_types` comes from the host devices and what is under them: the
  mount points `/`, `/boot`, `/usr` and the like, `--add-device`, fstab's
  `x-initrd.mount`, and the swaps in `/proc/swaps` that fstab names
  (`/usr/bin/dracut`, "TODO - with sysroot, /proc/swaps is not relevant").
- Load's dracut runs in the chroot with the rescue's /proc bound in, and
  the rescue has no swap on. So the remade image kept the root's line
  (`x-initrd.attach`) and lost the swap's. The source image had it: it was
  made on the running system, its swap on.
- **Anaconda's system** boots the same either way. The command line's
  `rd.luks.uuid=luks-<the swap's UUID>` makes the swap's unit in the
  initramfs, and the one typed passphrase is cached for it.
- **The BackShot1-adopted system** (the A100 run's) differs at boot.
  bs1-adopt's 90-backshot1.conf has no `install_items+=" /etc/crypttab "`:
  bs1-luks adds that only when the first remake's image lacks a line
  (`LK_TAB_MISSING`), and rehearsal 5's remake had both lines. The swap
  gets the drive's key only from the image's crypttab. Without that line,
  `rd.luks.uuid` opens the swap with no key, and nothing typed is cached
  (the root opened with the drive's key). The restored A100 would have
  waited at a passphrase prompt for the swap.

**The fix** (`dracut_keep_tab!` in `holt/src/load/commands.rs`). The remade
image keeps the crypttab lines the source's image had, the rule its kernel
modules and resume already follow:

1. Before dracut, the restored image's own `etc/crypttab` is read
   (`lsinitrd -k KVER -f etc/crypttab`), when its listing names one.
2. dracut runs exactly as before.
3. The new image's crypttab is read. A line is lost when the restored
   image had its device, the new one doesn't, and the restored
   `/etc/crypttab` still names it.
4. Only when a lost line's device is a block device in the chroot, named in
   a way that stays the same (below), dracut runs a second time, with
   `--add-device` for that device and those under it in sysfs (a partition's
   disk, an LV's PVs, an array's members). dracut then writes the line
   itself. If that run fails, the first command runs again and its status is
   the step's: when it fails too, so does the step, with dracut's status.
5. After the last run the image is read once more. Lines still lost are
   named in one warning on stderr, `warning: the remade initramfs of kernel
   KVER lacks crypttab lines the restored one had: NAME (DEVICE); …`. Lines
   whose device isn't there get one of their own, ending in `device not
   found`. They are in load.log and on the terminal (the step is a
   `Cmd::warns`, only for a source with a crypttab). The step's status stays
   dracut's. A line that `/etc/crypttab` no longer has
   isn't named: the source's own next dracut would have dropped it too.

Gentoo's step with GRUB (`DRACUT_ONE_IMAGE_KEEP_MODE_TAB`; user, 2026-12-14)
also puts back the image's mode and owner. They are read before the first
dracut and set after the last, and only when dracut succeeded, as without a
crypttab. Its systemd-boot step (`load/gentoo_bls.rs`) and PCLinuxOS's
(`load/mkinitrd_rh.rs`) use `DRACUT_ONE_IMAGE_TAB`.

- **Why not `--add-device` at once.** It would change the command, and with
  a host-only command line the image, of systems whose rescue dracut counts
  the device already. Comparing afterwards asks dracut itself, instead of
  repeating its rules.
- **Why MAJ:MIN, not the name.** `--add-device` puts its argument in
  `user_devs` (dracut 107 and 109; `host_devs` in 049 and 059). Two things
  read it there:
  - `_get_fs_type` takes a MAJ:MIN (`/dev/block/$1`, the form dracut itself
    gets from `find_block_device`) as well as a /dev path, but no `UUID=`.
  - 99base, with `hostonly_cmdline=yes` (not EL10's: 01-dist.conf says
    `no`), makes the boot wait without a time limit for each `/dev/?*`
    name. The source's image had no such wait: 99base leaves swaps out. A
    MAJ:MIN isn't such a name, so none is added.
- **The forms of field 2.** `UUID=`, `PARTUUID=`, `ID=`, `LABEL=` and
  `PARTLABEL=` are looked up under /dev/disk. Comments and blank lines are
  skipped. 90crypt writes the line into the image with `/dev/disk/by-uuid/…`
  for `UUID=`, so devices are compared, not text.
  - Given to `--add-device`: the five above, `/dev/disk/*`, `/dev/mapper/*`,
    `/dev/md*`, and any other name of a device-mapper device (one with a
    `dm` directory in sysfs), so `/dev/VG/LV`, but not `/dev/dm-N`.
  - Not given, only named in the warning when lost: everything else. A
    kernel name (`/dev/sda3`, `/dev/dm-1`) may be another device in the
    rescue system.
  - 90crypt 107 itself translates only `UUID=`, `PARTUUID=` and `ID=`. A
    `LABEL=` or `PARTLABEL=` line without `force` stays lost, and is named.
- **What is under a device.** `..` in sysfs is followed only to a block
  device, as dracut's `check_block_and_slaves_all` does. An NVMe disk's `..`
  is its controller, whose `dev` is a character device's number (`236:0`);
  as a block device that number is another device or none. g3's disk is SATA
  and the QEMU cycle's virtio, so only the unit tests show this, also after
  the g3 run: their fake sysfs has an NVMe disk in its controller's
  directory.
- **What else `--add-device` changes in an image.** The partition joins
  `host_fs_types` as crypto_LUKS. With `hostonly_cmdline=yes`, 90crypt then
  writes its `rd.luks.uuid=` to `etc/cmdline.d/90crypt.conf`, as it did in
  the source's image. A dracut that takes 90crypt only with a crypto_LUKS
  host device (059, or `hostonly_mode=strict`) takes it again.
- **`--include` can't do it:** dracut's `inst` leaves a file that is
  already in the image, and 90crypt has written the root's line by then.

**Whose restored image changes:** dracut systems whose source image had a
crypttab line for a LUKS device that neither holds /, /boot, /usr or the ESP
nor has `force` or `x-initrd.attach`. In practice that is a LUKS swap of its
own. The systems are those of the generic step, Gentoo with GRUB and with
systemd-boot's `bls` layout, and PCLinuxOS when its owner switched from
mkinitrd to dracut.

| system | what changes |
|---|---|
| no crypttab (every non-LUKS system) | nothing: the same command, the plan too |
| LUKS on / alone, LVM in LUKS (Rocky, AlmaLinux) | nothing in the image: the first run stands. The plan's text has the longer script |
| an image with no crypttab, or not host-only | nothing in the image |
| a LUKS swap of its own (CentOS's `autopart --type=plain --encrypted`) | the swap's line, and `90crypt.conf` where dracut writes a host-only command line |

**Not covered:**

- KaOS, EndeavourOS with GRUB and Garuda. Their images come from a hook or
  dracut-rebuild that takes no arguments. Nothing is said about a lost line
  there.
- Squashed images (dracut's `squash`, `squash-squashfs` and `squash-erofs`
  modules). `lsinitrd -f etc/crypttab` doesn't look inside the squashfs or
  erofs root (107 reads that one as `squashfs-root/etc/crypttab`), so no
  crypttab is found in the restored image, and dracut runs once, as
  before the fix, with no warning. Which supported systems make such images
  hasn't been checked; CentOS's boot image isn't one (lsinitrd read it).
- Kernel names in crypttab's device field (`/dev/sda3`, `/dev/dm-1`): the
  warning alone.

Any of these leaves the first run's image, and the restore goes on:
lsinitrd missing or failing, an image without crypttab, a dracut that
refuses `--add-device`, a device that isn't there, a line no longer in
`/etc/crypttab`. The warning names the line in the third and fourth case.

**Checked on the real dracut** (2026-12-14, copland): an overlay of the
`centos` guest's disk, mounted with vm-mount, the step run in vm-chroot with
the guest's swap off, as in a restore.

| | `etc/crypttab` in the image | paths in the image |
|---|---|---|
| the source's own | root, swap | 2862 |
| the step before the fix | root | 2908 |
| the step with the fix | root, swap: the source's, byte for byte | 2908, the same as before the fix |

`etc/cmdline.d` is empty in all three and the dracut modules are the same.
The 46 more paths are the host machine's drivers and firmware, with or
without the fix. (That was c9623b4a's step. The same day's review fixes, the
block-device check, the warning and `/dev/VG/LV`, have run in the unit tests
only. For a `UUID=` line the dracut commands are still that step's, but for
an NVMe controller's number that no longer goes to `--add-device`.) With
the key field set as bs1-adopt sets it, the step
before the fix lost the swap's line and the fix kept it, key and
`keyfile-timeout=30s` included. Such an image has booted since, in the QEMU
cycle and on g3 (both 2026-12-14).

## HoltTest guest

**The exception.** As for AlmaLinux (alma.md "HoltTest guest"), the guest
is a `centos` guest for HoltTest1:
- built on ONE farm host only and kept there;
- never put in the vm-store;
- Anaconda's system as `centos-bootstrap.sh` leaves it, booted once.

The user's OS-branch prompt asked for this guest. Building it still needs
the user's say-so.

**How it is built.** `GUEST_OUT=DIR centos-bootstrap-qemu.sh TEST_IMG ISO
WORK_DIR [PORT]`, with DIR `~/backotter-work/vms/centos` on that host. It
is the rehearsal's install: the same `centos-bootstrap.sh` and kickstart,
the same serial checks (`BKOCENTEST`, a wrong serial and the drive's own
refused, the dry run). These things differ:

- **The disk is virtio-blk** (`TARGET_BUS=virtio`, `/dev/vda`,
  partitions vda1 to vda5). The serial is given to the device. It is still
  80 GiB, so autopart makes /home. EL's dracut is host-only, and ht1.sh
  boots every guest on virtio.
- **The firmware is vm-run's `--uefi --no-secure-boot`:** `OVMF_CODE_4M.fd`
  on a plain q35, with `OVMF_VARS_4M.fd`'s store. Anaconda's efibootmgr
  makes "CentOS Stream" in the store that HoltTest boots from.
- **The NIC is vm-run's `-nic`** (`user,ipv6=off,model=virtio-net-pci`)
  in every boot, the installer's included, instead of the rehearsal's
  `NIC_SLOT`. Why it matters:
  - Anaconda binds its one connection to the installer's name for the
    NIC.
  - Server with GUI's `no-auto-default=*` brings up nothing else (see
    "First rehearsal").
  - So the installed system must see the NIC where ht1.sh's vm-run puts
    it. QEMU's board places a `-nic` itself, behind the VGA, whatever
    `-device` follows.

  The guest's boot checks that the default route's device is the one
  Anaconda's connection names.
- **The boots:**
  - rescue and the installer as in the rehearsal (8 GiB, so the swap is
    as the Thinkpad's);
  - then `centos` without the drive and with the guest's 4 GiB
    (`--memory 4096`), the passphrase typed. It runs boot 2's checks
    except the drive's: no `install-*/RESULT`, which the `%post`'s
    `--erroronfail` guards anyway, no RPM signature check (it needs the
    ISO on the drive; rehearsals 4 and 5 checked this ISO), and no
    bs1-adopt, because HoltTest restores the installer's system.
  - There are no centos-drive or centos-nodrive boots.

When every check passes and systemd powered the guest off by itself, the
script reads the store back with virt-fw-vars: "CentOS Stream" for
`\EFI\centos\shimx64.efi` on a partition, which is ht1.sh's `GV_ENTRY`. It
then makes DIR as `DIR.part` and renames it. It refuses a DIR or
`DIR.part` that exists, before it makes anything.

| file | what |
|---|---|
| `centos.qcow2` | the installed disk after the clean power-off |
| `uefi-vars.fd` | the store, with "CentOS Stream" (shim's fallback `EFI/BOOT/BOOTX64.EFI` is on the ESP too) |
| `vm-run-options` | `--uefi --no-secure-boot --memory 4096` |
| `id_ed25519`, `.pub` | root's login key |
| `luks-passphrase` | the three volumes' one passphrase, as typed (no final newline) |

ht1.sh types `luks-passphrase` on the keyboard until SSH answers. It gives
the passphrase to `vm-mount --key` and to load's `--key-file`. The key file
serves every crypttab name and the dm names not in crypttab, so gpt-auto's
`home` is covered.

**Where.** The ISO and the rehearsals' rescue test image are on copland:
`/bkoscratch/rebuild-inputs/centos10/` and
`/bkoscratch/rebuild-inputs/centos10-rescue/rescue-test.img`. The
rehearsals ran there, so the guest was built there. It moved to cinqcent on
2026-12-14.

The estimate for the HoltTest run is D 9 M 5:
- about 4.5 to 5 GiB in / after the install;
- a ~2 GiB repository;
- a ~5 GiB restored disk (LUKS data doesn't compress);
- AlmaLinux's alma2 peaked at 7.0 GiB.

On a 10 GiB RAM disk (copland's) that is the whole ceiling, so the run goes
to a big host ("The evidence for the restore output"). ram-sizes.tsv gets no row here:
it is a plumbing digest input, and a row there makes the four canaries due.
The first passes' peaks can give it one, when the user agrees.

From Bigfoot, in this worktree (`/home/m/git/backotter-os-centos`):

```
H=$(testvm/pick-host --reserve 9 12 --needs rescuer-uefi --needs debs --hosts copland) &&
  rsync -a --delete --exclude .git --exclude target ./ "$H":backotter-work/centos-wt/ &&
  ssh "$H" 'test ! -e ~/backotter-work/vms/centos && mkdir -p /mnt/bko-ram/centos-guest /bkoscratch/centos-wt/guest &&
    cd ~/backotter-work && WEAR_TAG=centos:guest setsid -f ./cmp-run.sh --reserve 6 12 \
      env TMPDIR=/mnt/bko-ram/centos-guest GUEST_OUT=/home/m/backotter-work/vms/centos DISK_DIR=/bkoscratch/centos-wt/guest \
      /home/m/backotter-work/centos-wt/testvm/realworld/centos-bootstrap-qemu.sh \
      /bkoscratch/rebuild-inputs/centos10-rescue/rescue-test.img \
      /bkoscratch/rebuild-inputs/centos10/CentOS-Stream-10-20261207.0-x86_64-dvd1.iso \
      /mnt/bko-ram/centos-guest/w >/bkoscratch/centos-wt/guest-build.log 2>&1 </dev/null'
```

- `--reserve 6 12` is the rehearsal's: QEMU's 8 GiB in memory, while the
  80 GiB disk and the fake mybig512 (~11 GiB written) are on /bkoscratch.
- The work dir (keys, consoles, logs) is small and goes in /mnt/bko-ram.
- `TMPDIR` and the script's variables go through `env`, inside the
  reservation. cmp-run.sh runs from `~/backotter-work`, so every path is
  absolute.
- The run ends with `PASS` (the folder made) or `FAILED:`. Read
  `tail -n 40 /bkoscratch/centos-wt/guest-build.log`.
  - On a PASS, remove `/mnt/bko-ram/centos-guest` and
    `/bkoscratch/centos-wt/guest`.
  - On a failure, move them to `/bkoscratch/centos-wt/fail-guest-N`.
- PORT is the rehearsal's 2994, so one build or rehearsal per host at a
  time.

**bko-holt.** The promoted holt-bin has no centos row until this branch is
merged and promoted, so the run takes this branch's own build:

```
ssh "$H" 'mkdir -p /mnt/bko-ram/centos-holt && cd ~/backotter-work &&
  WEAR_TAG=ht1:centos1:build-linux ./cmp-run.sh --reserve 3 4 env TMPDIR=/mnt/bko-ram/centos-holt \
    HOLT_SRC=/home/m/backotter-work/centos-wt/holt HOLT_OUT=/bkoscratch/centos-wt/holt-bin \
    HOLT_LOGS=/bkoscratch/centos-wt/holt-logs /home/m/backotter-work/centos-wt/testvm/holttest1d/build-holt.sh linux;
  rm -rf /mnt/bko-ram/centos-holt'
```

**The run** is under "The evidence for the restore output", next. The
records go to `/bkoscratch/holttest1d/centos1/centos/`: `report.txt` (its
last line is `RESULT:`), `logs/fsjudge.txt` and `logs/judge.txt`. Like any
by-hand ht1.sh run, it writes a HoltTest1 row to that host's Test2 ledger.
No Test2 cell plans it, because the guest isn't in classes.json.

**What judge and fsmeta should show** (as AlmaLinux's alma3; nothing is
excused for centos):

- **fsmeta:** 0 differences. About 15 come from the boot stage and are
  excused there: the rebuilt initramfs, `/boot/grub2/grub.cfg`,
  bko-holt's load log, `/tmp` and `/var/tmp`, and the running session's
  sockets.
- **judge:** 0 differences, with these fields ignored:
  - usage counters and XFS's allocated-inode count;
  - the rebuilt initrd's size;
  - the dumps' times.

  The fields that must match:
  - the GPT, every type and PARTUUID included;
  - all three LUKS2 headers: UUID, cipher, sector size, the argon2id
    keyslot, `config_flags` `allow-discards` and `sequence_id`;
  - the xfs and swap UUIDs;
  - crypttab;
  - the boot entry for `\EFI\centos\shimx64.efi`.

  judge.py's BOOT_STAGE already covers what the EL path writes: dracut's
  images, `/boot/grub2`, the BLS options, the ESP, and setfiles' labels.
  rocky10 and alma pass under it.

**What to watch:**

- **The /home race** (see "Rehearsal 2"). The source's boot and the
  restored boot may differ in which unit won /home's partition
  (gpt-auto's unit won in rehearsals 2 and 3, crypttab's in 4 and 5).
  - When the winners differ, ht1.sh's boot-state comparison sees a
    failed `systemd-cryptsetup@…` that the other boot didn't have.
  - Its health check (`cryptsetup status` for each crypttab name) then
    reports `LUKS luks-<home's UUID> not open` on the boot where gpt-auto
    won.
  - Neither is a restore fault: rerun the run, and read the
    `bootstate-raw.txt` logs of both boots.
  - The cure is a centos case in ht1.sh: FLAKY_UNITS for the two units,
    and the health check taking gpt-auto's name for the same volume. Any
    ht1.sh change outside a t2-only block re-keys every holt cell, so it
    is the user's call and is not made here.
- **mcelog:** on an AMD host it fails on the source's boot and on the
  restored boot alike (see "Rehearsal 2"), so the two boot states match.
- **The NIC name:** the guest's build checks it under its own `-nic`,
  which is vm-run's. A run whose boots don't answer on SSH, while the
  console shows GDM, points here.
- **The swap's crypttab line** in the remade initramfs (above): fsmeta and
  judge don't see it. `initramfs-compare.sh` does (next section).
- **SELinux:** ht1.sh's SELinux check, which FAILs `rocky*`, `fedora*` and
  others, doesn't name `centos*`, so `centos` gets none. The build
  checks enforcing and no AVC on the source.
- **kdump's image** (`initramfs-…kdump.img`) is rebuilt by kdumpctl at the
  restored boot, after fsmeta.

## The evidence for the restore output

**The results (2026-12-14, cinqcent).** The user approved the restore output
that day, knowing the first one.

- **HoltTest1 `centos1`: verify FAILS (2)**, on both tries. The differences
  come only from the order the LUKS volumes open in (dm-N) and from /home's
  mapping name: the race under "What to watch" above. With those undone, 0
  and 2 differences are left, and the 2 are the same dm-N swap. fsmeta: 0.
  Evidence: `/bkoscratch/centos-wt/race-judge`.
- **The BackShot1 cycle in QEMU: PASS**, `/bkoscratch/centos-wt/bs1-centos.log`.

How they were run: three runs, all on one host, in this order. Each needed
the user's go.

**The host: cinqcent.** The first try (2026-12-13) asked copland for
`--reserve 9 5` and waited 22 hours. copland, cage, czerny and clementi have
a 10 GiB RAM disk, whose ceiling (`cmp-run.sh --ceiling`) is 9.0 GiB: a D of
9 there needs the whole disk free. chopin and cinqcent have 30 GiB, ceiling
29.0. The cycle's D of 12 (below) fits on those two only, and the guest must
stay on one host. `pick-host` offers cinqcent before chopin, and the `alma`
guest is there already.

- HoltTest1: `--reserve 9 5`. The estimate above; AlmaLinux's alma2 peaked
  at 7.0 GiB.
- The cycle: `--reserve 12 6`. An estimate: ~5 GiB restored disk, ~1 GiB the
  source's writes, ~3 GiB the drive, 1.3 GiB the stick. M is the README's.

**0. Build.** From Bigfoot, in this worktree. The guest is on cinqcent
already (`~/backotter-work/vms/centos`, moved from copland on 2026-12-14,
its checksums matched):

```
testvm/pick-host --reserve 12 6 --needs rescuer-uefi --needs debs --hosts cinqcent
H=m@cinqcent.local
rsync -a --delete --exclude .git --exclude target ./ "$H":backotter-work/centos-wt/
ssh "$H" 'mkdir -p /bkoscratch/centos-wt /mnt/bko-ram/centos-holt && cd ~/backotter-work &&
  WEAR_TAG=ht1:centos1:build-linux ./cmp-run.sh --reserve 3 4 env TMPDIR=/mnt/bko-ram/centos-holt \
    HOLT_SRC=/home/m/backotter-work/centos-wt/holt HOLT_OUT=/bkoscratch/centos-wt/holt-bin \
    HOLT_LOGS=/bkoscratch/centos-wt/holt-logs /home/m/backotter-work/centos-wt/testvm/holttest1d/build-holt.sh linux;
  rm -rf /mnt/bko-ram/centos-holt; ls -l /bkoscratch/centos-wt/holt-bin/bko-holt'
```

**1. HoltTest1 `centos1`**, in two steps: a pass that ran verify deletes
the disks, and the comparison needs them. Without verify the run keeps
everything (its `kept.txt` says `fail: everything kept (exit 0, no verify)`),
and verify then goes on from that state:

```
ssh "$H" 'cd ~/backotter-work && WEAR_TAG=ht1:centos1:centos HT_PORT=2696 HT_HOLT=/bkoscratch/centos-wt/holt-bin/bko-holt \
    setsid -f ./cmp-run.sh --reserve 9 5 sudo -E /home/m/backotter-work/centos-wt/testvm/holttest1d/ht1.sh centos centos1 \
    source backup rebuild >/bkoscratch/centos-wt/ht1-centos1.log 2>&1 </dev/null'
# report.txt ends in RESULT: PASS: the comparison (2), then
ssh "$H" 'cd ~/backotter-work && WEAR_TAG=ht1:centos1:centos HT_PORT=2696 HT_HOLT=/bkoscratch/centos-wt/holt-bin/bko-holt \
    setsid -f ./cmp-run.sh --reserve 9 5 sudo -E /home/m/backotter-work/centos-wt/testvm/holttest1d/ht1.sh centos centos1 \
    verify >/bkoscratch/centos-wt/ht1-centos1-verify.log 2>&1 </dev/null'
```

After verify the first step's state is `centos1/centos.1` (about 12 GiB):
delete it once the comparison is read.

**2. The initramfs comparison.**
`testvm/realworld/initramfs-compare.sh` mounts each disk read-only, one
after the other, copies its `/boot/initramfs-*.img` out (not kdump's) and
compares `etc/crypttab`, `etc/cmdline.d`, dracut's modules and the list of
paths. It exits 0 when the crypttab and cmdline.d are the same and, with
`--want-crypttab 2`, the crypttab has two lines in every image but
`0-rescue`'s: two images that both lost it would be "the same". It is a
script of its own because an edit to ht1.sh or judge.py re-keys every holt
cell.

```
ssh "$H" 'cd ~/backotter-work && K=/bkoscratch/holttest1d/centos1/centos && WEAR_TAG=ht1:centos1:initramfs ./cmp-run.sh --reserve 2 1 \
    sudo /home/m/backotter-work/centos-wt/testvm/realworld/initramfs-compare.sh --key /home/m/backotter-work/vms/centos/luks-passphrase --want-crypttab 2 \
    $K/src-0.qcow2 $K/dst-0.qcow2 /mnt/bko-ram/centos-initramfs; sudo mv /mnt/bko-ram/centos-initramfs /bkoscratch/centos-wt/'
```

- Wanted: `crypttab the same (2 lines)` and `cmdline the same (0 lines)` for
  the kernel's image; the `0-rescue` image the same in everything. A
  `files differs` note names the rescue machine's drivers and firmware.
- If it says it couldn't undo vm-mount, a disk may still be mounted: run the
  vm-umount command it prints before anything else.
- Tried on copland (2026-12-14, before `--want-crypttab`) with the guest's disk as the source: exit 0
  for a disk remade by the fixed step, exit 1 with the swap's line shown for
  one remade by the step before it.

**3. The whole BackShot1 cycle on the adopted system**, in QEMU. This is the
case the fix is for, and it must pass before the real run. The rehearsal
above stops after the unlock boots. `bs1-qemu.py` runs the rest on the
HoltTest guest, as in alma.md's step 4: it adopts, boots with the drive and
without it, backs up, restores from the rescue stick onto the same disk,
boots the restored system with the drive and nothing typed, runs bs1-verify,
then boots it once without the drive.

```
ssh "$H" 'mkdir -p /mnt/bko-ram/centos-bs1/tools && cd /mnt/bko-ram/centos-bs1 &&
  cp /bkoscratch/centos-wt/holt-bin/bko-holt ~/backotter-work/bko-bin/linux/rustic-bko tools/ &&
  cd ~/backotter-work && WEAR_TAG=bs1:centos setsid -f ./cmp-run.sh --reserve 12 6 \
    env TMPDIR=/mnt/bko-ram/centos-bs1 python3 /home/m/backotter-work/centos-wt/testvm/realworld/backshot1/bs1-qemu.py \
    /home/m/backotter-work/images/linux/test/backotter-live-linux-dev.20261212.cf9c247-amd64.img \
    /home/m/backotter-work/vms/centos /mnt/bko-ram/centos-bs1/tools /mnt/bko-ram/centos-bs1/w --port 2978 \
    --virtio --nic-slot2 --luks-typed --luks-monitor >/bkoscratch/centos-wt/bs1-centos.log 2>&1 </dev/null'
```

- `--virtio`: the guest was installed on virtio-blk, and EL's initramfs is
  host-only. `--nic-slot2`: Anaconda's connection is bound to `enp0s2`,
  vm-run's slot, and nothing else comes up (see "First rehearsal").
- No `--discard-on-pass`: the restored disk stays in `w/internal.qcow2`.
- The log must say `(LUKS: S)`, then, for the restored system, `UNLOCK=drive`
  with every volume `drive`, the swap's `luks-…` included, and end in
  `PASS`. Without the fix the restored boot would wait for the swap's
  passphrase and never answer on SSH.
- The restored image's crypttab, for the record. It must have the drive's
  key on both lines, so this comparison with the unadopted guest exits 1,
  with `crypttab differs` and no `has … lines, not 2`:

```
ssh "$H" 'cd ~/backotter-work && WEAR_TAG=bs1:centos:initramfs ./cmp-run.sh --reserve 2 1 \
    sudo /home/m/backotter-work/centos-wt/testvm/realworld/initramfs-compare.sh --key /home/m/backotter-work/vms/centos/luks-passphrase --want-crypttab 2 \
    /home/m/backotter-work/vms/centos/centos.qcow2 /mnt/bko-ram/centos-bs1/w/internal.qcow2 /mnt/bko-ram/centos-bs1/initramfs'
```

On a pass, keep the logs and remove `/mnt/bko-ram/centos-bs1`; on a failure,
move it to `/bkoscratch/centos-wt/fail-bs1-N`. bs1-verify's list of files an
EL10 boot changes is AlmaLinux Workstation's; it was enough for Server with
GUI too, here and on g3.

## Real run (g3)

**PASS, 2026-12-14**: "The run on g3" below has the results. The testbed is
`g3`, not the A100 (user, 2026-12-14). The steps were worked out before the
run, from the code and from the records of the runs before it on g3 (TUXEDO,
ZimaOS, Nobara's install).
`testvm/realworld/backshot1/README.md` ("g3's switch", "Putting a bootstrap
on the drive") and docs/design/tuxedo.md's "Real run" are the models.

| | |
|---|---|
| Machine | GMKtec NucBox G3 Pro, i3-10110U, 16 GB, UEFI, Secure Boot off |
| Erased, twice (install, restore) | SATA `sda`, serial `TTSMA259LX00914`, 477 GB; before the run it held a released Nobara install: LVM on LUKS, nothing to keep |
| The drive | the rescue stick's own partition 4, `sdb4`, **ext4**, `LABEL=bs1-g3`; the stick's serial is `FC012A3B5455B`, and it reads as ISO 9660 as a whole |
| The backup | Bigfoot's REST server (`g3.conf`'s `BACKUP_REPO`) |

### The run on g3 (2026-12-14): PASS

Local times; the logs' own are an hour earlier (UTC). Logs on Bigfoot:
`~/backotter-work/centos-g3`, and the run's record in
`~/backotter-work/backshot1-runs/TTSMA259LX00914/centos-10-20261214-103720`.
bko-holt was built from de1cbd6f (sha256 `8c7becf189f5…`), rustic-bko is
`7098bc27ea65…`.

- **The first install was cut off.** Started 09:41 without
  `--keep-screen-on`, it ended about 09:47, during the packages' last
  scripts: no `RESULT`, no `%onerror` log, no network settings. The cause is
  not established; an abrupt restart is likely.
- **The second install: `BKO-CENTOS-INSTALL-OK`.** Kexec at 11:20:35, off the
  network at 11:29. The passphrase was typed once, at the first boot.
  Anaconda's entry was first in `BootOrder`, and the firmware followed it.
  mcelog starts cleanly on the Intel CPU. The only failed unit before adopt
  was `systemd-cryptsetup@home`, the known race.
- **The screen.** Both connectors were given, `HDMI-A-1,HDMI-A-2`, and the
  script warned of it. On the installed and on the restored system both stay
  `enabled` with dpms `On`; the EDID is empty. Whether the monitor shows a
  picture, the user hasn't confirmed yet.
- **Adopt, twice:** family S, three volumes; the second left the initramfs
  alone. g3 was back 45 s after the restart, `UNLOCK=drive`, no failed unit.
- **The backup.** Phase 1's first try stopped at once ("Read-only file
  system"): `backshot1` had taken systemd's leftover key mount for the
  drive's. Fixed since (docs/design/bs1-luks-unattended.md, "A key mount left
  after the boot"); on the day the mount was unmounted by hand. The second
  try stored 115,264 files, 4.3 GiB, in Bigfoot's REST server, and read all
  of it back without error.
- **The restore**, 11:43:36 to 11:47:00: `RESULT: PASS`. The plan wrote to
  sda alone, and no crypttab line was reported lost.
- **bs1-verify: `RESULT: PASS`.** 125,313 files compared: 48 missing, 58
  added, 23 changed, 1 with other xattrs, none unexpected. The drive's key
  opened all three volumes, the firmware booted the restored entry, and the
  package list is unchanged. The restored image's crypttab equals the adopted
  one's, the swap's line included.

### What the code says

**`centos-bootstrap.sh` needs one addition for g3: `--keep-screen-on`**
("The screen" below). Without the option its kickstart and command line are,
byte for byte, those rehearsals 4 and 5 passed. With it there are new lines,
in the kickstart and in `%post`; their own rehearsal passed on 2026-12-14
("The rehearsal with `--keep-screen-on`"). Read for g3, before the run:

- **The refusals.** ISO, KEYS_DIR and `/cdrom` must not be on the disk to
  erase: they are on sdb, it is sda. That the drive is the stick the rescue
  system was started from is refused nowhere, and the fake mybig512 in the
  rehearsals was booted the same way.
- **ext4.** The script takes it. The pinned ISO's `initrd.img` has `ext4`,
  `jbd2` and `mbcache` beside `xfs` (listed 2026-12-14), and its
  `anaconda-diskroot` mounts the device by `mount -o ro DEVICE`, no type
  named. The rehearsals' partition 4 was XFS, so ext4 there is new.
- **The read-only remount** is of partition 4 alone; the live system runs
  from partition 1 and RAM. If a file on partition 4 is open for writing, the
  script says the drive "stays read-write" and goes on; the installer's mount
  then replays ext4's journal. So write no log there.
- **The udev rule** names the stick by `ID_SERIAL_SHORT`, which the script
  reads on g3 and prints. If the installer's udev gave another one, dracut
  would find no installer: it stops in the initramfs, nothing erased.
- **`%pre`** finds sda by its serial again, and checks that it is not USB,
  not the drive's disk, not mounted, and has the size seen before.
- **The CPU.** Comet Lake has all nine flags; only `avx2` was read on g3. The
  dry run checks the rest.

**The stick's switch goes to "internal" before the kexec.** Anaconda restarts
g3 by itself, so `backshot1 reboot` has no chance to set it, and at "stick"
g3 would end in its rescue system. The kexec doesn't pass through the
firmware or the stick's GRUB, so the switch doesn't disturb it; it counts at
the installer's restart. In the run below `bs1-stick-switch internal` was run
by hand; since then `backshot1 bootstrap --kexec` sets it, deletes a BootNext
still pending, and follows the hand-over, and `backshot1 wait-install` waits
for the installed system and reads `RESULT`. BackShot1All's row `bs-centos`
runs these two (docs/design/bs1-all.md); they haven't run on a machine yet. A
forgotten switch costs nothing but time: g3 comes up in the rescue system, and
`backshot1 --on g3 reboot` sets it and starts CentOS.

**No `bs1-efi oneshot` is needed**, unlike for Nobara. Once the stick has
left, g3's firmware follows BootNext, else `BootOrder`.

- Nobara's installer made no entry, and pointed BootNext at the first of
  `BootOrder`, which was the erased ZimaOS's.
- Anaconda (rhel-10's `bootloader/efi.py`) deletes the entries named
  "CentOS Stream", then runs `efibootmgr -c -w -L "CentOS Stream" … -l
  \EFI\centos\shimx64.efi`, which puts the new one first in `BootOrder`. It
  doesn't touch BootNext. When efibootmgr fails, so does the install
  (RESULT `FAILED`), so this can't go unseen.
- Old entries (ZimaOS, Fedora, debian) stay behind it and do no harm. An old
  **BootNext** would go first. `bs1-stick-switch internal` deletes it only
  when it names "BKO rescue", so step 4 looks, and deletes another.
- BackShot1's restore sets BootNext to the restored system's entry itself.

**The initramfs after adopt has what the stick needs.** bs1-luks writes
`add_drivers+=` with `usb_storage uas sd_mod xhci_pci ext4` (those the kernel
has as modules or built in) and `filesystems+=" ext4 "` into
`/etc/dracut.conf.d/90-backshot1.conf`, whatever / is on. The restore brings
that file back, and its dracut also adds every module the restored image had.

- **Seen in QEMU:** `bs1-qemu.py`'s drive is **ext4** too (`BKOBACKUPA`, a
  USB disk of its own). In its cycle of 2026-12-14 on cinqcent (bko-holt from
  f20e0a2e, log `/bkoscratch/centos-wt/bs1-centos.log`: `PASS`) the restored
  image has `ext4`, `jbd2`, `usb-storage`, `uas` and `backshot1-keydev.conf`,
  and both crypttab lines with the drive's key; the restored system opened
  all three volumes from the drive.
- The bootstrap rehearsals' drive was XFS, on a hybrid-ISO disk like g3's
  stick. So CentOS had shown both halves, each in its own run, and g3 was its
  first with ext4 on a hybrid-ISO stick. TUXEDO unlocked from this very
  partition (2026-12-13), by initramfs-tools, not dracut.

### The screen

g3 loses its picture when the monitor goes to sleep, until a restart: i915
then finds both connectors "disconnected", without EDID, and drives nothing.
The user asked for no display power saving on g3 (2026-12-14).
`--keep-screen-on HDMI-A-1` does this:

- **The installer** gets `video=HDMI-A-1:1920x1080@60e consoleblank=0`. `e`
  takes the connector as connected whatever the detection says. `D` is the
  same on HDMI-A: it differs only on DVI-I and HDMI-B (read in the code of
  the ISO's own kernel, 6.12.0-292.el10). The mode is named because without
  EDID there is no other at that size.
- **The new system** gets the same by `bootloader --append=`. The ISO's
  Anaconda does list `video` in `preserved_arguments`, but carries only the
  last `video=` over, and no `consoleblank=`. An argument it gets both ways
  it writes once. `%post` fails the install if the new kernel's boot entry
  lacks one. dracut puts the present GPU's driver in the initramfs (45drm),
  so this should hold for the passphrase prompt too.
- **GDM and GNOME** never blank or suspend when idle: `idle-delay` 0 and
  `sleep-inactive-ac-type` 'nothing', in the dconf databases `gdm` and
  `local`. Locking the screen by hand may still blank it.

**Name only the connector the monitor is on.** A forced one counts as a
monitor: with both, GNOME spreads over two screens, perhaps with the login on
the one nobody sees. The connector is read on g3 while there is a picture
(step 3). The run gave both all the same.

**Not shown:** that g3 then sends a picture a sleeping monitor wakes up to.
The option makes i915 drive the output without a detected monitor; whether
g3's HDMI port passes the signal on then is up to its hardware. QEMU has no
i915 and can't show it, and the run only showed both outputs driven ("The run
on g3"). Until a picture is seen on g3, keep the monitor awake, with
its own power saving off, from before the kexec to the passphrase.

### The passphrase

The user set one fixed password for BackShot tests (2026-12-14), and does not
mind it being logged. Its value is in the controller's memory note
`backshot-test-password.md`, and stays out of this repo.

- A file of its own on the controller, `~/.ssh/backshot1/g3-centos-disk-passphrase`.
  `~/.ssh/backshot1/g3-disk-passphrase` is left as it is: g3's older backups
  need it.
- On the drive it replaces `keys/disk-passphrase`, the one name every script
  reads. **Before an older backup is restored on g3, put
  `g3-disk-passphrase` back there.**
- `tester` gets the same password over SSH after the first boot. Not in the
  kickstart: `%post` fails the install when the passphrase is in a file of
  the new system, and `/root/tester-password` would be one.

### Step 0. On Bigfoot: the files and the tools

g3 isn't touched. CentOS support is on this branch only, in bko-holt and in
`bs1-luks`: the driver and the scripts must be this worktree's, and bko-holt
must be built from this branch. Build from its head. The run's `holt/src` was
97db39fd's. origin/main, merged in after the run, changes one command for
g3's layout: the restore's, which leaves out all of `/.bko-holt`
(`!/.bko-holt/**` too), not only the files there it names.
The binary of the QEMU runs (from f20e0a2e, sha256 `94a3c42a0f36…`) is the
same for CentOS but for the warnings about lost crypttab lines, whose shell
first met a real dracut on g3, and had nothing to report.

```
W=~/backotter-work/centos-g3; mkdir -p $W/state $W/tools
cat >$W/env.sh <<'ENV'
set -o pipefail
W=~/backotter-work/centos-g3; R=~/git/backotter-os-centos; D=$R/testvm/realworld/backshot1
K=~/.ssh/backshot1; P=$K/g3-centos-disk-passphrase; SER=TTSMA259LX00914
B=/mnt/bs1-backup/backshot1; ISO_NAME=CentOS-Stream-10-20261207.0-x86_64-dvd1.iso; ISO=$B/centos/$ISO_NAME
export BS1_HOST=g3.local BS1_STATE=$W/state
[ -s $W/state/net ] || echo 192.168.68.185/24 >$W/state/net
OPTS=(-o BatchMode=yes -o ConnectTimeout=10 -o ServerAliveInterval=30 -i $K/id_ed25519 -o IdentitiesOnly=yes
      -o HostKeyAlias=bs1-thinkpad -o UserKnownHostsFile=$K/known_hosts -o StrictHostKeyChecking=yes)
rescue() { ssh "${OPTS[@]}" "backotter@$(cat $W/state/rescue-ip)" "$@"; }
put() { rescue "sudo -n sh -c 'umask 077; cat >$B/$2'" <"$1"; }
G() { ssh "${OPTS[@]}" "root@$BS1_HOST" "$@"; }
bs() { "$D/backshot1" --on g3 "$@"; }
ENV
. $W/env.sh

# The passphrase, from the memory note, never typed or shown.
N=~/.claude/projects/-home-m-git-backotter/memory/backshot-test-password.md
[ -e $P ] || (umask 077; sed -n 's/^User, .* BackShot tests is `\([^`]*\)`.*/\1/p' $N | tr -d '\n' >$P)
wc -c <$P        # 8 or more

# bko-holt for x86-64, on a farm host (not cinqcent's centos-wt: the evidence's).
git -C $R status --short; git -C $R rev-parse HEAD | tee $W/tools.commit       # clean
H=m@copland.local
rsync -a --delete --exclude .git --exclude target $R/ $H:backotter-work/centos-g3-wt/
ssh $H 'T=/mnt/bko-ram/centos-g3-build; mkdir -p $T /bkoscratch/centos-g3 && cd ~/backotter-work &&
  WEAR_TAG=bs1:centos-g3:build ./cmp-run.sh --reserve 3 4 env TMPDIR=$T HOLT_SRC=/home/m/backotter-work/centos-g3-wt/holt \
    HOLT_OUT=/bkoscratch/centos-g3/holt-bin HOLT_LOGS=/bkoscratch/centos-g3/holt-logs \
    /home/m/backotter-work/centos-g3-wt/testvm/holttest1d/build-holt.sh linux; rc=$?; rm -rf $T; exit $rc'
scp $H:/bkoscratch/centos-g3/holt-bin/bko-holt $W/tools/

# rustic-bko 0.12.0+backotter.8 for x86-64: TUXEDO's and ZimaOS's on g3.
cp ~/backotter-work/tuxedo-g3/tools/rustic-bko $W/tools/
sha256sum $W/tools/* | tee $W/tools.sha256     # rustic-bko: 7098bc27ea65...
file $W/tools/*                                 # both x86-64, static
```

### Step 1. Look at g3

It must be up from its stick, and hold nothing anybody wants. Nothing is
changed. No other driver may use g3 meanwhile (BackShot1All's g3 lane, say):
the driver's lock doesn't cover the install, which is no step of the driver's.

```
. ~/backotter-work/centos-g3/env.sh
bs find-rescue                                  # RESCUE=192.168.68.185
rescue 'hostname; lsblk -o NAME,SIZE,TYPE,TRAN,SERIAL,FSTYPE,LABEL,MOUNTPOINTS; cat /sys/kernel/security/lockdown;
  ls -d /sys/firmware/efi/runtime-map/0; sudo -n efibootmgr; findmnt -S LABEL=bs1-g3' </dev/null
```

- `backotter`; sda is `TTSMA259LX00914`, with no mount point; one stick;
  `[none]`.
- `runtime-map/0` must be there: from it the kexec'd kernel gets its EFI
  runtime services, and without them Anaconda would install as for a BIOS
  machine.

### Step 2. The files on the stick's partition 4

```
rescue "sudo -n sh -c 'mkdir -p /mnt/bs1-backup; findmnt -S LABEL=bs1-g3 >/dev/null || mount -t ext4 LABEL=bs1-g3 /mnt/bs1-backup;
  mkdir -p $B/centos && mkdir -p -m 700 $B/keys; df -h /mnt/bs1-backup; ls -la $B $B/keys'" </dev/null       # 12 GB free, or more

# The passphrase there now: the controller must have it before it goes.
rescue "sudo -n cat $B/keys/disk-passphrase" </dev/null | cmp - $K/g3-disk-passphrase && echo SAVED-ALREADY
```

Go on only after `SAVED-ALREADY` (or when there is no such file). Otherwise
copy it to a file of its own in `~/.ssh/backshot1` first.

```
put $P keys/disk-passphrase
put $K/id_ed25519.pub keys/authorized_keys
put $K/ssh_host_ed25519_key keys/ssh_host_ed25519_key
put $K/ssh_host_ed25519_key.pub keys/ssh_host_ed25519_key.pub
put $R/testvm/realworld/centos-bootstrap.sh centos/centos-bootstrap.sh
for f in bs1-common bs1-efi bs1-stick-switch; do put $D/$f $f; done
put $D/g3.conf bs1.conf
ssh -o BatchMode=yes m@copland.local "cat /bkoscratch/rebuild-inputs/centos10/$ISO_NAME" </dev/null | rescue "sudo -n sh -c 'cat >$ISO'"
rescue "sudo -n stat -c %s $ISO" </dev/null     # 10988158976; the script checks the sha256
```

### Step 3. The dry run

Everything up to the kexec's load, then unloaded again: nothing is erased.
First the connector the monitor is on: the one that says `connected` while
there is a picture. `HDMI-A-1` below is an example.

```
rescue 'grep . /sys/class/drm/card*-*/status' </dev/null
echo SCREEN=HDMI-A-1 >>$W/env.sh; . $W/env.sh
rescue "sudo -n bash $B/centos/centos-bootstrap.sh --dry-run --keep-screen-on $SCREEN $SER $ISO $B/keys g3" </dev/null 2>&1 | tee $W/dry-run.log
```

It must say:

- `the disk: /dev/sda (TTSMA259LX00914, …`
- `the drive: /dev/sdb4 (ext4, UUID …) on /dev/sdb, a hybrid ISO as a whole (serial FC012A3B5455B)`
- no `stays read-write`
- `the screen: HDMI-A-1 kept on, …`, and no `WARNING` after it
- at the end `BKO-CENTOS-KEXEC-DRY`

### Step 4. The switch, then the install. THIS ERASES g3's INTERNAL DISK

**From here until step 6 a person is at g3, with a screen and a keyboard.**

```
rescue "sudo -n bash $B/bs1-stick-switch internal" </dev/null        # the stick's switch (...) is at "internal"
rescue 'sudo -n efibootmgr | grep ^BootNext' </dev/null && rescue 'sudo -n efibootmgr -N' </dev/null
rescue "sudo -n bash $B/centos/centos-bootstrap.sh --keep-screen-on $SCREEN $SER $ISO $B/keys g3" </dev/null 2>&1 | tee $W/bootstrap.log
```

- Run the last line only if the first said so. The `efibootmgr -N` runs only
  when a BootNext is left.
- It ends in `BKO-CENTOS-KEXEC`, and SSH drops about 3 s later. A connection
  lost before that line stops the script with nothing erased.
- The installer has no SSH. With `inst.text quiet` its screen stands still
  for minutes while packages install: **leave it alone for 25 minutes.** (On
  the A100, AlmaLinux's first install was cut short by a person who thought
  it hung.) It took 6 min in QEMU; from a USB stick it may take longer.
- It restarts by itself. The stick says "leaving the stick for the internal
  disk" and waits 5 s: **don't press Esc.** Then CentOS asks for the
  passphrase.

### Step 5. The first boot: the passphrase is typed once, at g3

US layout. One prompt: the other two volumes open with what was typed. Then,
on Bigfoot:

```
. ~/backotter-work/centos-g3/env.sh
for i in 1 2 3; do bs wait-host && break; done  # g3, CentOS Stream 10 (Coughlan)
G "mkdir -p /mnt/bs1-backup; findmnt -S LABEL=bs1-g3 >/dev/null || mount -t ext4 LABEL=bs1-g3 /mnt/bs1-backup;
  cat \$(ls -d $B/centos/install-* | tail -n 1)/RESULT; efibootmgr; lsblk -o NAME,SIZE,TYPE,TRAN,SERIAL,FSTYPE,MOUNTPOINTS;
  cat /etc/crypttab; getenforce; ip -br addr; systemctl is-system-running --wait; systemctl --failed --no-legend" </dev/null
```

Go on only if `RESULT` is `BKO-CENTOS-INSTALL-OK`. BootCurrent should be
"CentOS Stream". If g3 doesn't answer:

- **`g3.local` is the fixed address 192.168.68.185 on Bigfoot**
  (`/etc/hosts`). The router may give CentOS another: look for
  `e0:51:d8:20:b1:d5` in `ip neigh` after a ping sweep, and set `BS1_HOST`
  to that address in env.sh.
- **The rescue system came up instead:** `bs find-rescue`, read `RESULT` on
  the stick, and if it is OK, `bs reboot`.
- **The installer stopped** (an error on the screen): turn g3 off and on, and
  press Esc at "leaving the stick" for the rescue system. The logs and
  `RESULT` are in `backshot1/centos/install-<time>/` on partition 4, unless
  it stopped before it could write them.

Until adopt, every boot asks for the passphrase.

### Step 6. Stage, tester's password, adopt, one restart

Nobody needs to type from here on.

```
bs stage $W/tools
{ printf 'tester:'; cat $P; echo; } | G chpasswd && { cat $P; echo; } | G 'cat >/root/tester-password'
bs adopt 2>&1 | tee $W/adopt1.log               # family S, three volumes, "remaking the initramfs", ok
bs adopt 2>&1 | tee $W/adopt2.log               # "the initramfs isn't remade"
G 'i=/boot/initramfs-$(uname -r).img; lsinitrd $i | grep -E "/(ext4|jbd2|usb-storage|uas|sd_mod)\.ko|backshot1-keydev";
  lsinitrd -f etc/crypttab $i; cat /etc/crypttab /etc/dracut.conf.d/90-backshot1.conf' </dev/null | tee $W/initramfs-adopted.txt

b=$(G cat /proc/sys/kernel/random/boot_id </dev/null); G 'sync; systemctl reboot' </dev/null
for i in $(seq 60); do sleep 10; n=$(G cat /proc/sys/kernel/random/boot_id </dev/null 2>/dev/null) && [ "$n" != "$b" ] && break; done
bs wait-host; bs unlock                         # UNLOCK=drive
```

- The image must have `ext4`, `usb-storage`, `uas` and `backshot1-keydev`,
  and two crypttab lines (root, swap) with
  `/backshot1/keys/disk-passphrase:LABEL=bs1-g3`; `/etc/crypttab` has three.
- The restart is `systemctl reboot`, not `bs reboot`, which is for the stick.
  The switch rests at "internal".
- If g3 doesn't come back, it may be at the passphrase prompt: that is the
  fallback after 30 s without the key, and somebody must type it.

### Step 7. The backup

```
G 'systemctl stop dnf-makecache.timer fwupd-refresh.timer packagekit 2>/dev/null; systemctl --failed --no-legend' </dev/null
bs preflight                                    # UNLOCK=drive, PREFLIGHT OK
bs phase1 --detach 2>&1 | tee $W/phase1.log     # ends with RUN=centos-10-STAMP
RUN=$(sed -n 's/^RUN=//p' $W/phase1.log | tail -n 1); echo "$RUN" | tee $W/RUN
bs to-stick                                     # sets the switch to "stick", and finds the rescue system
bs plan $RUN 2>&1 | tee $W/plan.log             # writes to sda alone
```

### Step 8. The restore. THIS ERASES g3's INTERNAL DISK AGAIN

```
. ~/backotter-work/centos-g3/env.sh; RUN=$(cat $W/RUN)
rescue 'lsblk -dnro NAME,SERIAL | grep TTSMA259LX00914' </dev/null
bs phase2 $RUN 2>&1 | tee $W/phase2.log         # RESULT: PASS
rescue "sudo -n grep -rn 'warning: the remade initramfs' $B/runs/$RUN/restores" </dev/null        # nothing: no crypttab line lost
bs reboot                                       # the switch to "internal" first; BootNext is the restore's
bs wait-host && bs verify $RUN 2>&1 | tee $W/verify.log     # UNLOCK=drive, RESULT: PASS
G 'i=/boot/initramfs-$(uname -r).img; lsinitrd $i | grep -E "/(ext4|jbd2|usb-storage|uas|sd_mod)\.ko|backshot1-keydev";
  lsinitrd -f etc/crypttab $i' </dev/null | tee $W/initramfs-restored.txt
```

Nothing is typed at that boot. `verify` should start within about 10 min of
it: `dnf-makecache.timer` is back after a restart. g3 is left on the restored
CentOS, its switch at "internal". Phase 1 has copied the run's record to
`~/backotter-work/backshot1-runs/TTSMA259LX00914/` on Bigfoot.

### A person is needed at g3

1. From step 4 to step 5: watching the installer, and typing the passphrase
   once at the first boot.
2. Only if something fails: Esc at "leaving the stick" for the rescue system,
   the passphrase at a boot the drive didn't unlock, the power button.

### The risks

- **The disk is erased early in the install.** If the install then fails, g3
  has no system; the stick still starts by Esc, and the bootstrap can run
  again.
- **The kexec on real hardware is new for CentOS's kernel.** The screen may
  stay dark, though AlmaLinux's, done the same way, worked on the A100.
  `RESULT` and SSH after the first boot tell, not the screen.
- **One stick is everything:** the live system, the ISO, the keys and the
  run's records. If it drops off the bus during the install, the install
  fails.
- **The connection is bound to the installer's name for the NIC** (see "First
  rehearsal"). The same kernel names it on the installed system, so it should
  be the same. If not, g3 comes up with no network and needs a person at its
  console; root is locked and `tester`'s password is still the random one, so
  the way in is the rescue system.

## What is verified, and what is open

The first rehearsal settled these: the `.treeinfo` values,
`graphical-server-environment` in the comps, blivet with the hybrid-ISO
drive, `systemctl get-default` in the chroot `%post`, and one typed
passphrase opening all three volumes. The second settled these:

- boot 2 answers on SSH with the NIC at its fixed slot;
- crypttab's exact options, the kdump options on the root's line included;
- `rd.luks.uuid` names the swap as well as /;
- /boot is 2 GiB and the ESP 600 MiB;
- kdump with a LUKS root leaves no failed unit: kdump.service built its
  initramfs and started.

Rehearsals 4 and 5 settled the drive and no-drive boots, crypttab's
`systemd-cryptsetup@home.service` replacing gpt-auto's with no harm from
gpt-auto's leftovers, and the RPM check under SELinux.

**What g3 showed for the first time (2026-12-14):**

- The kexec into CentOS's kernel on real hardware: its EFI runtime services
  (Anaconda's efibootmgr) and g3's NIC. Not the picture ("The run on g3").
- The installer reading the ISO and the keys from ext4, and from a real USB
  stick.
- A disk that isn't blank: `clearpart --all` over Nobara's LVM on LUKS.
- The stick's switch across a restart that nobody's script asked for, and
  g3's firmware following Anaconda's entry in `BootOrder`.
- SATA: the installer, host-only dracut, and the second dracut run's
  `--add-device` on a SATA partition. QEMU's cycle was on virtio.
- The key read from ext4 on a hybrid-ISO stick, by the initramfs and by the
  booted system under SELinux (`keydev-home`), with a real stick's delay.
- A 477 GB disk: / at 70 GiB, the rest /home.
- CentOS's backup in a network repository, and its restore from there.
- That mcelog starts cleanly on a real Intel CPU. In the rehearsal's VM, on
  an AMD host, it fails ("Rehearsal 2", cause 1).

**Still not shown:**

- **NVMe.** g3's disk is SATA, so `--add-device` on an NVMe partition (whose
  `..` in sysfs is the controller) stays with the unit tests.
- Secure Boot, which is off on g3 and refused by the bootstrap.
- The dracut step's Gentoo and PCLinuxOS variants on a real restore.
- The A100 itself. g3 counts as the gate's A100 run (user,
  2026-12-14).
- A picture on g3's monitor with `--keep-screen-on`.
- A firmware that follows BootNext with the stick in: g3's doesn't.

Also open:

- Keys the typer sends after the volumes opened land at GDM's prompt (the
  first rehearsal's secure log shows them as failed logins for tester).
  Whether the text of one is logged anywhere is still for no_leak over
  /var/log.
