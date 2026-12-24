# MX Linux 25.4 on the A100 (BackShot1)

**2026-12-24: rehearsed once in QEMU, which failed on two faults of
BackShot1's own checks. Both are fixed; the second half has to run again.**
MX installed, booted, was adopted, backed up, wiped and restored, and the
restored system is the source's (see "The first rehearsal"). The A100 comes
after a rehearsal that passes. On `os/mx`: `testvm/realworld/mx-bootstrap.sh`,
its rehearsal `mx-bootstrap-qemu.sh`, their unit tests
(`testvm/test2/tests/test_mx_bootstrap.py`), BackShot1's two fixes
(`test_bs1_mx.py`, `test_bs1_manifest.py`) and the janitor row.

MX Linux 25.4 "Infinity", Xfce x64, of 20 December 2026, is Debian 13.8 with
sysvinit as its default init. The script installs it on the A100 from the
rescue stick, as MX's own installer does when a person picks "Regular install
using the entire disk" and "Encrypt" on a UEFI machine, and moves the slider
to 27 %. That installer is minstall (gazelle-installer 26.11mx25, package
`mx-installer`). Secure Boot is off on the A100. This is an OS branch
(`os/mx`, docs/os-branches.md).

## The layout: two LUKS volumes, the slider at 27 %

