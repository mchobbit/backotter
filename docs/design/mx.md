# MX Linux 25.4 on the A100 (BackShot1)

**2026-12-25: BackShot1 on the A100 passed: install, backup, one restore
round and verify, nothing unexpected (see "Real run").** Before it, the QEMU
rehearsal passed, and HoltTest1 run mxl2 differed in three file modes alone,
which the user accepted that day (see "Run mxl2"); load has since been changed
to give them back (see "Run mxl1"), which no run on MX has shown yet. On `os/mx`:
`testvm/realworld/mx-bootstrap.sh`, its rehearsal `mx-bootstrap-qemu.sh`, the
guest's builder `testvm/make-mx.sh`, their unit tests
(`testvm/test2/tests/test_mx_bootstrap.py`), BackShot1's two fixes
(`test_bs1_mx.py`, `test_bs1_manifest.py`), console-boot.py's new prompt
(`test_console_boot.py`), vm-mount's and ht1.sh's parts for the guest
(`test_ht1_mx.py`) and the janitor row.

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

No change was needed in `holt/src` for this run. (Later, for an ESP shared with
another system: the next section.) os-release is Debian 13's, so the
`("debian", "13")` row takes it, as it took 25.3.

New since 25.3 is the ESP's `iocharset=ascii,utf8`. load mounts with fstab's
options, so the rescue's kernel needs `nls_ascii`. The dev image of
2026-12-17 (kernel 7.3.0-11) has it.

**Known fidelity gap, left as it is.** The installer's `tune2fs -i1m` sets the
ext4 superblock's check interval, on /boot, / and /home. load's mke2fs doesn't
keep it, so a restored system has no check by time. This holds for every ext
source with an interval. antix.md on `os/antix` has the details. Nothing in
holt changes for this run (2026-12-24).

## An ESP shared with a real Debian

2026-12-28, at the user's request, for MX and for antiX. The user approved the
merge once the comparison below passes. It passed on 2026-12-29.

**The fault:** MX and antiX say `ID=debian` in os-release, as Debian does. With a
real Debian on the same ESP, load could run `grub-install --bootloader-id=debian`.
That writes MX's GRUB over Debian's and leaves `EFI/MX` old. It happened when no
boot entry named a loader, and when Debian's entry started the source or came first.
VitruvianOS had the same fault (docs/design/vitruvian.md).

**The rule now:** if the source is MX or antiX, and another system's loader is on an
ESP too, GRUB goes to `EFI/MX` (`EFI/antiX`), spelled as the ESP spells it.

| | What load does |
|---|---|
| `grub-install` | `--bootloader-id=MX` (`antiX`) |
| `EFI/debian` | left as the backup has it, but for `grub.cfg` |
| `EFI/debian/grub.cfg` | gets the content of `EFI/MX/grub.cfg` if the Debian that it leads to isn't restored; else left as the backup has it ("When load corrects `EFI/debian/grub.cfg`") |
| A boot entry for another installer's directory (Debian's, Ubuntu's, Windows's) | doesn't decide where GRUB goes; it is made again as it was |
| A boot entry for a directory of the user's own (`EFI/mine`) | followed, as before |
| `EFI/BOOT/BOOTX64.EFI` | the rules for every system: written anew only if it was a copy of MX's own GRUB, or with `--removable` |
| Debian's entry is first and its menu isn't in the backup | MX's entry goes first, a new one if it had none (docs/design/sparky.md) |

**If no other installer's directory has a loader, nothing changes.** A lone MX has an
`EFI/debian` too, but with a `grub.cfg` alone. The installer copies it there from
`EFI/MX`, for a start from `EFI/BOOT` (see "Which grub.cfg the signed GRUB reads"). So
only a file that ends in `.efi` counts as another system's.

**A lone MX can still count as shared.** If its `/etc/default/grub` is Debian's, a plain
`grub-install` puts MX's own GRUB in `EFI/debian`, and `EFI/MX` is then the old one. The
dump can't tell that from a Debian's GRUB. Load writes to `EFI/MX` and leaves
`EFI/debian` as it was. The note says that `EFI/debian` "may be" another system's, unless
its `grub.cfg` names a filesystem that is neither MX's `/boot` nor its `/`.

### How load knows MX and antiX

`dump` now records `DISTRIB_ID` from `/etc/lsb-release` as `os.distrib_id`, for every
system that has one. A plain Debian has no such file. The field is left out if
there is none. An older bko-holt doesn't look at the field.

| The dump | Load takes the source for MX (antiX) if |
|---|---|
| has `os.distrib_id` | it is `MX` (`antiX`); unless a fixed `GRUB_DISTRIBUTOR` says Debian, or that or the first name in GRUB's menu says the other of the two |
| hasn't (an older dump) | the first name in GRUB's menu starts with the word "MX" ("antiX"), **and** `GRUB_DISTRIBUTOR` reads `/etc/lsb-release` or starts with that word itself |

An older dump needs both, because a real Debian can have MX in its menu: os-prober
puts it there, after Debian's own entries. A first entry that os-prober made
("(on /dev/...)") doesn't count.

### The plan's WARNINGs

- **It may be MX.** Something in the dump speaks for MX, but the table's conditions
  aren't met, or an older dump has a name of the user's own. If GRUB then goes over a
  loader in `EFI/debian`, and `EFI/MX` has one too, the plan says so and what to do.
  The commands are what they were.
- **No loader in `EFI/MX`, but one in `EFI/debian`.** Load can't tell whose that is.
  It still writes there, as before, and the plan says so.
