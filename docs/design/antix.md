# antiX 26.1 on the Thinkpad (BackShot1, legacy BIOS)

2026-12-12. `testvm/realworld/antix-bootstrap.sh` installs antiX 26.1
(x64-full, "Stephen Kapos", 28 September 2026) on the A100 from the rescue
stick. It lays out the disk the way antiX's own installer, minstall
(gazelle-installer 26.09.21, the ISO's `antix-installer` package), does on a
legacy-BIOS machine when a person lays out root and swap by hand. antiX is
BackShot1's first legacy-BIOS source: an MBR (dos) disk, GRUB for i386-pc in
the MBR and the gap after it, ext4 / and a swap partition, no LUKS, IceWM,
runit as PID 1 and no systemd. `antix-bootstrap-qemu.sh` rehearses the install,
the boot and BackShot1's adopt under SeaBIOS. Unit tests are in
`testvm/test2/tests/test_antix_bootstrap.py`; bko-holt's scenario is
`holt/src/scenarios/antix.rs`.

This is an OS branch (`os/antix`, docs/os-branches.md). Gate state: the design
doc and the rehearsal script are written; the rehearsal hasn't run.

## Sources

- **ISO:** `antiX-26.1_x64-full.iso` from SourceForge, project antix-linux,
  `Final/antiX-26.1/`
  (https://sourceforge.net/projects/antix-linux/files/Final/antiX-26.1/).
  sha256 `293381af0b7c48399abe015da8f67d41fd34372b73c4aafcf53747fbaed22371`,
  pinned in the script. Its `.sig` verifies with key `A80582E000067FDD`
  (fingerprint `30AA418A0C723D937B50A986A80582E000067FDD`, fetched from
  keys.openpgp.org). Both the sum and the signature were checked on
  2026-12-11. There was never a final antiX 25: 26.1 follows 23.x. The ISO
  is at `chopin:/bkoscratch/rebuild-inputs/antix26/antiX-26.1_x64-full.iso`.
- **The ISO's contents**, read on Chopin with `xorriso -osirrox on`,
  `unsquashfs -l`/`-cat` and `unmkinitramfs` (2026-12-11):
  - `/version`: `antiX-26.1_x64-full Stephen Kapos 28 September 2026`, also
    the root's `/etc/antix-version`. The script checks both.
  - `/antiX/linuxfs`: the root, a squashfs of about 6.9 GB uncompressed
    (`linuxfs.info`'s UncompressedSizeKB 6924150), Debian 13.7 underneath.
  - `/usr/lib/os-release` is Debian's own: `ID=debian`, `VERSION_ID="13"`,
    `PRETTY_NAME="Debian GNU/Linux 13 (trixie)"`. antiX names itself only in
    `/etc/lsb-release` (`DISTRIB_ID=antiX`, `DISTRIB_RELEASE=26.1`) and
    `/etc/antix-version`.
  - Two kernels, both with `/boot/{vmlinuz,initrd.img,config,System.map}-K`:
    5.10.256-antix.1-amd64-smp ("Legacy", the ISO's `vmlinuz`) and
    6.6.139-antix.1-amd64-smp ("Modern", `vmlinuz1`). Both have
    `CONFIG_EXT4_FS=m`, `CONFIG_BLK_DEV_NVME=y` and no `CONFIG_CMDLINE`.
    initramfs-tools 0.148.4 with `MODULES=most`.
  - `/usr/sbin/init` is a link to `/lib/runit/runit-init`
    (runit-init-antix). init-diversity is installed (`/usr/lib/init-diversity`),
    so `/etc/default/grub` makes `GRUB_DEFAULT=saved`, `GRUB_SAVEDEFAULT=true`
    and `GRUB_DISABLE_SUBMENU=y`. Its `GRUB_CMDLINE_LINUX_DEFAULT` is
    `"quiet selinux=0"`, `GRUB_DISABLE_OS_PROBER=false`, and
    `GRUB_DISTRIBUTOR` comes from lsb-release's PRETTY_NAME
    ("antiX-26.1 Stephen Kapos").
    The file starts with Debian's `GRUB_DEFAULT=0`. Its "init-diversity
    default conditions" block comes later: an
    `if [ -e /usr/lib/init-diversity ] || [ -e /lib/init-diversity ]` whose
    tab-indented lines set the three values above. A second block,
    `if [ -e /etc/init-diversity/grub_hide_cmdline_inits ]`, sets them back
    to 0, false and n, but the squashfs has no such file. So a grep for
    `^GRUB_` sees only `GRUB_DEFAULT=0`. `/etc/default/grub.d` is empty. The
    rehearsal's installed `/etc/default/grub` is the squashfs's byte for
    byte (same md5): bootman's only edit is the `GRUB_CMDLINE_LINUX_DEFAULT`
    sed (bootman.cpp:416), and nothing in bootman.cpp sets GRUB_DEFAULT or
    writes grubenv. The squashfs's `/etc/grub.d/00_header` (lines 39 and
    74) indents the default line: grub.cfg says
    `   set default="${saved_entry}"`, with three spaces. Each menu entry
    calls `savedefault`, so GRUB writes `saved_entry=` with the entry's id
    (`gnulinux-K-advanced-ROOTUUID`) into `/boot/grub/grubenv` at boot.
    The menu titles are `antiX-26.1 Stephen Kapos, K`, plus a
    `(sysvinit)`, `(s6-rc)`, `(s6-66)`, `(dinit)` or `(recovery mode)`
    entry for each kernel.
  - runit's services are in `/etc/sv`; `/etc/service` is runsvdir's
    directory (a link to `/etc/runit/runsvdir/current`, which links to
    `default`). `default` already has ssh, dbus, connman, dhcpcd, slimski,
    udevd and the gettys, but not avahi-daemon.
    `/etc/runit/no.emulate.sysv` is there, so rc2.d's scripts don't run.
  - openssh-server 1:10.3p1-1~bpo13+1.0nosystemd1 is installed. Its
    `/etc/sv/ssh/run` makes `/run/sshd`, runs `ssh-keygen -A` and
    `sshd -t`, then `sshd -D -e`. sshd_config includes `sshd_config.d/*.conf`
    and has `UsePAM yes`. The squashfs ships host keys of its own, and
    minstall keeps them; the script replaces them with the fixed key.
  - The live user is `demo` (uid 1000; groups lp, dialout, cdrom, floppy,
    sudo, audio, dip, video, plugdev, users, netdev, scanner, lpadmin). Both
    `demo` and `root` have password hashes. `/home` is empty. The host name is
    `antix1`. `/etc/hosts` is a 3 MB ad-block list that starts with
    `127.0.0.1 localhost` and `127.0.0.1 antix1` and has no 127.0.1.1 line.
    `/etc/slimski.local.conf` logs `demo` in automatically.
- **The installer:** gazelle-installer's source at commit `f945ad61a1`
  (2026-09-21, the day of 26.09.21; github.com/gazelle-installer/gazelle-installer
  has no tag for it). The files are `minstall.cpp`, `partman.cpp`,
  `base.cpp`, `oobe.cpp`, `bootman.cpp`, `swapman.cpp`, `autopart.cpp` and
  `meinstall.ui`. The ISO's `/etc/gazelle-installer-data/installer.conf`
  supplies antiX's settings: ShortName antiX, Version 26, LiveToInstalledScript
  `/usr/sbin/live-to-installed`, PopulateMediaMountPoints false,
  RootAccountDefault false, and no services to toggle. The ISO's
  `/usr/sbin/live-to-installed` and the initrd's `/live/bin/non-live-cmdline`
  were read too.
- **cli-installer** (cli-installer-antix 5.9, `/usr/local/bin/cli-installer`)
  was read as a second witness. It differs from minstall: the person runs
  cfdisk; it writes fstab by device name with `defaults,relatime` and
  converts it with `dev2uuid_fstab`; it runs grub-install inside the chroot;
  it runs `userdel demo` and `adduser`; and it runs `dpkg -r live-init-antix`.
  The script follows minstall, which is the installer the desktop's
  "Install" icon starts.

## The installer's layout

minstall's `processNextPhase` (minstall.cpp:762) runs these steps in order:
`partman->prepStorage`, `base->install`, `oobe->process`, `saveConfig`,
`swapman->install`, `bootman->install`, then the cleanup. On a BIOS machine, for
a drive under 2 TB with at most four partitions, partman's default table is
DOS. The person's custom layout is root, then swap. (The automatic "use the
whole disk" layout on BIOS is root alone, with a swap *file*.) With a swap
partition, swapman's swap-file and zram boxes start unchecked, so swapman
does nothing.

| Partition | Start | Size | Type | Format | Label | Mounted at |
|---|---|---|---|---|---|---|
| p1, bootable | 1 MiB | the rest less the swap and partman's 2 MiB safety | 0x83 | ext4: `mkfs.ext4 -F`, then `tune2fs -c0 -C0 -i1m` | `rootantiX26` | `/`, `noatime,lazytime` |
| p2 | after p1 | 3072 MiB | 0x83 (parted's; minstall sets types only for an existing layout) | `mkswap -q -L swapantiX` | `swapantiX` | swap, `discard=once` (`defaults` where the disk can't discard) |

On the A100's PM9C1a (512110190592 bytes), p1 runs from 1 MiB to
485313 MiB and p2 from there to 488385 MiB. 3 GiB is SwapMan's
recommendation for 8 GiB of RAM: `round(sqrt(RAM in GiB))` GiB
(swapman.cpp:207). The labels come from partman's volSpecs: "root" plus
ShortName plus Version, and "swap" plus ShortName.

`/etc/fstab` as makeFstab (partman.cpp:1564) writes it, its mounts sorted by
mount point:

```
# Pluggable devices are handled by uDev, they are not in fstab
UUID=<p1> / ext4 noatime,lazytime 1 1
UUID=<p2> swap swap discard=once 0 0
```

`/etc/crypttab` is empty: crypto.makeCrypttab truncates it when nothing is
encrypted. GRUB's boot.img goes in the MBR and core.img in the gap after it
(p1 starts at 1 MiB). The grub-pc debconf answer `grub-pc/install_devices`
names the disk by its first udev link.

## How the script replays the installer

The tools are the ISO's own. The script mounts `/antiX/linuxfs` under a tmpfs
overlay and chroots into it, just as the live session runs them. The
squashfs is also bound at `/live/aufs` and `/live/linux`, where antiX's live
init puts them, so the installer's own paths work unchanged. The target is
mounted at `/mnt/antiX` inside that live root.

1. **Blanking and the table** (partman.cpp:1336-1423, `preparePartitions`):
   - `blkdiscard -fv -l LEN DISK` and `blkdiscard -fv -o OFFSET DISK` blank
     the first and last 4 MiB, rounded to the larger of the discard
     granularity and the physical sector. Where the disk can't discard,
     `-fvz`; if the first discard fails, both retry with `-fvz`.
   - `parted -s DISK mklabel msdos`.
   - `parted -s --align optimal DISK mkpart primary S MiB E MiB` for each
     partition, from 1 MiB.
   - `parted -s DISK set 1 boot on`, then `partx -u DISK`.
2. **File systems** (partman.cpp:1427-1492, `formatPartitions`):
   - `mkfs.ext4 -F p1 -L rootantiX26`, then `tune2fs -c0 -C0 -i1m p1`.
   - `mkswap -q p2 -L swapantiX`.
3. **Mount** (partman.cpp:1640-1672): the options are fstab's plus
   `noinit_itable,async,noiversion`, so
   `mount -o noatime,lazytime,noinit_itable,async,noiversion p1 /mnt/antiX`.
4. **copyLinux** (base.cpp:63-88 and 400-418):
   - `cp -av /live/aufs/boot` and the rootSources that exist, in base.cpp's
     order: bin, dev, etc, lib, media, mnt, root, sbin, usr, var,
     initrd.img, vmlinuz, libx32, lib64, opt, then home.
   - So `/lib32` (a link to usr/lib32) and `/srv` aren't copied, as with
     minstall.
   - It makes `/opt` 0755 and `/tmp` 01777.
5. **live-to-installed** (base.cpp:290; the ISO's
   `/usr/sbin/live-to-installed /mnt/antiX`). The script itself runs, from
   the live user's home. It:
   - deletes the installer lines from the window managers' menus and
     startup files;
   - removes the live udev rules;
   - copies `rc.local.install` to `/etc/rc.local` and antiX's issue;
   - copies `/etc/init.d/debian/init.d`;
   - removes the installer and remaster .desktop files;
   - edits pam.d/login and slimski.local.conf;
   - clears run, tmp, var/tmp and var/log;
   - copies `66-first-run` to `/etc/66/rc.local`.
6. **installTabs** (partman.cpp:1283): the fstab and crypttab above.
7. **The chroot** (base.cpp:292-298):
   - `mount --rbind --make-rslave` of /dev and /sys, `--rbind /proc`;
   - a tmpfs at /run (`size=100m,nodev,mode=755`);
   - `--rbind /run/udev`.
8. **The rest of Base::install** (base.cpp:300-350):
   - desktop-menu would run if present (it isn't).
   - `rm -rf /mnt/antiX/home/demo`.
   - In the chroot: `rm -f /var/lib/dbus/machine-id /etc/machine-id`,
     `dbus-uuidgen --ensure=/etc/machine-id` and `dbus-uuidgen --ensure`.
   - The VirtualBox rc-link moves.
   - `rmdir --ignore-fail-on-non-empty` on `/media/sd*`.
9. **oobe: setComputerName** (oobe.cpp:446), with the default domain
   `example.dom`:
   - `/etc/hosts`' 127.0.1.1 line becomes, or is appended as,
     `127.0.1.1    HOST.example.dom HOST`. The `127.0.0.1 antix1` line stays.
   - `/etc/hostname` and `/etc/mailname` get HOST.
   - `/etc/defaultdomain` gets `example.dom`.
   - There is no dhclient.conf, so nothing is done there.
10. **oobe: setLocale** (oobe.cpp:514):
    - `chroot /mnt/antiX update-locale "LANG=en_US.UTF-8"`.
    - `/etc/papersize` gets `letter`.
    - `ln -nfs /usr/share/zoneinfo/Europe/Paris /etc/localtime` and
      `/etc/timezone`, on the target and on the live system.
    - The live system gets an `/etc/adjtime` of UTC, which is then copied to
      the target, as is the live `/etc/default/rcS`.
    - setUserClockFormat edits the skel files with the 12-hour clock. For
      en_US the locale combo selects radioClock12 (oobe.cpp:896, Qt's
      `timeFormat()` starting with "h"). The edits are IceWM's, Fluxbox's and
      JWM's `%H:%M`/`%k:%M` to `%l:%M`. Each existing file is rewritten by
      `sed -i`.
11. **oobe: setUserInfo** (oobe.cpp:689), the live user being `demo`:
    - In the chroot: `passwd -l root` (RootAccountDefault=false), then
      `chpasswd` `demo:PASSWORD`.
    - `cp -a /etc/skel /home/tester`, the clock edits on it,
      `chown -R demo:demo` (uid 1000), and `chmod` to adduser.conf's
      DIR_MODE (0700).
    - `sed -i s/demo/tester/g` on group, gshadow, passwd, shadow, subuid,
      subgid and slimski.local.conf (and on slim.conf, lightdm.conf, the
      plasmalogin conf and root's .gtkrc-2.0, where they exist).
    - Autologin stays off: `#autologin_enabled`, `#default_user`.
    - `touch /var/mail/tester`.
    - "Save live desktop changes" is unchecked (meinstall.ui), so there is no
      rsync of the live home.
12. **saveConfig and swapman.** `/etc/minstall.conf` (mode 600) gets a
    stand-in. swapman does nothing for a swap partition.
13. **bootman, BIOS** (bootman.cpp:130-510):
    - `rm` any `initrd.img-3.6*`.
    - From the live system:
      `grub-install --target=i386-pc --recheck --no-floppy --force --locales= --boot-directory=/mnt/antiX/boot DISK`,
      then the loop that installs each `grub.mo` as
      `boot/grub/locale/LANG.mo`.
    - GRUB_CMDLINE_LINUX_DEFAULT is rebuilt from non-live-cmdline's output
      and the live `/etc/default/grub`'s parameters. resume, duplicates,
      `vga=ask`, `toram=min`/`store`, `BOOT_IMAGE=/antiX/vmlinuz` and empty
      parameters are dropped, and the result goes in with a `sed`. For the
      default live boot (`quiet` plus `BOOT_IMAGE` and live codes, which
      non-live-cmdline drops) this gives `"quiet selinux=0"`.
    - In the chroot: `update-grub`. Then `udevadm info DISK`'s first
      `S: disk/by-uuid`, else `by-id`, else `by-path` link goes to
      `debconf-set-selections` as `grub-pc grub-pc/install_devices
      multiselect /dev/disk/by-id/...`.
    - Then `update-initramfs -u -t -k all`, which covers both kernels.
14. **Cleanup** (minstall.cpp): `/var/log/minstall.log` (0400) gets a
    stand-in; `rm -rf /mnt/antiX/mnt/antiX`; unmount.

The unit tests run the script's own functions for the parted arguments, the
blkdiscard ranges, the swap and mount options, fstab to the byte,
copyLinux's sources, the hosts entry, the GRUB command line, the debconf
disk name, the home's mode, the renames and the clock edits.

### Where this is not the installer

- No live session ran. Its boot-time state is missing:
  - the live init's edits;
  - the live `/home/demo`;
  - non-live-cmdline's output, which is stood in for by `quiet`, what the
    default live boot gives.
- No `hwclock --hctosys` on the rescue.
- No zram setup.
- update-grub runs with os-prober off, through a build-time
  `/etc/default/grub.d/zz-bko-build-no-os-prober.cfg` that is removed
  afterwards. Otherwise grub.cfg would list the stick and the backup drive.
- `/etc/minstall.conf` and `/var/log/minstall.log` are stand-ins: one line
  each, with the installer's modes.
- The time zone is Europe/Paris, picked as for Kubuntu (the ISO's is
  America/New_York). The user is `tester` with a random password in
  `/root/tester-password` (600).
- live-to-installed runs from `/root` in the live root, standing in for the
  live user's home. Its relative globs `etc/*.bak` and `etc/*-` then match
  nothing, so the target's `/etc/passwd-` and the other backup files stay.

### For BackShot1

- `/root/.ssh/authorized_keys` (the controller's key).
- `/etc/ssh/sshd_config.d/10-backshot1.conf` with
  `PermitRootLogin prohibit-password`. Root's password is locked by the
  installer; with `UsePAM yes`, sshd doesn't refuse a locked account's key
  login.
- The squashfs's host keys are replaced by the fixed ed25519 key, then
  `ssh-keygen -A` runs.
- ssh is already linked in `/etc/runit/runsvdir/default`. avahi-daemon is
  linked as antiX's runit-service-manager does it
  (`ln -s /etc/sv/avahi-daemon /etc/service/avahi-daemon`, in the chroot),
  so `HOSTNAME.local` answers.
- Networking is the image's: connman and dhcpcd, under runit. The install
  needs no network.

## BIOS notes

**BackShot1's scripts and a BIOS source:**

- `bs1-backup`:
  - The dump records `firmware.mode` `bios`, the dos table (label-id, each
    partition's start, size, type and boot flag), the 440-byte boot code and
    core.img in the post-MBR gap.
  - `efibootmgr -v` fails harmlessly into `baseline/efibootmgr.txt`.
    antiX has efibootmgr installed but no efivars; bs1-common sets no `-e`.
- `bs1-restore`:
  - It refuses only a UEFI layout on a stick that booted by BIOS.
  - A BIOS layout restores from a stick booted either way.
  - Its "booting the restored system next" step runs only for a UEFI layout,
    so there is no NVRAM or BootNext step.
- `bs1-verify`:
  - The ESP entry check runs only when the restored system booted by UEFI.
  - `system_settled` says `no-systemd` at once.
  - `failed_units` is empty: there is no systemctl or herd.
  - The swap and manifest checks are unchanged.
- `bs1-adopt` already knows runit on Debian/Devuan (`/etc/service`, `sv`).
- `backshot1 wait-host`: antiX's efibootmgr prints an error and nothing
  else.
- `backshot1 reboot`, on the stick: `systemctl reboot`. The firmware then
  boots by its own boot order.
- `bs1-to-stick` refuses a system not booted by UEFI, and `backshot1 cycle`
  refuses a run whose layout isn't UEFI. Both need BootNext. This branch
  changes only their messages: they now point to the manual path below (the
  README's "Legacy BIOS sources").
- Nothing in BackShot1 changes for UEFI sources.

**The stick under SeaBIOS.** `stick/make-img.sh` replays the Ubuntu ISO's
boot setup: BIOS and UEFI El Torito, a hybrid MBR/GPT, and BIOS GRUB loading
its modules from the ISO's `boot/grub/i386-pc`. `stick/boot-test.py IMG
bios` and `stick/boot-modes.sh`'s bios modes boot it under SeaBIOS. So
`rescue-test.img` (`make-img.sh --test`, its serial entry the default) boots
under SeaBIOS. The rehearsal's first boot checks it: the stick answers with no
`/sys/firmware/efi`.

**How the next boot is chosen on the A100.** antiX boots by CSM, so it has
no EFI variables: no NVRAM entry, no BootNext. BackShot1's round goes like
this:

- **To the stick:** the person boots the stick from the firmware's boot menu
  (F12), then runs `backshot1 find-rescue`. The stick may boot by UEFI or by
  legacy. The bootstrap and the restore write the BIOS loader either way.
- **Back to antiX:** after `phase2`, `backshot1 reboot` reboots the stick.
  F12's pick was for one boot only, so the firmware's boot order applies,
  and the NVMe's legacy entry must come before USB in it. Then `wait-host`
  and `verify` as usual.
- No hands-free `cycle`: each round needs the F12 pick.

**What the person sets in the A100's F1 setup**, before the install and
for every antiX round:

- **Secure Boot:** off. CSM needs it off.
- **CSM (Legacy support):** enabled.
- **Boot mode:** "Legacy first" or "Auto" (UEFI and Legacy), not "UEFI
  only". The disk has no ESP, so under UEFI-only nothing on it boots.
  "Legacy first" also keeps stale UEFI NVRAM entries from earlier runs out
  of the way.
- **Boot order:** the NVMe (legacy) before any USB device.

Set it back to UEFI-only (and Secure Boot as the next run needs) before the
next UEFI source. The names of these items in Lenovo's setup are unverified
until the person looks.

## bko-holt

antiX is restored by Debian 13's path. It has no SUPPORTED row of its own,
for these reasons:

- Its os-release is Debian 13's verbatim, so `("debian", "13")` already
  takes it.
- Every restore step antiX needs is already Debian's generic path:
  - `update-initramfs -u -k all`, with RESUME kept, for both kernels;
  - `grub-install --target=i386-pc` onto the disk that debconf's
    `grub-pc/install_devices` names (the generic BIOS arm, commands.rs `("grub", false)`);
  - `update-grub` with os-prober off;
  - mkswap and mke2fs with the source's labels and UUIDs;
  - the dos table with its label-id and boot flag.
- Nothing in load runs systemctl or systemd-machine-id-setup. The machine-id
  is restored as bytes, and load's `/etc/systemd/system` scan is empty where
  the directory is missing.
- Proxmox VE and TrueNAS are the precedent: Debian-13 os-release
  derivatives with scenarios and no rows of their own.
- An "antix" label read from lsb-release would mean an os-id that load's
  Debian lists (DEBIAN_GRUB_IDS and the rest) don't know. It would also
  change `supported_names()`' test string, which every OS branch touches.

The `holt/src` changes for this run were only (a later one, for a shared ESP, is
under "An ESP shared with a real Debian"):

- `holt/src/osrel.rs`: a three-line comment on the `("debian", "13")` row,
  saying antiX 26 is taken by it. No behaviour changes.
- `holt/src/scenarios.rs`: `mod antix;`.
- `holt/src/scenarios/antix.rs` (new), with three tests:
  - `antix_dump`: Debian 13, BIOS, dos with its disk signature, grub2 in the
    MBR and post-MBR gap, the bootable ext4 and the swap in its 0x83
    partition with both labels, two kernels, initramfs-tools.
  - `antix_plan_is_debian_bios`:
    - sfdisk gets `label: dos`, the label-id, p1 `bootable` and both
      type 83;
    - mke2fs and mkswap get `-U` and `-L`;
    - / is mounted `noatime,lazytime`;
    - update-initramfs comes before
      `grub-install --target=i386-pc /dev/nvme0n1`, which comes before
      os-prober off and update-grub;
    - nothing of efibootmgr, x86_64-efi, systemctl,
      systemd-machine-id-setup, bootctl or swapon;
    - GRUB's disk comes from debconf's grub-pc/install_devices, not the MBR
      fallback: the debconf note is in the plan, the same grub-install is
      planned with the MBR's GRUB taken out of the layout, and a by-id name
      nothing resolves then plans none.
  - `antix_is_planned_as_debian_13`: the same BIOS machine without
    `/etc/lsb-release` and `/etc/antix-version` gets the same plan and
    notes.

**Fidelity gap (reported, not changed).** load's mke2fs keeps the features,
the UUID, the label and the reserved blocks. It doesn't keep the
superblock's check interval. minstall's `tune2fs -c0 -C0 -i1m` sets three
fields:
- `-c0` stores a maximum mount count of -1, which is also what mke2fs
  writes by default (`enable_periodic_fsck = 0`), so it survives a restore;
- `-C0` sets the mount count to 0, as a fresh mke2fs does;
- `-i1m` sets `s_checkinterval` to 2592000 s. After a restore it is
  mke2fs's default of 0, so there is no time-based fsck at boot. This is
  the field that is lost.

holt's probe (`holt/src/probe/ext.rs`) doesn't read the superblock's
offsets 54 (`s_max_mnt_count`) or 68 (`s_checkinterval`), and `mke2fs()`
(`holt/src/load/commands.rs`) passes neither `-c` nor `-i`. The same holds
for the errors behaviour: the probe records it (`errors_behavior`), but load
never applies it (no `-e`). compare.py reads `dumpe2fs -h` only for the
features, block and inode size (`testvm/compare/compare.py`, in
`snapcore_mkfs_cmd`), so it wouldn't flag a lost interval either. Every ext
source with a non-default `-i` (or `-e`) is affected. A fix changes restore
output for every ext source, so it waits for the user's approval with an
fsmeta/judge comparison.

The plan's note "debconf's grub-pc/install_devices still names the source's
disks" is harmless on the A100: BackShot1 restores to the same disk, whose
by-id link is the same.

## An ESP shared with a real Debian

This is about antiX on UEFI. A BIOS install, as here, has no ESP and its plan is
unchanged. antiX says `ID=debian`, so beside a real Debian on the same ESP load could
write antiX's GRUB over Debian's. Since 2026-12-28 it goes to `EFI/antiX`. Load knows
antiX by `DISTRIB_ID=antiX`, which `dump` now records as `os.distrib_id`, or, in an
older dump, by GRUB's menu ("antiX-26.1 ...") and a `GRUB_DISTRIBUTOR` that reads
`/etc/lsb-release`. If `EFI/debian/grub.cfg` leads to a Debian that isn't restored, it
gets the content of `EFI/antiX/grub.cfg`, as antiX's installer gives it (user,
2026-12-28). **The restore output awaits the user's approval.** The rules, the
WARNINGs and the limits are MX's: docs/design/mx.md, "An ESP shared with a real
Debian".

## Rehearsal (QEMU, on a KVM host)

Run it on Chopin, which has both inputs, from a `~/backotter-work/antix-wt`
copy of this branch:

```
cd /mnt/bko-ram && WEAR_TAG=antix:rehearse DISK_DIR=/bkoscratch/antix-wt \
  ~/backotter-work/cmp-run.sh --reserve 6 12 ~/backotter-work/antix-wt/testvm/realworld/antix-bootstrap-qemu.sh \
  /bkoscratch/rebuild-inputs/kubuntu2604-rescue/rescue-test.img \
  /bkoscratch/rebuild-inputs/antix26/antiX-26.1_x64-full.iso /mnt/bko-ram/antix-wt
```

What the run uses:

- **WORK_DIR, on the RAM disk** (about 5 GB): the stick's copy (1.3 GB)
  and its overlay, and the fake mybig512, which holds the staged 2.5 GB ISO.
- **QEMU:** 8 GiB.
- **DISK_DIR** (`/bkoscratch/antix-wt`): the NVMe image, which grows to
  about 9 GB with the 6.9 GB root. Without DISK_DIR the run needs
  `--reserve 16 12`.

Delete both directories on a pass. The rescue image can be any
`make-img.sh --test` image; Kubuntu's, of 2026-12-10, is the one on Chopin.
The default port is 3022.

The guest has 8 GiB of RAM, a 40 GiB NVMe disk with serial BKOANXTEST and the
fake mybig512 (USB, XFS). The firmware is QEMU's SeaBIOS, with no OVMF and
no variable store, and with `-fw_cfg name=opt/org.seabios/pci64,string=no`
(assumption 3 says why). Its log of each boot is `seabios-NAME.log`, and each
boot checks that SeaBIOS listed the NVMe as a hard disk, so the boot index
picked what booted. There are three boots:

1. **rescue.** The stick is boot index 1. The install runs, then the
   teardown checks. The disk must be dos with p1 bootable.
2. **antix.** The disk is boot index 1 and the stick boot index 2, as the
   A100's boot order leaves a `backshot1 reboot`. The checks:
   - booted by BIOS;
   - PID 1 runit;
   - Debian 13 and antiX 26.1;
   - the modern kernel;
   - the layout above to the sector;
   - tune2fs's check interval;
   - the swap in use;
   - fstab to the byte;
   - GRUB in the MBR and gap;
   - debconf names the disk;
   - the command line;
   - no os-prober entries;
   - ssh and avahi-daemon under runit;
   - tester, no demo, root locked;
   - the host name;
   - a machine-id.

   Then BackShot1's scripts are staged as `backshot1 stage` does, and
   bs1-adopt runs twice: the second changes nothing.
3. **rescue2.** The stick is picked first again. It boots under SeaBIOS and
   reads the disk's MBR (boot code and table) as antiX did.

## Real run (the A100)

Only after the user says so, on the serial the user confirms
(S7XMNF0Y787118).

1. Set the F1 options above.
2. Put `antix-bootstrap.sh` and the ISO in `backshot1/antix/` on mybig512,
   beside `backshot1/keys/`.
3. Boot the stick by F12. Then, as root:

   ```
   mkdir -p /mnt/bs1-backup && mount LABEL=mybig512 /mnt/bs1-backup
   bash /mnt/bs1-backup/backshot1/antix/antix-bootstrap.sh S7XMNF0Y787118 \
       /mnt/bs1-backup/backshot1/antix/antiX-26.1_x64-full.iso \
       /mnt/bs1-backup/backshot1/keys thinkpad
   ```

4. It ends with `BKO-ANTIX-INSTALL-OK`. Power off, unplug the stick (or keep
   the boot order NVMe-first), and boot antiX.
5. Run `backshot1 stage`, `backshot1 adopt`, `preflight` and `phase1`.
6. Reboot. F12, then the stick; `backshot1 find-rescue`, `plan`, `phase2`,
   `reboot`, `wait-host`, `verify` (README, "Legacy BIOS sources"). The run's
   name is `debian-13-DATE`, as Proxmox's was: os-release says Debian 13.

## Unverified assumptions

1. The A100's CSM boots its NVMe by legacy BIOS. Its boot order can put that
   entry before USB, and F12 lists the stick. The user confirmed only that
   F1 setup offers CSM/Legacy boot.
2. With CSM on, the firmware keeps the boot order across the stick's
   one-time F12 boot, so `backshot1 reboot` lands in antiX.
3. QEMU's SeaBIOS boots the NVMe by bootindex, and the rescue image's BIOS
   path works on USB under SeaBIOS with an xHCI controller. boot-test.py's
   bios mode uses a USB stick too. Checked 2026-12-12 on Chopin (QEMU
   11.1.2, SeaBIOS 1.17.0): the bootindex part holds (the NVMe's
   `/pci@i0cf8/pci1b36,0010@4/namespace@1,0` matches SeaBIOS's
   `/pci@i0cf8/*@4`), but only with the NVMe's BAR below 4 GiB. With RAM
   above 4 GiB (8 GiB on q35) SeaBIOS puts every 64-bit BAR above 4 GiB
   (`opt/org.seabios/pci64` defaults to on then), and its NVMe driver can't
   reach one there ("Can not map memory bar over 4Gig"). The NVMe is then no
   boot disk at all, and the stick boots whatever the boot order. The first
   rehearsal failed that way. `opt/org.seabios/pci64=no` keeps the BARs below
   4 GiB, as a real CSM has the NVMe's. stick-backup-qemu.py's
   `restored_memory` works around the same limit with 2 GiB of RAM. The
   A100's own CSM is a different BIOS and is not covered by this.
4. The person picks root and swap by hand. The swap is 3 GiB, SwapMan's
   recommendation for the A100's 8 GiB. The automatic layout would make a
   swap file instead.
5. minstall's cwd is the live user's home, so live-to-installed's
   `etc/*.bak` and `etc/*-` globs match nothing.
6. en_US selects the 12-hour clock: Qt's en_US `timeFormat()` starts with
   "h".
7. non-live-cmdline gives `quiet` for the default live boot, so the
   installed `GRUB_CMDLINE_LINUX_DEFAULT` is `"quiet selinux=0"`.
8. A key login for root works with root's password locked: `UsePAM yes`,
   and PAM's account phase doesn't check the lock.
9. `update-initramfs -u -t -k all` in the chroot from a rescue with another
   kernel builds both antiX images (`MODULES=most`, ext4 as a module).
10. avahi-daemon starts under runit at boot (it needs dbus, which `default`
    links). The NVMe's discard granularity is nonzero, so swap is
    `discard=once` on the A100. The fstab check reads the flag either way.
11. `/boot/grub/grubenv` (GRUB_SAVEDEFAULT) rewritten at each boot doesn't
    show in the manifest: the same entry each boot, written in place.
    The rehearsal's second run (2026-12-12) found the entry there after the
    first boot, `saved_entry=gnulinux-6.6.139-antix.1-amd64-smp-advanced-`
    and the root's UUID, with grubenv's mtime still the install's.
12. The rehearsal's rescue boot under SeaBIOS uses `rescue-test.img`'s
    default entry. Its serial-console default (`--test`) works under BIOS
    GRUB as under UEFI.
