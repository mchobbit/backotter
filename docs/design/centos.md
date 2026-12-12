# CentOS Stream 10 on the Thinkpad, by its own installer

**Rehearsed once, not passed yet.** The first QEMU rehearsal (2026-12-12,
on copland) installed CentOS Stream 10 and booted it to GDM, but its second
boot failed on SSH: a fault of the rehearsal's QEMU, now fixed (see "First
rehearsal"). Nothing has run on the A100.

BackShot1 on CentOS Stream needs the Thinkpad (the Lenovo A100) installed the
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
  every RPM in the ISO's BaseOS and AppStream against the CentOS Official
  key, fingerprint `99DB 70FA E1D7 CE22 7FB6 4882 05B5 55B3 8483 C65D`. It
  uses the key file the installed system carries
  (`/etc/pki/rpm-gpg/RPM-GPG-KEY-centosofficial*`), chosen by that
  fingerprint.
- CentOS Stream 10 is built for x86-64-v3. The script refuses a CPU without
  avx, avx2, bmi1, bmi2, f16c, fma, abm (LZCNT), movbe or xsave. It has not
  been checked that the A100's CPU has them; the script's check will say.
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
  - No `inst.sshd` on the Thinkpad. The installer's root has an empty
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

Expected beyond the layout:

- crypttab has three lines, `luks-<UUID> UUID=<UUID> none discard`.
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
  must not be used or backed up. On the Thinkpad, `RESULT` is the only check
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

## BackShot1's unlock: family S, no change needed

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
- `rd.luks.uuid` does not override crypttab. The `over` pattern matches only
  `rd.luks.options`, `rd.luks.key` and `rd.luks.crypttab`.

`bs1-verify --unlock` reads each volume's
`/run/systemd/cryptsetup/keydev-NAME` mount from this boot's journal. All
three volumes are expected to say `drive` with the drive in, and `typed`
without it.

The unit tests check:

- the `over` pattern against an EL10 command line with two `rd.luks.uuid=`;
- with bash 4, `lk_tab_line` and `lk_tab_edit` on three Anaconda lines, and
  that a second edit reproduces the first.

The Mac has only bash 3.2, so that bash 4 test skips here. The same two
functions were run by hand under bash 3.2 on 2026-12-11. They gave
`none discard` for each line, and three tab-separated lines ending
`discard,keyfile-timeout=30s`.

No shared BackShot1 file needs a change.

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
   - the boot finished and no unit failed;
   - CentOS Stream 10 and the host name;
   - Enforcing, and no AVC/USER_AVC/SELINUX_ERR;
   - the layout in the table above (five partitions, three LUKS2, no LVM);
   - crypttab, BLS and rd.luks.uuid, the initramfs modules, the ESP files,
     and BootCurrent = shimx64;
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
   - the ISO's RPM signatures against the CentOS Official key;
   - then BackShot1's scripts staged as `backshot1 stage` does, and
     `bs1-adopt` twice:
     - the record is family S, dracut, all three volumes, xfs;
     - each crypttab line has the drive's key;
     - the initramfs crypttab has it for / and swap;
     - the second run is "unchanged; the initramfs isn't remade".
3. **centos-drive.** Nothing typed. `bs1-verify --unlock` says
   `UNLOCK=drive`, and each volume `drive`.
4. **centos-nodrive.** The disk alone. The passphrase is typed after the
   30 s keyfile-timeout. The result is `UNLOCK=attended`, each volume
   `typed`, and no_leak.

To be run only after the user says so, on a host picked with
`testvm/pick-host --reserve 6 12 --guest …`. It runs from a branch-work copy
(`~/backotter-work/centos-wt`), with the ISO from the rebuild inputs:

```
cd /mnt/bko-ram && WEAR_TAG=centos:rehearse DISK_DIR=/bkoscratch/centos-wt \
  ~/backotter-work/cmp-run.sh --reserve 6 12 ~/backotter-work/centos-wt/testvm/realworld/centos-bootstrap-qemu.sh \
  <rescue test img> /bkoscratch/rebuild-inputs/centos10/CentOS-Stream-10-20261207.0-x86_64-dvd1.iso /mnt/bko-ram/centos-wt
```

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

## Real run (the Thinkpad)

Copy these to mybig512's XFS (`LABEL=mybig512`):

- `testvm/realworld/centos-bootstrap.sh` → `backshot1/centos/centos-bootstrap.sh`
- `CentOS-Stream-10-20261207.0-x86_64-dvd1.iso` → `backshot1/centos/`
- `backshot1/keys/disk-passphrase` (`printf '%s'`, no newline), next to the
  existing `authorized_keys` and `ssh_host_ed25519_key{,.pub}`.

On the rescue system, as root:

```
mkdir -p /mnt/bs1-backup && mount LABEL=mybig512 /mnt/bs1-backup
bash /mnt/bs1-backup/backshot1/centos/centos-bootstrap.sh S7XMNF0Y787118 \
  /mnt/bs1-backup/backshot1/centos/CentOS-Stream-10-20261207.0-x86_64-dvd1.iso /mnt/bs1-backup/backshot1/keys thinkpad
```

- `--dry-run` first, if wanted (as an argument: `sudo` keeps it).
- The script prints `BKO-CENTOS-KEXEC`, then SSH drops.
- No `--installer-sshd` here: the installer runs no sshd. Its progress is on
  the Thinkpad's screen; its logs and `RESULT` land on the drive's
  `backshot1/centos/install-<time>/`. Go on to BackShot1 only if `RESULT` is
  `BKO-CENTOS-INSTALL-OK`.
- It reboots into CentOS Stream. Until bs1-adopt, every boot asks for the
  passphrase (Plymouth). It is asked once: systemd-cryptsetup tries the
  cached passphrase on the other volumes.

## Unverified until the rehearsal passes

The first rehearsal settled these: the `.treeinfo` values,
`graphical-server-environment` in the comps, blivet with the hybrid-ISO
drive, `systemctl get-default` in the chroot `%post`, and one typed
passphrase opening all three volumes. Still open:

- That boot 2 answers on SSH with the NIC at its fixed slot, and every check
  after that: none of them has run yet.
- crypttab's exact options (`discard` is expected).
- Whether `rd.luks.uuid` names the swap as well as /.
- /boot's exact size, and the ESP's size.
- That kexec, the kexec'd kernel's EFI runtime services, and the A100's
  graphics and NIC all work on the A100 (as in alma.md). In QEMU the kexec
  and the install worked.
- Whether kdump with a LUKS root leaves a failed unit. The rehearsal fails
  on any failed unit.
- Keys the typer sends after the volumes opened land at GDM's prompt (the
  first rehearsal's secure log shows them as failed logins for tester).
  Whether the text of one is logged anywhere is still for no_leak over
  /var/log.