- **`EFI/BOOT` starts the machine, and can stop with no menu.** No boot entry that is made
  starts anything (or `--no-nvram`), or the first that does is for `EFI/BOOT`. The plan
  says what can stop, and gives the command that makes MX's entry:
  - The fallback is MX's own signed GRUB. `EFI/BOOT` has no `grub.cfg`, so it reads
    `EFI/debian/grub.cfg`. That leads to a filesystem that isn't restored, and load
    can't correct the file.
  - The same, but with `EFI/BOOT/fbx64.efi`, as MX's installer leaves it. Shim starts
    that first. It makes a boot entry for each directory that has a `BOOTX64.CSV`, in the
    ESP's order, and starts the first, which may be Debian's.
  - The fallback is another system's loader, whose menu isn't, or may not be, in the
    backup. Not said of Debian's shim where load corrects the file.
- **MX's signed GRUB is older than 2.12, or the dump doesn't have its version.** It may
  read only `EFI/debian/grub.cfg`, even from `EFI/MX`. If that leads to a filesystem that
  isn't restored, and load can't correct it, the plan says which file to copy.
- **`--reformat` of the filesystem with `/boot`, and the first boot entry starts a GRUB
  in `EFI/debian` that may be MX's own.** That GRUB is left as it was, reads only the old
  filesystem type, and stops. The plan says to put MX's entry first. Not said of a shim:
  the signed GRUB behind it has the readers for ext4, XFS, Btrfs and others built in.

If the source is surely MX or antiX, there is no "may be VitruvianOS" WARNING.

### Which grub.cfg the signed GRUB reads

Seen on 2026-12-28 by booting, with `EFI/debian/grub.cfg` naming a filesystem that isn't
there. MX 25.4 (GRUB 1+2.12+9+deb13u4) and antiX 26.1 (deb13u2) did
the same.

| Started from | GRUB | What it did |
|---|---|---|
| `EFI/MX`, by MX's boot entry, with `EFI/MX/grub.cfg` | 2.12 (also Debian 13.0's, 1+2.12+9) | started MX |
| the same, but without `EFI/MX/grub.cfg` | 2.12 | stopped at `grub>` |
| `EFI/BOOT`, with no boot entries and no `fbx64.efi` | 2.12 | stopped at `grub>` |
| `EFI/MX`, by MX's boot entry, with `EFI/MX/grub.cfg` | Debian 12's 1+2.06+13+deb12u1 | stopped at `grub>` |

So:

- **GRUB 2.12** reads the `grub.cfg` in the directory that it was started from. Only if
  there is none does it read `EFI/debian/grub.cfg`. MX's own boot entry is then enough.
- **GRUB 2.06** reads only `EFI/debian/grub.cfg`, wherever it is started from. MX 23 and
  antiX 23 are on Debian 12, which has it.
- **With `EFI/BOOT/fbx64.efi` and no boot entries**, that program makes the entries in the
  order of the ESP's directories and starts the first: MX if `EFI/MX` comes before
  `EFI/debian`, else Debian. A restored ESP had `BOOT`, `MX`, `debian`.

### When load corrects `EFI/debian/grub.cfg`

**The user's decision (2026-12-28):** "Correct it: Point it at MX only when its Debian isn't
restored; shown in the comparison." The same for antiX.

**The reason:** MX's installer makes that file lead to MX, by copying `EFI/MX/grub.cfg`
there (`bootman.cpp`). A Debian installed later makes it lead to Debian. If that Debian
isn't restored, a GRUB that reads the file stops at its prompt. That matters mainly when
`EFI/BOOT` starts the machine, and with GRUB 2.06 at every start.

A step after `grub-install` does it, on the restored ESP (`GRUB_DEBIAN_STUB`). It is in every
plan for a sure MX or antiX on a shared ESP, if GRUB goes to `EFI/MX` (`EFI/antiX`). The
plan says what may happen. The step decides by the restored file and the disks that are in
the machine then, and says what it did.

| `EFI/debian/grub.cfg` | The step |
|---|---|
| leads to a filesystem that is on no disk of the machine | replaces the content |
| leads to one that load made empty, because it wasn't mounted when the dump was made | replaces the content: the usual dual boot on one disk |
| leads to a filesystem that is restored, or is on another disk of the machine | leaves it byte for byte |
| names a LUKS container (`cryptomount -u`) that was closed when the dump was made, and whose header the restore erased: any on a partition or a disk | replaces the content |
| names a closed LUKS container that is on a disk of the machine. That can be the old one: on an LVM volume or an array, a restore onto the source's own disk can leave it whole | leaves it byte for byte; with a warning if the dump has it |
| leads to a filesystem that load made empty and that is on another disk too: the source's old disk, still attached | leaves it, with a warning that gives the command to run if that disk goes |
| holds anything but the lines that `grub-install` writes, or names no UUID, or one of a ZFS pool or a FAT | leaves it, with a warning |
| isn't there | makes nothing |
| is a symbolic link, or a directory on the way is one | leaves it, with a warning |

It also leaves the file, with a warning, if:

- `EFI/MX/grub.cfg` isn't there, or leads to a filesystem that isn't found;
- a disk is part of an array, a volume group or a bcache that isn't all active and readable:
  the Debian may be in there. An array can be assembled and not started, and a group can
  have one volume that isn't active; both count. The same goes for three harmless things, with
  which load never corrects the file by itself:
  - a thin snapshot that LVM leaves inactive;
  - a disk of a volume group that holds no volume;
  - an Intel or DDF RAID, whose container is never active itself;
- `blkid` isn't there or fails, or the new file can't be written.