Decided on 2026-12-24. It is the layout of the plan the user approved that
day: UEFI with an ESP, plain ext4 /boot, and LUKS ext4 / and /home, like the
MX 25.3 run (2026-11-21, bs1-all's `lib-mx`). **The installer makes it, but
not by default.** With Encrypt ticked and nothing else touched, 26.11 makes one
LUKS volume, and /home is a directory in it.

| | This run: slider at 27 %, as 25.3's was | Not covered: slider untouched, 100 % |
|---|---|---|
| p1 | ESP, 256 MiB, from 1 MiB | the same |
| p2 | plain ext4 /boot, 1024 MiB, from 257 MiB | the same |
| p3, from 1281 MiB | LUKS2, ext4 /, 131519 MiB | LUKS2, ext4 / with /home in it, 487104 MiB |
| p4 | LUKS2, ext4 /home, 355585 MiB, from 132800 MiB | none |
| crypttab | two lines, each with `keyscript=decrypt_keyctl` | one line, no keyscript |
| fstab | a line for /home | none for /home |
| The passphrase | asked for / in the initramfs. sysvinit's `cryptdisks-early` then opens /home with the copy that decrypt_keyctl keeps in root's keyring for 60 s | asked for / in the initramfs |
| BackShot1's unlock (family D) | in the initramfs and in `cryptdisks-early` | in the initramfs only |

Both end at 488385 MiB on the A100 (512110190592 bytes).

**The installer's own default is not covered by this run.** Most people who
encrypt MX 25.4 get that one. What it needs of holt and BackShot1 is less than
this layout does: one LUKS volume that the initramfs opens, as in the rows of
Mint, Kubuntu and Debian 13. This layout can be compared with the 25.3 run,
and it tests more: `lib-mx` is the only family D row of bs1-all where sysvinit
opens a LUKS volume after the initramfs.

Why the default is one volume:

- The slider that divides the disk between / and /home has the range 0 to 100
  and starts at 100 (meinstall.ui:494-499), "Combined root and home"
  (autopart.cpp:480).
- Picking the drive or ticking Encrypt runs `setParams`. It moves a slider
  that is outside the recommended range into it, but leaves 100 alone
  (autopart.cpp:239 and 489-520).
- `buildLayout` adds a /home partition only if its size isn't 0
  (autopart.cpp:384).
- `makeCrypttab` adds the keyscript only for more than one LUKS volume
  (crypto.cpp:164).
- The ISO's own `/usr/bin/minstall` does the same. Its disassembly sets the
  slider's maximum and position to 100 and has the same exception for 100.
  The image has no `/etc/minstall.conf` to load other choices from.

So the 25.3 system had a person's choices in it, not the defaults. Its
partition table is what 27 % gives, to the sector.

**zram swap stays at the installer's default, 100 % of the RAM.** 25.3's
system had 25 %: the installer has offered 100 % since 2025. It is a
difference from the 25.3 run, and not a layout: nothing of it is on the disk
but `PERCENT=` in `/etc/default/zramswap`.

## Sources

- **ISO:** `MX-25.4_Xfce_x64.iso`, 2795870208 bytes, from
  https://downloads.mxrepo.com/mx25.4/Xfce/. sha256
  `578e63acfdc1a4bea1499bdc5188039a8fd7c9fc088c28cad72f26a9b142561f`. Its
  `.sig` is a good signature by key
  `F62EDEAA3AE70A9C99DAC4189B68A1E8B9B6375C` (Dolphin Oracle), which signed
  25.3 too. The ISO, its `.sha256` and `.sig`, and `mx-key.gpg` are in
  `chopin:/bkoscratch/rebuild-inputs/mx254/`.
- **The ISO's contents**, read on Chopin with xorriso, `unsquashfs -ll` and
  `-cat`, and the initrd unpacked. Nothing of it was run.
- **The installer's source:** github.com/gazelle-installer/gazelle-installer
  at commit `4eaded3803616a6c4d99f5e74d1e3d99befe069e` (2026-11-23). There is
  a tag for 26.10mx25 (`bb75136a`) and none for 26.11mx25. The commit is the
  last one before 26.11's changelog entry (24 November), and holds the one
  change that entry names: install the boot loader even when the firmware's
  boot entries can't be reached. Line numbers below are this commit's.
- **What the binary was checked for:** the start of the slider and of the
  zram percentage, both 100, and the names of the swap settings. The rest
  relies on the source.
- **The ISO's scripts** that take part in an install:
  `/usr/bin/minstall-launcher`, `/usr/bin/live-to-installed`,
  `/usr/sbin/mx-dkms-newkey`, and the initrd's `non-live-cmdline`.
- **A real MX install:** the 25.3 run's record on Bigfoot,
  `~/backotter-work/backshot1-runs/S7XMNF0Y787118/debian-13-20261121-065025`.
  Installer 26.09.1mx25 made that system. Its `baseline/` (fstab,
  sfdisk.txt, manifest.tsv, packages.txt) confirms the steps below, except
  where 26.10 changed them.
- **antiX's replay** of the same installer at `f945ad61a1`
  (docs/design/antix.md on `os/antix`, not merged): BIOS, without LUKS.
  Between that commit and `4eaded38`, `bootman.cpp`, `partman.cpp` and
  `oobe.cpp` changed, and no other C++ file did.

## What the image holds

- `/version` is `MX-25.4_Xfce_x64 Infinity December 20, 2026`.
- os-release is Debian's own: `ID=debian`, `VERSION_ID="13"`,
  `DEBIAN_VERSION_FULL=13.8`. MX names itself only in `/etc/lsb-release`
  (`DISTRIB_ID=MX`, `DISTRIB_RELEASE=25.4`).
- **Init:** sysvinit and systemd are both installed. `/usr/sbin/init` links to
  `../lib/sysvinit/init`. The live menu's first entry boots sysvinit, the
  second systemd. MX's `10_linux` gives the installed system a `(systemd)`
  entry too, in GRUB's submenu. We test the default, sysvinit.
- **Kernel** 6.12.122+deb13-amd64, initramfs-tools 0.148.4 (`MODULES=most`,
  zstd), cryptsetup-initramfs 2.7.5, keyutils, plymouth, no `CONFIG_CMDLINE`.
- **GRUB:** 2.12-9+deb13u4, grub-efi-amd64-signed and shim-signed.
  `/etc/default/grub` has `GRUB_CMDLINE_LINUX_DEFAULT="quiet splash"`,
  `GRUB_DEFAULT=0`, `GRUB_TIMEOUT=5`, `GRUB_DISABLE_OS_PROBER=false`, and
  `GRUB_DISTRIBUTOR` read from lsb-release ("MX 25.4 Infinity").
- **openssh-server isn't installed** (openssh-client is). avahi-daemon is,
  and starts in runlevels 2 to 5.
- **ufw is on** (`ENABLED=yes`, input policy DROP, IPv4 and IPv6). It lets in
  mDNS and ping, but not SSH.
- NetworkManager with no saved connection. lightdm logs `demo` in
  automatically. The live user is `demo`, uid 1000. The host name is `mx1`.
- `/etc/default/cryptdisks` has `CRYPTDISKS_ENABLE=Yes`.

## The installer's layout

GPT on UEFI, partitions from 1 MiB, the last one ending 1 to 2 MiB before the
disk's end (partman.h:39). Every partition is named `primary`.

| Mounted at | Made with | Label | Options in fstab |
|---|---|---|---|
| `/boot/efi` | `mkfs.msdos -F 32 -n EFI-SYSTEM` | `EFI-SYSTEM` | `noatime,lazytime,dmask=0002,fmask=0113,iocharset=ascii,utf8` |
| `/boot` | `mkfs.ext4 -F`, `tune2fs -c0 -C0 -i1m` | `boot` | `noatime,lazytime` |
| `/` | LUKS2, then as /boot | `rootMX25` | `noatime,lazytime` |
| `/home`, if separate | LUKS2, then as /boot | `homeMX` | `noatime,lazytime` |

- **Sizes:** the ESP is 256 MiB (base.cpp:110). /boot is there only with
  Encrypt, and is at least 1 GiB (base.cpp:154). / gets the slider's
  percentage of what is left, rounded up to a MiB, and /home the rest
  (autopart.h:82).
- **LUKS2** by `cryptsetup --batch-mode --key-size=512 --hash=sha512
  luksFormat`, everything else cryptsetup's default. Both volumes take the
  same passphrase. They open as `luks-UUID`, with `--allow-discards` where
  the disk can discard.
- **Swap** is a file, `/swap/swap`, with
  `/swap/swap swap swap defaults 0 0` in fstab. Its size is
  `round(sqrt(RAM in GiB))` GiB (swapman.cpp:214): 4096 MiB on the A100,
  which has 16 GB, and 3072 MiB in an 8 GiB guest.
- **zram swap** is on by default, at 100 % of the RAM. The comment in the
  image's `installer.conf` says it is off by default. The code says on
  (swapman.cpp:38), and 25.3's system had it.

fstab, with the separate /home (partman.cpp:1581):

```
# Pluggable devices are handled by uDev, they are not in fstab
/dev/mapper/luks-<U1> / ext4 noatime,lazytime 1 1
UUID=<boot> /boot ext4 noatime,lazytime 1 1
UUID=<esp> /boot/efi vfat noatime,lazytime,dmask=0002,fmask=0113,iocharset=ascii,utf8 0 0
/dev/mapper/luks-<U2> /home ext4 noatime,lazytime 1 0
/swap/swap swap swap defaults 0 0
```

crypttab, a line for each volume (crypto.cpp:163). With one volume the
keyscript is left out:

```
luks-<U1> UUID=<U1> none luks,keyscript=decrypt_keyctl,no-read-workqueue,no-write-workqueue,discard
```

## The installer's steps

`processNextPhase` (minstall.cpp:762) runs them in this order. The script
runs the same commands with the ISO's own tools: `/antiX/linuxfs` under a
tmpfs overlay, chrooted into, bound at `/live/aufs` and `/live/linux`, with
the ISO at `/live/boot-dev` and the target at `/mnt/antiX`. The installer's
umask is 0002: files it made in the 25.3 system are 0664.

1. **Blanking and the table** (partman.cpp:1291): `blkdiscard -fv` on the
   first and last 4 MiB, rounded to the larger of the discard granularity and
   the physical sector. It uses `-fvz` where the disk can't discard, or after
   the first call fails. Then `parted -s DISK mklabel gpt`, a
   `parted -s --align optimal DISK mkpart primary S MiB E MiB` for each
   partition, `parted -s DISK set 1 esp on`, and `partx -u DISK`.
2. **LUKS** (crypto.cpp:61), / and then /home, the passphrase on stdin.
3. **File systems** (partman.cpp:1427), as in the table above.
4. **Mounts** (partman.cpp:1657), in the order of their mount points: fstab's
   options plus `async,noiversion`, and `noinit_itable` for ext4. A mount
   whose options contain the letters `ro` is remounted `rw`. The ESP's
   `errors=remount-ro` does.
5. **The copy** (base.cpp:375): `cp -av` of `/live/aufs/boot`, then bin, dev,
   etc, lib, media, mnt, root, sbin, usr, var, initrd.img, vmlinuz, lib64,
   opt and home. **`/srv` isn't copied.** Then it removes the caches and
   histories of `homeexcludes.h` from /root and each home, and makes /opt
   0755 and /tmp 01777.
6. **`live-to-installed /mnt/antiX`** (base.cpp:296), from `/usr/bin`, where
   the launcher goes. So its relative globs (`etc/*.bak`, `etc/*-`) match
   nothing. It:
   - removes the live udev rules, the two empty generators in
     `etc/systemd/system-generators`, and the installer's `.desktop` files;
   - copies `rc.local.install` and MX's issue, and the live
     `/etc/init.d/debian/*` over `etc/init.d`;
   - runs `mx-dkms-newkey --yes --root /mnt/antiX`, which makes the system's
     own dkms key and signs its modules again;
   - clears run, tmp, var/tmp and the files of var/log;
   - **links `sbin/init` by the name of PID 1**: see "Where the script
     differs from the installer".
7. **fstab and crypttab** (base.cpp:297).
8. **The chroot** (base.cpp:299-303): `/dev` and `/sys` by `--rbind
   --make-rslave`, `/proc` by `--rbind`, a 100 MB tmpfs at `/run`, and
   `/run/udev`. Then it removes `/home/demo`, makes a new machine-id with
   dbus-uuidgen (base.cpp:340), and removes empty `media/sd*`.
9. **Services** (oobe.cpp:289, core.cpp:135): `update-rc.d -f NAME defaults`
   in the chroot for each service of `installer.conf` that the image has, then
   smbd and nmbd. `systemctl unmask` and `enable` run only where the unit is a
   link: sudo, saned and nfs-server. Errors are ignored.
10. **Names** (oobe.cpp:446): `127.0.1.1    HOST.example.dom HOST` in
    `/etc/hosts`; `/etc/hostname`, `/etc/mailname`, `/etc/defaultdomain`;
    `Workgroup` in smb.conf.
11. **Locale** (oobe.cpp:514): `update-locale LANG=en_US.UTF-8`,
    `/etc/papersize`, the time zone, `/etc/adjtime` (UTC), `/etc/default/rcS`,
    and the 12-hour clock in skel's `xfce4-panel.xml`.
12. **The user** (oobe.cpp:689): `passwd -l root`, `chpasswd` for demo, `cp -a
    /etc/skel` to the new home with the clock edit, `chown -R demo:demo`, mode
    0700. Then `sed s/demo/NAME/g` on group, gshadow, passwd, shadow, subuid,
    subgid and lightdm.conf. Automatic login goes off. `touch /var/mail/NAME`.
13. **`/etc/minstall.conf`**, mode 0600 (minstall.cpp:939).
14. **Swap** (swapman.cpp:121): `/swap` 0700, `mkswap -q --size NM --file` (the
    file is 0600), fstab's line. For zram: `update-rc.d -f zramswap defaults`,
    a copy of `/etc/default/zramswap` as `.bak`, and the file written again as
    `ALGO=lz4`, `PERCENT=100`, `SIZE=512`, `PRIORITY=100`. The systemd unit
    stays masked.
15. **The boot loader** (bootman.cpp:130), in the chroot:
    - `grub-install --no-nvram --force-extra-removable --target=x86_64-efi
      --bootloader-id=MX --recheck --locales= --efi-directory=/boot/efi`;
    - each `grub.mo` as `/boot/grub/locale/LANG.mo`;
    - `EFI/MX/fbx64.efi` copied to `EFI/BOOT/`, and `EFI/MX/grub.cfg` to
      `EFI/debian/`;
    - efivarfs remounted `rw`, every boot entry named `MX Linux` deleted, then
      `efibootmgr -qcL "MX Linux" -d DISK -p 1 -l /EFI/MX/shimx64.efi`;
    - `GRUB_CMDLINE_LINUX_DEFAULT="quiet splash"`: the live boot's own codes
      (`splasht`, `nosplash`, `init=`) are filtered out;
    - the ISO's `mtest-64.efi` copied to `/boot/uefi-mt/`;
    - `update-grub`, then `update-initramfs -u -t -k all`.
16. **Cleanup** (minstall.cpp:1753): `/var/log/minstall.log`, mode 0400;
    `/mnt/antiX/mnt/antiX` removed; everything unmounted.

## Where the script differs from the installer

- **sbin/init.** live-to-installed links it to systemd or to sysvinit by the
  name in `/proc/1/comm`. On the rescue stick PID 1 is systemd, so it picks
  systemd. The script links it to `lib/sysvinit/init` afterwards, as a live
  session booted from the default entry does. It checks the link then and
  again at the end, and the rehearsal checks PID 1.
- **openssh-server** comes from Debian's archive, whose signature apt checks.
  BackShot1 can't reach the system otherwise. The live root's apt fetches the
  packages **before the disk is touched**, so a missing network stops the run
  while nothing is lost. Only `debian.sources` is read. The script refuses if
  apt would remove anything, or bring in another systemd, udev, init, kernel,
  GRUB or shim. The packages are installed after the installer's own steps,
  from those files (`--no-download`), with a `policy-rc.d` in place. The
  output lists every package that is new, upgraded (old and new version) or
  removed.
- **ufw stays on**, with one rule more: port 22, in `user.rules` and
  `user6.rules`, as the text that `ufw allow 22/tcp` writes. `ufw` itself isn't
  run: it would work on the rescue's own firewall.
- **For BackShot1's login:** root's `authorized_keys`, the fixed SSH host key,
  and `PermitRootLogin prohibit-password` in `sshd_config.d`.
- **VirtualBox's rc links.** The live boot removes them on real hardware, so
  the installer copies a system without them. The script removes them in the
  target with `update-rc.d virtualbox-guest-utils remove`.
- **No live session ran.** Its other traces are missing: the localized skel,
  the leftovers in `/etc/live`, and rc links renumbered by the live boot.
- **Old signatures** on the disk's partitions are wiped first (`wipefs`). The
  installer only blanks the first and last 4 MiB of the disk.
- **Crash dumps** in the firmware's variables stay. The installer deletes them.
- update-grub runs with os-prober off, by a file in `/etc/default/grub.d` that
  is removed afterwards. Otherwise grub.cfg would list the stick.
- `/etc/minstall.conf` and `/var/log/minstall.log` are one-line stand-ins with
  the installer's modes.
- No `hwclock --hctosys`, and no zram swap on the rescue during the install.
- `/etc/hosts`, fstab, timezone and adjtime are 0644, the modes they have in
  the image. 25.3's were 0664, probably in its image already: its
  `/etc/adduser.conf`, which no step of the installer writes, was 0664 too,
  with the image's date.
- The time zone is Europe/Paris and the user is `tester`, as in the other
  bootstraps. tester's random password is in `/root/tester-password` (600) and
  is printed nowhere.

**What it refuses**, before it writes anything: an ISO of another size or
sha256, a serial that no disk or more than one disk has, a USB disk, the disk
that holds the ISO, KEYS_DIR or the stick, a disk with something mounted, one
too small for MX (/ gets less than 16 GiB), a rescue not booted by UEFI, and a
passphrase that can't be typed. A check that can't be made is a refusal too.

## BackShot1

bs1-luks already has MX's case: family D, decrypt_keyctl replaced by
`/usr/local/lib/backshot1/unlock-key`, and on sysvinit the volumes that
cryptdisks opens. The 25.3 run passed that way, with `UNLOCK=drive` for both
volumes, and so did the rehearsal. The run will be named `debian-13-DATE`,
since os-release says Debian 13.

bs1-verify took two fixes (2026-12-24). Both are in the test tools; what a
restore writes hasn't changed.

**When the boot is over.** MX has systemd installed, but sysvinit is PID 1.
`systemctl is-system-running` says "offline" there however long one waits.
bs1-verify waited its 5 minutes and failed; bs1-backup waited as long before
its baseline and went on. (25.3's run passed because bs1-verify took any
state but "unknown" for a finished boot until 1 December.) Now
`system_settled` knows this case: `systemctl` exists, PID 1 is sysvinit's
init, and `/etc/inittab` has it run Debian's `rc`. The boot is over, state
`sysv-rc-finished`, when both of these hold:

- No process has `rc` as an argument, under any of its three names. In MX,
  `/etc/init.d/rc` is a wrapper from `init-diversity-tools` that becomes
  `/usr/lib/init/rc` at once, so the name in inittab is never in the process
  list. The rehearsal script looked for that name, so its check that rc had
  ended could not fail. Its process lists show that rc had in fact ended at
  both boots. It looks for the right names now.
- init has started one of inittab's `respawn` entries, the gettys. They come
  after the line that runs `rc`, and init waits for that one. So a wrapper
  under a new name can't pass unseen.

`runlevel` doesn't count: it says 5 before `rc` starts. If `rc` still runs
after 5 minutes, the check fails and says so. "No unit fails that didn't
before the backup" is now `n/a` under sysvinit. It used to pass, since
`systemctl --failed` lists nothing there.

Only that case changes. MX started from GRUB's systemd entry is judged by
systemd as before. A sysvinit system without `systemctl` still gets
`no-systemd`, so `n/a` for both checks. That is Devuan with sysvinit. antiX
26.1 has runit and no `systemctl`: the same `n/a`. Slackware, PCLinuxOS,
Puppy, EasyOS, dinit and 66 are asked before it, as they were.

**`/etc/current_run_level`.** MX's `/usr/bin/lightdm-shutdown` touches this
file, and LightDM runs that script as root each time a greeter starts
(`greeter-setup-script` in `/usr/share/lightdm/lightdm.conf.d/02_MX.conf`).
At runlevel 0 or 6 it also writes the digit in it. In the rehearsal the file
was empty, 0644 and root's on both sides, without attributes. Only its mtime
differed, each time that of the boot. bs1-manifest now expects what the
script does, where the baseline has the script: a new mtime, `0` or `6`
written in it, or the file made (it isn't in the image). Other bytes, a file
emptied or gone, and another mode, owner or attribute still fail.

## bko-holt

No change is expected in `holt/src`. os-release is Debian 13's, so the
`("debian", "13")` row takes it, as it took 25.3.

New since 25.3 is the ESP's `iocharset=ascii,utf8`. load mounts with fstab's
options, so the rescue's kernel needs `nls_ascii`. The dev image of
2026-12-17 (kernel 7.3.0-11) has it.

**Known fidelity gap, left as it is.** The installer's `tune2fs -i1m` sets the
ext4 superblock's check interval, on /boot, / and /home. load's mke2fs doesn't
keep it, so a restored system has no check by time. This holds for every ext
source with an interval. antix.md on `os/antix` has the details. Nothing in
holt changes for this run (2026-12-24).

## Rehearsal

`mx-bootstrap-qemu.sh TEST_IMG ISO TOOLS_DIR WORK_DIR [PORT]`. OVMF's Secure
Boot build with an empty variable store (supported but off, as on the A100), a
blank NVMe disk of the A100's exact size, 8 GiB of RAM, and a USB drive that
is staged over SSH with the ISO, the script and the keys.

1. **rescue:** the stick. Seven refusals: a wrong ISO by size and by sha256, a
   serial that no disk has and one that two have, the USB drive, the disk that
   holds KEYS_DIR, and, after the install, the target with its ESP mounted.
   The install, with a watch for the passphrase in any process's command line
   or environment. Then the teardown: no mount, LUKS mapping or loop device
   left, and "MX Linux" first in the boot order.
2. **mx:** the installed disk, the passphrase typed. PID 1 is sysvinit's init.
   ufw is active, with port 22 as its only rule. The mounts, the swap file,
   zram and the services. The partition table, fstab and crypttab to the byte,
   the labels, GRUB's command line, the ESP's files, the user. BackShot1's
   scripts staged as `backshot1 stage` does, and bs1-adopt twice, the second
   changing nothing.
3. **mx-drive:** nothing typed. SSH answers after this reboot too, ufw is still
   active (now with bs1-adopt's mDNS rule), PID 1 is still sysvinit's, and
   `bs1-verify --unlock` says that the drive's key opened both volumes.
4. **bs1:** the backup, the wipe, the restore from the rescue image, and the
   boots of the restored system, with the drive and without it. `bs1-qemu.py`
   did all of that already, for KDE Linux and deepin among others, and needed
   no change. The script calls it on the disk that step 2 adopted.

bs1-qemu.py doesn't look at PID 1 or at `ufw status` on the restored system.
bs1-verify compares every file there with the source, `/usr/sbin/init`'s link
and ufw's rules among them, and the SSH login itself passes ufw. Its guests
get 6 GiB of RAM, not 8.

### The first rehearsal (2026-12-24, chopin)

**FAILED**, for the two reasons under "BackShot1". Everything before
bs1-verify passed: the install with its refusals, both boots, bs1-adopt twice,
the backup, the wipe, the restore, and the restored system's boot from NVRAM
with the drive's key. The strict comparison before the first boot and the
layout comparison both found no differences. bs1-verify then had two
failures: "the boot finished (system state: offline)", and
`changed: etc/current_run_level`, the one unexpected path of 285,419.

The kept manifests, compared again with the fixed bs1-manifest: exit 0,
nothing unexpected. The unfixed one gives the run's own `compare.txt` to the
byte. (They were read from a copy of the drive's image with `debugfs`.) Not
run yet, because the harness stopped at the failure: step (f), the restored
system's boot without the drive. The run's files are
`chopin:/bkoscratch/mx-wt/fail1` (its WORK_DIR, moved there) and
`/bkoscratch/mx-wt/rehearse`.

### What is where (looked at on 2026-12-24, nothing copied)

| | |
|---|---|
| The host | chopin: the only one with the ISO, so nothing big has to be copied. It had 26 GiB of RAM disk and 38 GiB of memory free for reservations, and 404 GB on `/bkoscratch`. Any other host needs the ISO first (2.8 GB) |
| ISO | `chopin:/bkoscratch/rebuild-inputs/mx254/MX-25.4_Xfce_x64.iso` |
| TEST_IMG | `~/backotter-work/images/linux/test/backotter-live-linux-dev.20261217.2dd7d12-amd64.img`, on all six amd64 hosts |
| OVMF, QEMU and the other tools | on all six |
| TOOLS_DIR | **on none yet.** `rustic-bko` is there (`~/backotter-work/bko-bin/linux`, 0.12.0+backotter.8). The promoted `bko-holt` in `holt-bin/linux` is 2dd7d12 of 17 December: 471 commits of `holt/src` older than this branch. So it is built from the branch, as for Sparky and TUXEDO |

TEST_IMG's own `bko-holt` is 2dd7d12 too. That doesn't matter here:
bs1-backup and bs1-restore run the one on the drive, which is TOOLS_DIR's.

### The commands

To copy and build first, from Bigfoot (the branch's committed files, then its
`bko-holt`):

```
H=m@chopin.local
git -C ~/git/backotter-os-mx archive os/mx | ssh "$H" 'mkdir -p ~/backotter-work/mx-wt && tar -x -C ~/backotter-work/mx-wt'
ssh "$H" 'mkdir -p /mnt/bko-ram/mx-wt/build /bkoscratch/mx-wt/tools && cd ~/backotter-work &&
  WEAR_TAG=mx:build ./cmp-run.sh --reserve 3 4 env TMPDIR=/mnt/bko-ram/mx-wt/build \
    HOLT_SRC=$HOME/backotter-work/mx-wt/holt HOLT_OUT=/bkoscratch/mx-wt/tools \
    HOLT_LOGS=/bkoscratch/mx-wt/holt-logs ~/backotter-work/mx-wt/testvm/holttest1d/build-holt.sh linux &&
  cp -p bko-bin/linux/rustic-bko /bkoscratch/mx-wt/tools/; rm -rf /mnt/bko-ram/mx-wt/build'
```

The rehearsal, both halves:

```
ssh "$H" 'cd /mnt/bko-ram && WEAR_TAG=mx:rehearse DISK_DIR=/bkoscratch/mx-wt/rehearse \
  setsid -f ~/backotter-work/cmp-run.sh --reserve 8 10 ~/backotter-work/mx-wt/testvm/realworld/mx-bootstrap-qemu.sh \
    ~/backotter-work/images/linux/test/backotter-live-linux-dev.20261217.2dd7d12-amd64.img \
    /bkoscratch/rebuild-inputs/mx254/MX-25.4_Xfce_x64.iso /bkoscratch/mx-wt/tools /mnt/bko-ram/mx-wt \
    >/bkoscratch/mx-wt/rehearse.log 2>&1 </dev/null'
```

It is over when `rehearse.log` ends with `PASS` or a `FAILED:` line. The
second half alone, after a failure in it (the installed disk is only its
backing file, so it is still as the first half left it). The first rehearsal's
WORK_DIR is in `fail1` now, and its second half's directory is moved aside,
not deleted:

```
git -C ~/git/backotter-os-mx archive os/mx | ssh "$H" 'mkdir -p ~/backotter-work/mx-wt && tar -x -C ~/backotter-work/mx-wt'
ssh -n "$H" 'mv -n /bkoscratch/mx-wt/rehearse/bs1 /bkoscratch/mx-wt/rehearse/bs1.fail1'
ssh "$H" 'cd /mnt/bko-ram && WEAR_TAG=mx:bs1 setsid -f ~/backotter-work/cmp-run.sh --reserve 1 8 \
  python3 ~/backotter-work/mx-wt/testvm/realworld/backshot1/bs1-qemu.py \
    ~/backotter-work/images/linux/test/backotter-live-linux-dev.20261217.2dd7d12-amd64.img \
    /bkoscratch/mx-wt/fail1/guest /bkoscratch/mx-wt/tools /bkoscratch/mx-wt/rehearse/bs1 --port 3036 \
    --adopted --luks-typed --luks-monitor --discard-on-pass >/bkoscratch/mx-wt/bs1.log 2>&1 </dev/null'
```

It takes the scripts for the drive from `~/backotter-work/mx-wt`, so the copy
comes first.

**The reservation is an estimate.** D 8 is for WORK_DIR: the stick's copy
(1.3 GB) and the USB drive with the 2.8 GB ISO, about 5 GB in all. M 10 is for
the 8 GiB guest and QEMU. The NVMe image and bs1-qemu.py's directory are in
DISK_DIR, on the SSD, about 35 GB: LUKS leaves nothing sparse.

## Real run

Only after the user says so, on the serial the user confirms
(S7XMNF0Y787118).

1. Put `mx-bootstrap.sh`, the ISO and the keys on the drive, from the booted
   stick (testvm/realworld/backshot1/README.md, "Putting a bootstrap on the
   drive"): the first two in `backshot1/mx/`.
2. On the stick, as root, with a network (openssh-server):

   ```
   mx-bootstrap.sh S7XMNF0Y787118 /mnt/bs1-backup/backshot1/mx/MX-25.4_Xfce_x64.iso /mnt/bs1-backup/backshot1/keys a100
   ```

   It erases the disk and ends with `BKO-MX-INSTALL-OK`. The host name is
   `a100`, `SOURCE_HOST` in `a100.conf`.
3. Boot MX and type the passphrase. Then `backshot1 --on a100 wait-host`,
   `stage TOOLS_DIR` and `adopt`, and the run itself.

## Unverified assumptions

Those most likely to break in the rehearsal come first.

1. The image's tools work in a chroot on the rescue's kernel: grub-install,
   update-initramfs, and `mx-dkms-newkey`, which signs modules with the
   image's kbuild tools.
2. Plymouth's prompt takes the passphrase typed through QEMU's monitor. Keys
   typed after the disk is open could land in the login screen.
3. Without the drive, /home's prompt follows root's: `cryptdisks-early` asks
   again, since BackShot1's keyscript keeps no copy for it. bs1-qemu.py types
   three times (75, 105 and 135 s), which has to cover both prompts.
4. At the first boot, before adopt, `cryptdisks-early` runs within the 60 s
   that decrypt_keyctl keeps the passphrase, so it is asked for once. The
   rehearsal types blindly and more than once, so it can't show this.
5. The target's `apt-get --no-download` installs openssh-server from what the
   live root's apt fetched. Which packages come is known, see below.
6. sysvinit starts ufw, with the script's rule, at the first boot. That ufw
   takes the rule is known, see below.
7. QEMU's NVMe and the A100's report a discard granularity, so crypttab gets
   `discard`. The A100's did for 25.3.
8. The rescue's kernel mounts the ESP with `iocharset=ascii`. The dev image of
   2026-12-17 has `nls_ascii`.
9. The installer's own `minstall` 26.11 does what the source at `4eaded38`
   does in every step. Only three values were checked in the binary.
10. en_US gives the 12-hour clock: Qt's en_US `timeFormat()` starts with "h".
11. The A100 shows the rescue between 12.25 and 20.25 GiB of RAM, so the swap
    file is 4096 MiB. 25.3's was.

Checked on 2026-12-24 without a VM, on Bigfoot with Debian's own tools:

- **openssh-server fits the image.** apt's simulation, with the image's
  package list and Debian's index, installs three new packages:
  openssh-server and openssh-sftp-server 1:10.0p1-7+deb13u4, the version of
  the image's openssh-client, and libwtmpdb0. It upgrades and removes nothing.
  Once the archive has a newer version, apt upgrades the client too, and the
  output says so.
- **ufw takes the script's rule as its own.** Debian's ufw 0.36.2-9 is the
  image's version, and the image's rule files are the package's. In a private
  network namespace port 22 was open and port 23 closed, over IPv4 and IPv6.
  `ufw allow 22/tcp`, bs1-adopt's command, found the rule there. The
  rehearsal's check told both right states from four wrong ones.