What counts as a file that `grub-install` writes:

- Every line is a `cryptomount -u`, a `search` by UUID, a `set prefix=`, an `insmod`, a
  `configfile`, a comment or empty.
- The step doesn't look at the path after `configfile`, nor at what follows
  `set prefix=...;` on the same line. A file that you changed only there is replaced too,
  if its filesystem isn't restored.

What the step can't see:

- **A closed LUKS container is recognised only by a `cryptomount` line.** If the file has
  none, and the filesystem that it names is in a closed container, it is replaced.
  `grub-install` writes that line whenever `/boot` is encrypted.
- **A volume group whose volumes were all inactive at the dump**, as on antiX, which has no
  LVM tools. Load makes the group since 2027-01-01, and its volumes only with `--accept-empty`,
  which clears the first 4 MiB of each. A container's header is then gone, so the file is
  replaced.
- **"Restored" is said of a filesystem, not of the Debian in it.** The file stays, although
  the menu is lost, if the Debian's filesystem was mounted when the dump was made but its
  files aren't in the backup: another mount hid it, `bko-backup` left it out, or the
  Debian is in a btrfs subvolume that was mounted nowhere, beside one that was. The plan
  names those losses in notes or questions of their own.
- **What you do by hand before the boot stage.** The step takes a filesystem that was mounted
  nowhere at the dump for an empty one. If you put that Debian back into it yourself, or
  kept it because you didn't let load make that filesystem, the file is replaced all the
  same. Copy it back from the backup, or run that Debian's `grub-install`.
- **Only `EFI/debian` on the ESP that `grub-install` writes to is corrected**, never one on a
  second ESP.

How it goes with the question about an only copy (`only_copy`, only-copy-rule.md):

- In a restore onto the source's own disk, load refuses the whole plan before it erases
  a Debian that no backup has. It never keeps or skips that filesystem alone. With
  `--accept-empty` it makes it empty, and then the step corrects the file. The exception is
  a LUKS container that was closed at the dump, on an LVM volume or an array: load makes
  nothing there, so the container can stay whole, and the file stays with a warning.
- On a disk left out with `--leave-out-disk`, where load takes that, the Debian stays, and so
  does the file.

What load promises:

- Nothing else in `EFI/debian` is touched, and nothing is made there.
- The new file is made in `EFI/MX` and renamed over the old one. A run that is killed leaves
  the old file or the new one. Running the boot stage again gives the same result, and
  removes what was left half written.
- A lone MX or antiX, and every other system, gets no such step.
- `--reformat`, `--removable` and `--no-nvram` change nothing about it. Load has no
  `--new-uuids` yet; when it does, a restored Debian's new UUID must count as restored.

**If you restore that Debian later**, run its own `grub-install` again: until then a GRUB that
reads `EFI/debian/grub.cfg` starts MX.

**`EFI/MX/grub.cfg` is always there when it is needed.** The restored system's
`grub-install` writes it on each restore, together with the signed GRUB, and with the
UUID of the restored `/boot`. That is the same with `--reformat`, because `grub-install`
runs after the files are back. In the runs on 2026-12-28, `grub-install --bootloader-id=MX`
(`antiX`) wrote every file in its own directory again with the same bytes, `grub.cfg`
too. An unsigned GRUB (without Debian's `grub-efi-amd64-signed`) gets no `grub.cfg`, and
needs none: the place of its menu is built in.

### The comparison (HoltTest1)

Runs of 2026-12-27 to 2026-12-29 on Chopin, with the guests mx254luks and an antiX 26.1 on
UEFI. "Before" is 9164fc804. "After" is 49c754716, the final code, for every setup below.
Debian on the ESP was its real loader files, not a whole Debian.

In every run "after", the system's own directory (`EFI/MX` or `EFI/antiX`) was written again
with the same bytes, `EFI/BOOT` was unchanged and no temporary file was left. Outside the ESP
only the initrds (dates, random names) and load's log differed in content.

**A: the system's own fallback, no boot entry (MX and antiX). B: Debian's entry first, Debian's
fallback (MX and antiX).** The same result in both:

| | Before | After |
|---|---|---|
| Debian's shim, GRUB, MokManager, `fbx64.efi` | overwritten | unchanged |
| `EFI/debian/BOOTX64.CSV` | MX: overwritten; antiX: written again, same bytes | unchanged |
| `EFI/debian/grub.cfg` | written again, same bytes | unchanged |
| Own entry and fallback (in B, Debian's entry too) | start | start |

**C: `EFI/debian/grub.cfg` names a filesystem that isn't there (MX and antiX). E: it names a
Debian's filesystem on the same disk, not mounted at the dump, which load makes again empty
(MX only).** The same result in both:

| | Before | After |
|---|---|---|
| `EFI/debian/grub.cfg` | unchanged, leads to nothing that starts | has the content of the system's own `grub.cfg`; load warns |
| The rest of `EFI/debian` | unchanged | unchanged |
| Own entry | starts | starts |
| Fallback | stops at `grub>` | starts |

**D: it names a system on another disk that stays in the machine (MX only).** Before and after:
all of `EFI/debian` unchanged, the own entry starts MX, the fallback starts the other disk's
system.

**Services on antiX:** after some restores avahi-daemon, bluetooth or connman was down. The
fix isn't the cause. runit starts all services at once, and these three give up until the
next boot if dbus isn't up yet (`sv start dbus && sv check dbus || exit 170`). Starts with one
of them down: the source 10 of 114, restored before the fix 15 of 142, after it 20 of 151.

- For bluetooth the console showed the error. For the other two the cause is inferred from
  the same line in their scripts: their messages go to a log that HoltTest1 doesn't keep.
- HoltTest1's own readings had it on 5 of 8 disks "after", 1 of 5 "before" and 0 of 13
  sources. The counted starts never came near that rate, and that isn't explained.

**Not run:** D and E on antiX, Secure Boot on, a
real PC, and a whole Debian starting afterwards. The full records of the first "before" runs
were deleted on 2026-12-28; their logs, hashes and start results were kept for this table.

### A Debian in a closed LUKS container (2026-12-29)

In guests on Chopin, with b90740dcb. The container was closed at the dump and held a menu and
marker files, not a whole Debian. `EFI/debian/grub.cfg` was written by hand in
`grub-install`'s form. The own entry started MX or antiX in every row.

| The container | Restored onto | Systems | Container afterwards | `EFI/debian/grub.cfg` | Fallback |
|---|---|---|---|---|---|
| on a partition | a new disk | MX, antiX | not there | corrected | starts MX or antiX |
| the same, before the fix (62cababf2) | a new disk | MX, antiX | not there | unchanged | stops at `grub>` |
| on a partition | the source's own disk | MX, antiX | header gone | corrected | starts MX or antiX |
| on a partition, `--luks2-metadata-size 4m` | the source's own disk | MX | both headers gone | corrected | starts MX |
| on an LVM volume at the front of its group | the source's own disk | MX, antiX | header gone | corrected | starts MX or antiX |
| on an LVM volume behind 128 MiB of swap | the source's own disk | MX; antiX with the group active | whole, same sha256 | stays, warning | asks for the passphrase, then shows that Debian's menu |
| the same, but the group inactive at the dump (before the fix below) | the source's own disk | antiX | bytes whole, group not made | corrected | starts antiX |
| on a second disk that stays | a new disk | MX | untouched | stays | asks for the passphrase, then shows that Debian's menu |

- **Where the volume lies decides.** Load erases a partition's first 4 MiB, and LVM's data
  starts at 1 MiB. A volume at the front loses its header; one further back survives.
- **The second header of a container with a 4 MiB metadata area** is wiped too, by
  `sfdisk --wipe-partitions always` in the partition stage.
- Load first refused each restore onto the source's own disk, because it could erase an only
  copy. `--accept-empty` let it go on.

Two faults of load were seen, not of this step. Both were fixed on 2027-01-01, tested in unit
tests and not yet in a guest. The table shows the runs before the fix. That day
main without the fix (3e9e7d2d8) was run again in guests, with MX, antiX, Alpine and Ubuntu, to
see exactly what each fault does. The record is `after-2027/BEFORE.md`, beside the logs below.

- **Exit 1 after a complete restore**, if a container on a partition was closed at the dump:
  "close ran, but the disks don't show it done: not done (not made: ...)". The system starts.
  62cababf2 does the same, and so did 3e9e7d2d8, with `--through close` and stage by stage. The
  same exit 1 came, in those guests, with each of these on a partition:
  - a member of an array that was stopped at the dump;
  - a physical volume of no volume group;
  - an old member that had been removed from a running array;
  - a volume group with no volumes, but only with `--through close` (next point).

  Now load ends with exit 0 and says which of the first three, or which container, isn't there
  and why ([layload.md](layload.md), "close").
- **A volume group whose volumes were all inactive at the dump isn't made by `--through
  close`.** The plan said that its volumes come back without content; load skipped `assemble` as
  "nothing to do already", ran no `vgcfgrestore` and ended with exit 1. The same goes for a group
  with no volumes. It was so only if `assemble` had nothing else to make:
  - Stage by stage (`--only assemble`), the same bko-holt made the group and its volumes, and
    every stage ended with exit 0.
  - If the group was inside an open LUKS container, `--through close` made both, with exit 0.
    The container was something else to make, so `assemble` ran.

  The cause: `--through` skips a stage that status calls "nothing to do", and status looked only
  at what the dump showed as open or active. `--only` doesn't ask status. Now status counts
  such a group too, so both ways make it, and the restore ends with exit 0. A group that LVM can't make or activate is refused before
  anything is written ([layload.md](layload.md), "assemble"), and the dump warns of it. If the
  source is gone, `--leave-out-vg` restores everything but that group; the
  rescue stick's menus offer that too, with the next images.

Not run: a container on an array, a wrong passphrase, the last row and the 4 MiB one on
antiX. The logs are on Bigfoot, `~/backotter-work/mx-shared-esp-records/closed-luks`.

### Checked without a machine

2026-12-28. The same inputs were planned by the code before the fix and with it, and
the commands and the notes compared.

| Inputs | Number | Commands differ | Only notes differ |
|---|---|---|---|
| All unit tests that make a plan | 21,159 | 10 | 11 |
| The golden plans (`golden_plans`) | 141 | 0 | 0 |
| Made-up ESPs: a lone MX or antiX | 3,276 | 0 | 0 |
| Made-up ESPs: VitruvianOS | 23,868 | 0 | 0 |
| Made-up ESPs: Debian and five other systems | 167,076 | 0 | 0 |
| Made-up ESPs: MX or antiX beside another system | 68,328 | 17,736 | 16,806 |

- The 21 that differ in the unit tests are all from this fix's own tests.
- The made-up ESPs vary the directories, the fallback, the boot entries with their order,
  the entry that started the source, `EFI/debian/grub.cfg` and the options.
- Where the directory stays the same and the commands differ, the source's own boot
  entry now goes first, because Debian's menu isn't in the backup.
- A few unit test inputs have random values and couldn't be paired: 5 before the fix, 12
  with it, none of them of MX or antiX. The rest that have no pair (836) are from this
  fix's own tests, which stop early on the old code.

Of the 11 new tests, 7 fail with the old planning, and one because the old dump has no
`os.distrib_id`. The other 3 say what must not change (a lone MX, a real Debian beside
MX, `EFI/mine`); each fails when that part of the fix is broken on purpose.

After a review the notes and WARNINGs were corrected (commit after 75a17bcd0) and compared
again, with the made-up ESPs plus ones where MX's, antiX's or Debian's directory has a
GRUB and no shim: 334,620 plans. The commands differ in none. The notes differ in 8,192,
all of MX or antiX beside another system.

Then the WARNING on `EFI/debian/grub.cfg` was corrected (above) and the same number of
plans compared again, now with `BOOTX64.CSV` and, in half of them, `fbx64.efi`. The
commands differ in none. The notes differ in 4,087, all of MX or antiX beside another
system.

Then load got the step that corrects `EFI/debian/grub.cfg`. The same number of plans was
compared with 3d865ad12:

| Plans | Number | With the new step | Any other command differs | Notes differ |
|---|---|---|---|---|
| MX beside another system | 58,266 | 22,644 | 0 | 7,568 |
| antiX beside another system | 28,665 | 7,242 | 0 | 2,414 |
| A lone MX or antiX | 4,329 | 0 | 0 | 0 |
| VitruvianOS, Debian and five other systems | 243,360 | 0 | 0 | 0 |

- MX's and antiX's plans without the step write GRUB to another directory, or the dump
  lists no loader in `EFI/MX` (`EFI/antiX`).
- 1,198 plans lose a WARNING, because load now corrects the file. None gets a new one.
- The step's script ran in the unit tests as a real shell script on a scratch folder, with
  a made-up `blkid`: each case in the tables above, and runs killed before, during and after
  the write. Since then it has run in guests (the comparison above).

After a second review the step's script got stricter (arrays, volume groups, the source's
old disk, open LUKS containers), and the plan's note longer. The same plans were compared
with 63b019f13. The step is in the same plans, with the same arguments. No other command
differs. The notes differ in 9,962 plans (7,548 of MX, 2,414 of antiX, all beside another
system), by the longer note. Four unit tests fail with the script and note from before.

Then `main` was merged (11989e42c, with the refusals for an only copy), and `main` was
compared with the merged branch:

| Plans | Number | With the step | Commands differ |
|---|---|---|---|
| MX beside another system | 58,266 | 22,644 | 22,724 |
| antiX beside another system | 28,665 | 7,242 | 7,268 |
| A lone MX or antiX | 4,329 | 0 | 0 |
| VitruvianOS, Debian and five other systems | 243,360 | 0 | 0 |

- The step is in as many plans as before the merge. The last two rows' notes don't differ
  either.
- Of the plans that the unit tests make, 16,338 could be paired. None differs. The
  new MX tests' own plans have no pair in `main`.
- One rule of the step changed: a LUKS container that was closed when the dump was made, and
  that is still there after the restore, now holds the file back. Before, the step took it
  for an empty one. No made-up ESP has such a container; a unit test does.

### Known limits

- MX's own GRUB in `EFI/debian` (above) isn't renewed. With `--reformat` the restored
  system can stop in grub rescue until its entry for `EFI/MX` is put first. The plan has
  a WARNING.
- If MX's loader is only on a second ESP, GRUB still goes to `/boot/efi`, over the one in
  `EFI/debian` there. The plan has a WARNING.
- A real Debian beside an MX, with a `GRUB_DISTRIBUTOR` of its user's own, always gets the
  "may be MX" WARNING. Dumping again doesn't clear it: Debian has no `/etc/lsb-release`, so
  a new dump says no more than an older one. Its commands are right.
- An antiX or MX that starts from a directory that a plain `grub-install` made
  (`EFI/antix-26.1`) keeps it, as one of the user's own.
- A leftover boot entry whose loader is on no ESP is still followed on an ESP that
  isn't shared, as before.
- If a boot entry names `EFI/MX` but the dump lists no loader there, GRUB goes there, as
  before, and `EFI/debian/grub.cfg` stays as the backup has it.
- If the ESP wasn't mounted when the dump was made, the dump has no list of its files,
  and load does what it did before.
- antiX on UEFI has run here only in a guest that a script installed, not antiX's own
  installer. Its rules are from the installer's source, the unit tests and that guest.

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
byte. (They were read from a copy of the drive's image with `debugfs`.) The harness
stopped at the failure, before step (f), the restored system's boot without
the drive. The run's files are `chopin:/bkoscratch/mx-wt/fail1` (its WORK_DIR,
moved there) and `/bkoscratch/mx-wt/rehearse/bs1.fail1`.

### The second half again (2026-12-24, chopin)

**PASS**, 38 checks, on the first run's installed disk, with the fixed scripts
(`/bkoscratch/mx-wt/bs1.log`).

- bs1-verify: "the boot finished (system state: sysv-rc-finished)". "No unit
  fails that didn't before the backup" is `n/a`, as said under "BackShot1".
- 285,358 files compared, 0 missing, 3 added, 375 changed, none unexpected.
  The strict comparison before the first boot and the layout comparison found
  no differences.
- With the drive, its key opened both volumes on the source and on the
  restored system. Without it, both systems asked, and both volumes opened by
  the typed passphrase (steps (c) and (f)).

The first half hasn't run again since its own check that rc has ended was
repaired. make-mx.sh runs that half once more, on another disk.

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
backing file, so it is still as the first half left it), as it ran again on
2026-12-24. The first rehearsal's WORK_DIR is in `fail1`, and its second
half's directory was moved aside, not deleted:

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

## HoltTest: the private guest mx254luks

`testvm/make-mx.sh` builds a guest of MX 25.4 with this layout for HoltTest1.
It is private: not registered (`classes.json`, `rebuild-one.sh`) and not
published. The farm's own `mx25` is MX 25.3 on a BIOS disk without LUKS.
**Built on chopin on 2026-12-25, at the first try:** the install took 345 s,
every check is `ok`, and the disk is 8.2 GiB (`/bkoscratch/mx-wt/vms/mx254luks`).
HoltTest1's result: "Run mxl2".

The guest is installed by the rehearsal's first half (`MX_GUEST=mx254luks`,
set only by make-mx.sh): the rescue boot with its refusals and checks, then
the first boot with its checks. In bs1-adopt's place the first boot runs the
farm's setup. Then the guest boots once alone, as `vm-run-options` says, and
is checked.

### Where it differs from the A100's install

- **The disk:** virtio (`vda`), the farm's bus, and 64 GiB. The usual 32 GiB
  is too small: / gets 27 %, and the script wants 16384 MiB for it, MX's
  minimum. 61 GiB is the least that gives that. Of 64 GiB / gets 17349 MiB and
  /home 46905.
- **crypttab is the A100's to the byte.** QEMU's virtio disk calls itself
  rotational, and there minstall leaves out `no-read-workqueue` and
  `no-write-workqueue`. The rescue is told that the disk isn't rotational
  before the bootstrap runs.
- **Plymouth doesn't ask.** `GRUB_CMDLINE_LINUX_DEFAULT` keeps `quiet splash`
  and gets `console=tty0 console=ttyS0,115200n8 plymouth.enable=0` after it.
  Otherwise Plymouth asks on the screen, where nothing on the farm looks. With
  it, cryptroot asks on the serial port, in decrypt_keyctl's own words:
  `Caching passphrase for luks-UUID: `. No package changes, and Plymouth stays
  in the initramfs. The same three words are in `kubuntu2604`, `tuxedo` and
  `linuxlite`. So HoltTest doesn't cover Plymouth's prompt; the rehearsal did,
  and the A100 will.
- **A login on the serial port:** a `getty` on ttyS0 in `/etc/inittab`, since
  sysvinit starts none by itself. `mx25` has the same line.
- **Passwords:** root and `tester` get one, in `root-password`.
- Secure Boot's firmware is only under the rescue boot. The guest's own boots
  use `OVMF_CODE_4M.fd`, as `vm-run --no-secure-boot` does, on the variable
  store with the installer's entry.

sysvinit, both `keyscript=decrypt_keyctl` lines, LightDM, ufw, the swap file
and zram stay as installed.

### console-boot.py and the prompt

console-boot.py didn't know those words, so ht1.sh would have waited at the
prompt until its time was up, on the source and on the restored disk. It knows
them now, in a block marked `# t2-only: mx254luks`. That way no registered
guest's cell gets a new key: a plain edit gives 34 cells one, this only
`gate:selftest`. SticTest2 has the file in its plumbing, though, and counts it
whole: once this is on `main`, its canaries are due again, and its other cells
wait for them. If the guest is ever registered, the two marker lines have to
go, and vm-update and compare.py need the words too, in patterns of their own.

There is one prompt per boot. The volume of /home opens with the copy in
root's keyring. If more than 60 s pass before that, sysvinit asks for it too,
on the same port, and console-boot.py answers again.

### Run mxl1 (2026-12-25, chopin)

With `tools-merged/bko-holt` (76092fbf7056). Both boots, the health checks, the
boot state and the comparison of the dumps passed. fsmeta, which compares the
files, had 7 differences, from three causes.

**/home wasn't in it (2 of the 7).** fstab calls /home's volume
`/dev/mapper/luks-UUID`. vm-mount opens each LUKS partition under a name of its
own and didn't look in crypttab, so it left /home out: of the backup, and of
the records of both sides. Only its logs said so. The atime and mtime of `home`
were those of the empty directory under the mount. Without them the run could
have passed with /home untested. Now, for this guest:

- vm-mount finds the volume through the guest's crypttab.
- It fails when any mount of fstab's isn't there. The run then fails at the
  backup or at the verify.
- ht1.sh counts the paths under `home/tester` in both records. None in either
  is a FAIL.

No registered guest is concerned (looked up on 2026-12-25). Those with LUKS
name /home and the like by the file system's UUID (`debian14`), as a logical
volume, or by the volume that / is on, and vm-mount knows all three; or the
second volume is swap (`linuxlite82`). In the 59 other runs kept on chopin that
can be compared, the backup had every mount of the source's dump but one:
MicroOS binds /etc onto itself, so nothing is missing there.

**The ESP was read an hour off (2 of the 7).** At boot sysvinit's `hwclock`
gives MX's kernel the time zone, here Paris. FAT has local times, so load
mounts the ESP with `time_offset=60`, as the source's kernel read it. chopin
reads it as UTC, on both sides. So `EFI/debian` and its `grub.cfg` came out
3600 s newer. Under systemd the kernel's zone stays UTC and nothing shows. Now
vm-mount gets load's option for this guest, from the source's dump, as GNOME
OS's does. BackShot1 backs up the running system, so its comparison was right.

**Three modes, load's own (3 of the 7), accepted for run mxl2.** In
`/boot/grub/x86_64-efi`,
`core.efi`, `grub.efi` and `load.cfg` are 0664 on the source and 0644 on the
restored disk. This is what load really writes: its boot stage runs
grub-install again, under umask 022, and that makes the three anew. The source
has 0664 because the bootstrap sets MX's installer's umask, 0002, which is
probably the live user's (`pam_umask`, `USERGROUPS_ENAB`). 25.3 on the A100,
installed by that installer, had the same three. `grubenv` is 0664 too, but it
comes from the backup and keeps its mode. Now load gives the files the
source's modes back after grub-install (`bko-holt grub-meta`,
docs/design/layload.md, the boot stage's step 6). bs1-manifest expected the
change on any system since commit 062dfadbe of 2026-12-23 (seen with MX 25.3
and Zorin 18), and no longer does; ht1.sh's judge.py never did. **With a
bko-holt that has this, a run should have no `DIFF mode`.** mxl1's hadn't.

vm-mount's and ht1.sh's lines for this are in blocks marked
`# t2-only: mx254luks`, switched on by the guest's name, and re-key no
registered cell. Without the markers, vm-mount's alone would re-key 100 cells
each of HoltTest2 and GuestTest2, and `stic:qubes43`; ht1.sh's 121 of
HoltTest2. If the guest is ever registered, these markers have to go as well.

### Run mxl2 (2026-12-25, chopin): three modes, accepted

With the same `bko-holt` and the two harness fixes. `RESULT FAIL (1)`, and the
one FAIL is `fsmeta: DIFF mode: 3`: `core.efi`, `grub.efi` and `load.cfg` in
`/boot/grub/x86_64-efi`, 0664 on the source and 0644 restored. Everything else
agreed:

- 285,340 paths. None is missing, and the only added ones are load's own log
  and its directory. 342 differences are the boot stage's, by rule.
- /home is in it: all 124 records are the same on both sides.
- The dumps: 0 differences in 961 fields, 23 of them ignored by rule.
- One passphrase prompt at each boot, and the same services down as on the
  source and as in the hand check.
- Peak: 15.8 GiB of RAM disk, 2.6 GiB of memory.

**The user accepted this output on 2026-12-25.** Giving the three files the
source's modes after grub-install is left as a separate change to holt: it
changes restore output, so it needs its own approval and comparison.

### The commands

From Bigfoot, `H` as above. The branch goes to the host first, by the
`git archive` line above. The build, which took 7 minutes and is done:

```
ssh "$H" 'mkdir -p /mnt/bko-ram/mx-wt /bkoscratch/mx-wt/vms && cd ~/backotter-work && WEAR_TAG=mx:guest \
  setsid -f ./cmp-run.sh --reserve 8 10 env TMPDIR=/mnt/bko-ram/mx-wt ~/backotter-work/mx-wt/testvm/make-mx.sh mx254luks \
    /bkoscratch/rebuild-inputs/mx254/MX-25.4_Xfce_x64.iso \
    ~/backotter-work/images/linux/test/backotter-live-linux-dev.20261217.2dd7d12-amd64.img \
    /bkoscratch/mx-wt/vms/mx254luks >/bkoscratch/mx-wt/make-mx.log 2>&1 </dev/null'
```

It is over when `make-mx.log` ends with `Done:` or a `make-mx:` line. After a
failure, `vms/mx254luks/failed-TIME/` has the logs and screens. To build
again, move the directory aside.

HoltTest1, about 7 minutes. ht1.sh reads a guest only from
`~/backotter-work/vms/GUEST/`, so a link is enough:

```
ssh "$H" 'test -e ~/backotter-work/vms/mx254luks || ln -sn /bkoscratch/mx-wt/vms/mx254luks ~/backotter-work/vms/mx254luks
  cd ~/backotter-work && WEAR_TAG=ht1:mxl2:mx254luks HT_PORT=2698 HT_NO_T2_ROW=1 HT_HOLT=/bkoscratch/mx-wt/tools-merged/bko-holt \
    setsid -f ./cmp-run.sh --reserve 18 4 sudo -E ~/backotter-work/mx-wt/testvm/holttest1d/ht1.sh mx254luks mxl2 \
    >/bkoscratch/mx-wt/ht1-mxl2.log 2>&1 </dev/null'
ssh "$H" 'grep -E "^FAIL|home/tester|^RESULT" /bkoscratch/holttest1d/mxl2/mx254luks/report.txt'
```

- **8 10 for the build**, as for the rehearsal: the stick's copy and the drive
  with the ISO in TMPDIR, about 5 GB, and an 8 GiB guest. The disk is in
  WORK_DIR, on the SSD.
- **18 4 for HoltTest1** comes from mxl1: 15.4 GiB of RAM disk and 2.6 GiB of
  memory at the peak. 1.10 x 15.4 + 0.25, rounded up, is 18. /home's own files
  add next to nothing (5 MiB on the A100 with 25.3).
- `HT_NO_T2_ROW=1`: no row in the host's Test2 ledger, since no cell has this
  guest.
- `HT_PORT` is a free by-hand port. 2690 to 2697 are in other documents.
- `HT_HOLT` is this branch's `bko-holt`, built after `origin/main` was merged;
  the promoted one is of 17 December.

### What to read after a run

- `report.txt`: the line with `home/tester` has the number of paths in both
  records. 25.3 on the A100 had 343 under /home.
- `logs/backup-mount.log` and `logs/verify-mount.log`: four mounts, no
  `skipping`.
- `logs/fsjudge.txt` with its `boot stage` lines: update-grub
  and grub-install rewrite /boot/grub, and the initramfs is remade.
- `logs/judge.txt`: the key slots' argon2 cost, and crypttab with
  `keyscript=decrypt_keyctl` for both volumes.
- `logs/source-serial.log` and `logs/restored-serial.log`: `Caching passphrase
  for` once in each, for /'s volume, and a login prompt.
- Both boots came through `\EFI\MX\shimx64.efi`, from the guest's own store.
- `logs/source-bootstate.txt` against the `down` lines in the guest's
  `check-boot.txt`, then `logs/restored-bootstate.txt`. This one matters. See
  below. In mxl1 all three had the same 15.

Remove the link when done. The records stay in
`/bkoscratch/holttest1d/RUN/mx254luks/`. Keep mxl1's.

**A blind spot in ht1.sh, on MX only.** ht1.sh asks each init script for its
status once `rc` is done. It looks for a process named `/etc/init.d/rc`, which
MX never has (see "When the boot is over"), so it doesn't wait. Two equal
rounds 10 s apart make up for most of that. But if the source is asked too
early, a service counts as down there, and the same service down on the
restored disk is no difference. `testvm/compare/boot-state.sh` has the same
test, so `mx25` is concerned as well. It isn't fixed here: ht1.sh would give
121 cells a new key, and boot-state.sh 103. make-mx.sh lists the scripts that
are down after `rc` has really ended, to compare with by hand.

ht1.sh's other uses of `systemctl` don't matter for this guest. It powers
guests off with `poweroff`, and a plain run never calls its
`systemctl reboot`. judge.py has no rule about the init.

## Real run on the A100: PASS (2026-12-25)

The user approved the restore output and the erasing of S7XMNF0Y787118 for
this run. Driven from Bigfoot, from `testvm/realworld` of `os/mx` at
561c8b098, `TMPDIR` in `~/backotter-work/mx-a100/tmp`. Logs:
`~/backotter-work/mx-a100/`; the run's record:
`~/backotter-work/backshot1-runs/S7XMNF0Y787118/debian-13-20261225-091458`.
Tools: the `bko-holt` of mxl2 (76092fbf7056) and rustic 0.12.0+backotter.8
(7098bc27ea65).

1. Before: the disk held the finished Lubuntu test and nothing else, and
   nobody used the machine. `stage`, `drive-check`, `to-stick`.
2. The install, 16 minutes with the copy of the ISO:

   ```
   backshot1 --on a100 bootstrap bs-mx mx-bootstrap.sh --erase-serial S7XMNF0Y787118 \
       --input chopin:/bkoscratch/rebuild-inputs/mx254/MX-25.4_Xfce_x64.iso \
       --ok BKO-MX-INSTALL-OK --limit 90 -- \
       '{SERIAL}' '{INPUT:MX-25.4_Xfce_x64.iso}' '{KEYS}' '{HOST}'
   ```

3. `reboot`. The passphrase was typed once, at the A100. MX came up through
   its own entry, "MX Linux" (`EFI/MX/shimx64.efi`), with /, /home, the swap
   file and zram, and LightDM.
4. `stage`, `adopt`, `restart` with nothing typed: `UNLOCK=drive` for both
   volumes. `hold on`, `preflight`: OK.
5. `phase1 --detach`: PHASE 1 OK, all of the backup's data read back.
6. `cycle debian-13-20261225-091458 1 --erase-serial S7XMNF0Y787118 --hold`:
   PASS in 8 minutes. Before the first boot, the strict comparison of the
   files and the comparison of the layouts had no differences. After it,
   285,372 files: missing 0, added 4, changed 375, xattrs 0, none unexpected.
   The three GRUB modes are the "expected" ones here too. Both volumes were
   opened by the drive. 51 firmware entries before and after.
7. `xcheck ... --half R luks-uuid`: PASS, both volumes.

Not checked: whether a service fails that didn't before the backup, `n/a`
under sysvinit. Not run: a second round with load's own wipe
(`--load-wipes`, bs1-all's half B), since the approval was for one round.

The A100 is left on the restored MX, adopted, hold on.

## Unverified assumptions

1. The A100's NVMe reports a discard granularity, so crypttab gets `discard`.
   It did for 25.3, and QEMU's does.
2. The installer's own `minstall` 26.11 does what the source at `4eaded38`
   does in every step. Only three values were checked in the binary.
3. en_US gives the 12-hour clock: Qt's en_US `timeFormat()` starts with "h".
4. The A100 shows the rescue between 12.25 and 20.25 GiB of RAM, so the swap
   file is 4096 MiB. 25.3's was.

Shown by the guest (2026-12-25), at its check boot and at both boots of mxl1:

- The passphrase is asked for once a boot. `cryptdisks-early` opens /home's
  volume within the 60 s that decrypt_keyctl keeps it.
- `plymouth.enable=0` sends the prompt to ttyS0, in decrypt_keyctl's words.

Shown by the rehearsal (2026-12-24):

- grub-install, update-initramfs and `mx-dkms-newkey` work in a chroot on the
  rescue's kernel.
- Plymouth's prompt takes the passphrase typed through QEMU's monitor.
- Without the drive, /home's prompt follows root's, because BackShot1's
  keyscript keeps no copy. bs1-qemu.py's typing covers both.
- The target's `apt-get --no-download` installs openssh-server from what the
  live root's apt fetched.
- sysvinit starts ufw, with the script's rule, at the first boot.
- The rescue's kernel mounts the ESP with `iocharset=ascii`, at the install
  and at the restore.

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
