# Peppermint OS: bootstrap and BackShot1

Status 2026-12-12: scripts written and unit-tested
(`testvm/realworld/peppermint-bootstrap.sh`, `peppermint-bootstrap-qemu.sh`,
`testvm/test2/tests/test_peppermint_bootstrap.py`). The QEMU rehearsal
PASSED on Clementi (the fifth, from 5178ed2d), with bs1-adopt's Debian runit
fix (aa1ef4d8). The A100 untouched. The real run is BLOCKED on bko-holt (see
"Real run").

## Decisions (user, 2026-12-11)

- The **Devuan edition** (`peppermint_devuan-amd64.iso`: Devuan 6 excalibur,
  Calamares 3.3.14, initramfs-tools, GRUB 2.12), with **runit** as init (the
  package page's runit choice, which needs network).
- The installer's default encrypted "Erase disk": a 300M ESP, then one LUKS1
  ext4 root that holds `/boot`. No swap. UEFI, Secure Boot off.
- Apply the three fixes below. Otherwise stay faithful to the installer.

## Release

Both ISOs are on Clementi in `/bkoscratch/rebuild-inputs/peppermint/`, from
<https://sourceforge.net/projects/peppermintos/files/isos/XFCE/>. SHA-512 and
GPG signature are good. The key (fingerprint
`E6A2 DEB3 E61B FD14 D3A9 BD5C 8CE8 CED3 B340 6E29`) came from the same
SourceForge folder as the ISOs.

| | Debian edition | Devuan edition (used) |
|---|---|---|
| File | `peppermint_debian-amd64.iso` | `peppermint_devuan-amd64.iso` |
| Built | 2026-12-05 | 2026-07-09 |
| Base | Debian 13 | Devuan 6 |
| Init | systemd only | sysvinit; runit or OpenRC can be ticked (needs network) |
| Kernel | 6.12.117 | 6.12.86 |

The script pins the Devuan ISO: 1984790528 bytes and the published SHA-512.
It also pins each installer file it replays, by SHA-256 (`INSTALLER_SUMS`),
and the versions of calamares (3.3.14-1), kpmcore (24.12.3-2) and
cryptsetup (2:2.7.5-2). os-release: `ID="peppermint"`,
`VERSION_CODENAME="excalibur"`, no `VERSION_ID`, no `ID_LIKE`.

## How the script replays the installer

The script uses the same method as Sparky's (docs/design/sparky.md). The
ISO's `live/live.squashfs` runs under a tmpfs overlay and is chrooted into.
The exec sequence in `/etc/calamares/settings.conf` is replayed step by step.
The Python modules match Sparky's byte for byte (same SHA-256). Peppermint's
own `pep-grub-tool` and `pep-cleanup-tool` are replayed too.

- **Disk:** p1 starts at 2 MiB, 300 MiB, GPT name `EFI`,
  `mkfs.fat -F32 -I -v`. p2 runs to the 67th sector from the end, GPT name
  `root`. It is LUKS1 (`cryptsetup -s 512 --type luks1 luksFormat`) holding
  ext4 (`mkfs.ext4 -qF`), opened as `luks-<UUID>`.
- **fstab:** every mount has `defaults` (mount.conf sets no options). The
  ESP is checked with pass 2, `/` with pass 1. `/tmp` is a tmpfs on an SSD.
- **crypttab:** `luks-<UUID> UUID=<UUID> /crypto_keyfile.bin luks,keyscript=/bin/cat`.
- **users:** the user `tester`, UID 1001 (`pep-live` still holds 1000 when
  the users module runs). Its groups are users.conf's defaultGroups, with
  `%sudo` in `sudoers.d/10-installer`. Autologin is off, the module's
  default. The password is random, yescrypt, stored in
  `/root/tester-password` (mode 600). Root stays locked.
- **displaymanager:** lightdm with the Xfce session and `lightdm-greeter`.
  Every `autologin-user=` line is commented out, the live one too.
- **packages:** `apt-get --purge remove` of packages.conf's whole list,
  then autoremove, then `apt-get install runit-init`, which replaces
  sysvinit-core (and live-config-sysvinit with it).
  - The image has six of the list's names installed: calamares, live-boot,
    live-boot-doc, live-config, live-config-doc and live-tools. The remove
    purges those and nothing else. Of the other four, apt-get says "not
    installed, so not removed" and exits 0. One of them,
    `live-config-systemd`, is not in Devuan's archive, but apt's cache
    still knows the name from refractasnapshot-base's Recommends. So
    neither `apt-cache show` nor `apt-get remove` fails on it.
  - The script passes the list unchanged. It stops if the image has a
    different set of the names installed, if the remove takes anything
    else, or if apt-get fails.
  - The autoremove then takes about 140 packages: calamares's KDE and Qt
    libraries, rsync, squashfs-tools, live-boot-initramfs-tools and others.
    No package the later steps use is among them.
  - The second rehearsal stopped here. An earlier change 4 had assumed
    that `apt-get remove` exits 100 on `live-config-systemd`, and kept only
    the names `apt-cache show` accepted. apt-cache accepted every name, so
    that check failed. apt run on the image's own state (dpkg status,
    extended_states, lists, apt.conf.d) shows the remove exits 0, so the
    installer does not stop there and the change is dropped.

## The fixes

Fixes 1 to 3 are the user's. Change 4 is needed for the install to be
clean.

1. **cryptsetup-initramfs.** The ISO lacks it, so the initramfs had no
   cryptroot hook. The script fetches `cryptsetup-initramfs_2.7.5-2_all.deb`
   with the image's curl from deb.devuan.org, deb.debian.org or
   snapshot.debian.org, in that order. It checks the size (41676 bytes) and
   the SHA-256 that the image's signed apt lists give, then runs `dpkg -i`
   in the target, before initramfscfg. It then requires the package
   installed at 2:2.7.5-2 and the cryptroot hook present.
2. **GRUB.** `GRUB_ENABLE_CRYPTODISK=y` is set in `/etc/default/grub` first:
   the first line naming it, commented out or not, becomes `=y`, or the line
   is appended. Then pep-grub-tool's own commands run: `grub-mkdevicemap -n`,
   `grub-install --target=x86_64-efi --efi-directory=/boot/efi
   --bootloader-id=peppermint --recheck --removable --force`, and
   `update-grub`. The script checks both exit statuses and stops on a
   failure.
   - With `--removable`, shim and GRUB go in `EFI/BOOT/` only, and no NVRAM
     entry is made.
   - Checked afterwards: `grub.cfg` has the kernel, the initrd and a
     `cryptomount -u` for the root; `BOOTX64.EFI` exists; some file under
     `EFI/` runs `cryptomount` for the root.
   - pep-grub-tool's BIOS branch guesses the disk, and could pick the stick.
     It never runs, because the script refuses a machine not booted by UEFI.
3. **Key file.** The luksbootkeyfile step moves to just before fstab.
   `/crypto_keyfile.bin` (2048 random bytes, mode 600) is therefore in the
   target and in a second key slot when the fstab module writes crypttab,
   which then names the file. It is also there when initramfscfg's
   encrypt_hook copies it into the initramfs. After the packages step,
   `update-initramfs -u -k all` runs again. The script then checks the
   initramfs for `cryptroot/crypttab`, `etc/crypttab`, `crypto_keyfile.bin`
   and cryptsetup, with mode 600. GRUB's is the only prompt.
4. **pep-cleanup-tool** removes `sudoers.d/pep-live`, but the file is
   `99-pep-live` (`pep-live ALL=(ALL) NOPASSWD:ALL`). The script removes
   that file too.

### Where it differs from the installer

- mount.conf's `/dev` entry joins `options: bind` as "b,i,n,d", so the
  installer's `/dev` mount fails (pep-grub-tool binds it later). The script
  binds `/dev` and `/dev/pts` from the mount step on, because the cryptroot
  hook and apt need them. efivarfs is not mounted in the target, as in the
  installer.
- **machineid:** machineid has only D-Bus enabled, and the image has no
  `/etc/machine-id`. The script runs `dbus-uuidgen --ensure` and checks
  that the new ID is not the image's.
- **Random seeds and resolv.conf:** fresh 512-byte random seeds replace the
  live session's. The rescue's `resolv.conf` replaces the live session's.
- **apt and dpkg in the target:** they run noninteractive, under a
  `policy-rc.d`. Downloaded .debs are removed afterwards.
- **runit-helper again (`runit_enable`).** runit-helper's postinst returns
  at once when the `policy-rc.d` denies the start. That is before it makes
  cpsv's supervise and log links and, for `ENABLE=yes`, the service's link
  in `/etc/runit/runsvdir/default`. The installer runs apt with no
  `policy-rc.d`, so its system has those links. After each install, the
  script therefore runs again each runit-helper postinst call of the new
  packages' postinsts, as dpkg's configure ran it (runit's default-syslog;
  getty-run's tty1 to tty6, ttyv0 and ttyS0; openssh-server's ssh). It then
  runs `trigger_sv setup` and `upgrade`, which runit's and runit-services'
  postinsts run, and which the policy denied too. Nothing is started: the
  target's `/run` is the script's tmpfs, with no `runit.stopit`. The script
  stops if an `ENABLE=yes` service isn't linked afterwards, and requires
  `/etc/runit/runsvdir/default/ssh -> /etc/sv/ssh`.
- **runit-init and openssh-server:** if they do not install from the
  image's apt lists, which expired on 2026-07-16, the script runs
  `apt-get update` and tries again. The image's lists are put back
  afterwards.
- **Steps not run:** luksopenswaphookcfg, plymouthcfg and shellprocess do
  nothing here and are not run.
- **Writes from outside the target** (this shell, or the live root's
  `sed`) are checked to resolve inside it, after unpackfs and after each
  package step (`check_writes`). Only those paths are listed: a file
  written through by path (WRITE_FILES), or the directory a file is made,
  replaced or removed in (WRITE_DIRS). A file removed before it is written
  anew (`resolv.conf`, the random seeds, the D-Bus ID, the host keys)
  counts by its directory. Files that only chrooted tools write are not
  listed. The first rehearsal stopped right after unpackfs because
  `/etc/localtime` was listed. It is written only in the chroot, and the
  image has it as an absolute link to `/usr/share/zoneinfo/Etc/UTC`.

## How BackShot1 unlocks it

It doesn't. `/boot` is inside LUKS1, so GRUB asks for the passphrase at
every boot. bs1-adopt records **family A** (attended), as for Sparky:
`reason=GRUB asks for the passphrase of luks-<UUID> before Linux: /boot is
inside LUKS (GRUB_ENABLE_CRYPTODISK=y in /etc/default/grub)`. backshot1's
cycle refuses attended runs, so the backup and restore are done by hand,
with the passphrase typed at GRUB. The installed system has no other
prompt, because the initramfs uses the key file. Devuan 6's earlier row
(sysvinit, ext2 `/boot` outside LUKS2) was family D. This one differs.

For BackShot1 only, the script also sets up SSH:

- openssh-server from Devuan's archive (the image has no sshd).
- Root login by key only.
- The fixed host key.

avahi-daemon (the image's) serves `HOSTNAME.local`.

## Rehearsal

Five rehearsals on Clementi; the fifth PASSED. Their logs are in
`/bkoscratch/peppermint-wt/{fail1..fail4,pass5}` (the images deleted).

1. Stopped after unpackfs (`/etc/localtime` listed in `check_writes`).
2. Stopped at the packages module's remove (change 4, since dropped).
3. The install passed with every teardown check. The "peppermint" boot
   then failed: root's SSH never answered.
   - GRUB asked and opened the volume ("Slot 0 opened"). The serial
     console then went quiet, because GRUB's menu is gfxterm and Linux runs
     `quiet splash`. Its screenshots show the menu at 90 s, then black.
   - The disk, opened offline (`vm-mount --ro`), shows the system did boot:
     - `/var/log/boot.log` reaches runit's stage 2.
     - lightdm, Xorg, dbus, elogind and avahi ran.
     - NetworkManager gave eth0 10.0.2.15.
   - sshd was never started. `/etc/sv/ssh` had no link in
     `/etc/runit/runsvdir/default`, nor did default-syslog or any getty but
     tty1 (the link the package ships). runit-helper's postinst had
     returned at the `policy-rc.d` ("start action denied"), before it
     linked them. runit's sysv emulation skips `/etc/rc2.d/S02ssh`:
     `runit-default` treats a service with an `/etc/sv` directory and no
     `/etc/service` link as disabled.
   - The fix is `runit_enable` (above). A diagnostic boot of a copy of the
     disk, with `runit_enable`'s commands applied to it, had root's SSH
     answering 110 s after power-on. ssh, avahi and the gettys were
     running, and ttyS0 showed a login prompt.
4. Everything passed, bs1-adopt twice included (with bs1-adopt's
   `start_runit` fixed for Debian runit), but one check: the ESP's. Its
   `find /boot/efi -maxdepth 1 -iname efi` matched `/boot/efi` itself; the
   ESP was right (only `EFI/BOOT`). Fixed with `-mindepth 1`.
5. PASS: the install, the "peppermint" boot (one passphrase, at GRUB),
   bs1-adopt twice (family A, crypttab unchanged), and the
   "peppermint-nodrive" boot (`UNLOCK=attended`).

Since the third rehearsal, its checks also include:

- `/etc/runit/runsvdir/default/ssh -> /etc/sv/ssh`.
- When SSH never answers, the FAIL says how far the serial console got:
  - GRUB never opened the volume;
  - it opened the volume but no ttyS0 login prompt followed (the initramfs
    asked, or Linux stopped before stage 2);
  - or stage 2 ran (getty-run's ttyS0 login prompt) but sshd didn't.

```
peppermint-bootstrap-qemu.sh TEST_IMG ISO WORK_DIR [PORT]
```

TEST_IMG and ISO must be absolute paths, because cmp-run.sh runs the script
from `~/backotter-work`. Rsync the checkout to
`~/backotter-work/peppermint-wt` on a KVM host from
`testvm/pick-host --reserve 8 12 --guest …`. Then run:

```
cd /mnt/bko-ram && WEAR_TAG=peppermint:rehearse DISK_DIR=/bkoscratch/peppermint-wt \
  ~/backotter-work/cmp-run.sh --reserve 8 12 ~/backotter-work/peppermint-wt/testvm/realworld/peppermint-bootstrap-qemu.sh \
  <rescue test img> /bkoscratch/rebuild-inputs/peppermint/peppermint_devuan-amd64.iso /mnt/bko-ram/peppermint-wt
```

The guest needs QEMU's user network to reach Devuan's archive, for
cryptsetup-initramfs, runit-init and openssh-server. The SSH port defaults
to 2981, which no other rehearsal uses. The firmware is OVMF's Secure Boot
build with an empty store. The NVMe disk has serial `BKOPEPTEST`, the host
name is `peptest`, and the drive is a fake mybig512.

The rehearsal makes three boots:

- **rescue:** the stick runs peppermint-bootstrap.sh. The rehearsal then
  checks:
  - `BKO-PEPPERMINT-INSTALL-OK` was printed, and the passphrase is in no
    log.
  - The teardown left nothing behind.
  - **No** new NVRAM entry was made.
  - The drive unmounts.
- **peppermint** (the disk and the drive): the firmware finds
  `EFI/BOOT/BOOTX64.EFI` by itself. `console-boot.py` types the passphrase
  at GRUB's prompt only, and root's SSH must answer. The rehearsal then
  checks:
  - PID 1 is runit; runit-init is installed and sysvinit-core is not.
  - BootCurrent is the NVMe's removable path.
  - The layout, fstab, crypttab, the key file and the initramfs (mode 600).
  - GRUB's settings, and `EFI/BOOT` as the ESP's only directory under
    `EFI/`.
  - cryptsetup-initramfs is 2:2.7.5-2.
  - No installer, `pep-live` or `99-pep-live` is left.
  - tester (sudo, UID 1001, no autologin) and lightdm.
  - A new D-Bus ID and both random seeds.
  - ssh and avahi run.
  - The passphrase leaked nowhere.

  Then bs1-adopt runs twice: the result must be family A, crypttab
  unchanged, and the second run must change nothing.
- **peppermint-nodrive:** `bs1-verify --unlock` must say `UNLOCK=attended`.

## Real run (the Thinkpad)

**NOT DONE. BLOCKED: bko-holt can't back this system up yet.** `bko-holt
dump` refuses os-release `ID="peppermint"`. It is not in
`holt/src/osrel.rs` `SUPPORTED` (`("devuan", "6", "Devuan 6")` does not
count), and the os-release has no `VERSION_ID` and no `ID_LIKE`. The
rehearsal never runs a dump, so its PASS does not show this. The real run
waits for bko-holt's support, then the rehearsal, then the user.

Stage `peppermint-bootstrap.sh` and the ISO in `backshot1/peppermint/` on
mybig512, and the keys in `backshot1/keys/`. Then, on the stick, with a
wired network:

```
mkdir -p /mnt/bs1-backup && mount LABEL=mybig512 /mnt/bs1-backup
bash /mnt/bs1-backup/backshot1/peppermint/peppermint-bootstrap.sh S7XMNF0Y787118 \
    /mnt/bs1-backup/backshot1/peppermint/peppermint_devuan-amd64.iso \
    /mnt/bs1-backup/backshot1/keys thinkpad
```

Then the person types the passphrase at GRUB once per boot, and bs1-adopt
runs. Backups and restores are attended.

## Open doubts (unverified until the rehearsal)

- **Network:** runit-init comes from the image's July lists. If its .debs
  have left the archive, the script runs `apt-get update`, which may pull
  newer versions. openssh-server must match the image's openssh-client
  (1:10.0p1-7+deb13u4), or the update path upgrades both.
- **Signed GRUB on the removable path.** Debian's grub-install should put
  shim as `BOOTX64.EFI` and an early `grub.cfg` with `cryptomount` beside
  it. Whether the signed GRUB, whose prefix is `/EFI/debian`, finds it is
  unproven here. The script accepts shim or a plain GRUB and prints which.
- **bs1-adopt under Debian's runit: it FAILS today (seen 2026-12-12).**
  This was seen on the diagnostic boot of the third rehearsal's disk, with
  the working tree's bs1-* scripts. bs1-adopt exits 1. `start_runit` links
  into `/var/service` (Void's layout), which Debian's runit lacks. For ssh
  that only prints an `ln` error, because `sv restart ssh` works. But
  avahi-daemon's service is runit-services'
  `/usr/share/runit/sv.current/avahi-daemon`, not `/etc/sv`, so
  `start_service avahi-daemon avahidaemon` finds neither name. It stops
  with "couldn't start any of: avahi-daemon avahidaemon", and `start_mdns`
  fails under `set -e`. A patched `start_runit` passed, ran a second time
  with no change, and wrote family A as expected. Fixed in bs1-adopt
  (2026-12-12, tests in `test_bs1_runit.py`): where there is no
  `/var/service` but there is an `/etc/service` (-> runsvdir/current, what
  `runsvdir -P` and `sv` use), `start_runit` links there, and takes the
  service from `/usr/share/runit/sv.current` when `/etc/sv` has none.
- **runit-init's install with policy-rc.d** and sysvinit-core's removal in
  a chroot: expected to work, not yet seen. Simulated on the image's state
  after the remove and autoremove, apt installs runit-init, runit,
  runit-helper, getty-run, sysuser-helper and runit-services, and removes
  sysvinit-core and live-config-sysvinit. sysvinit-core is Priority
  required but neither Essential nor Protected, so `-y` is enough.
  openssh-server then installs from the image's lists too.
- **GRUB's prompt on the serial console**, as for Sparky.
- **Assumptions:** the greeter is the first `/usr/share/xgreeters` entry
  (`lightdm-greeter`); autologin is off; users.conf's `userGroup` is unused.

## Other repo changes Peppermint needs (not made)

- **bko-holt: BLOCKER** (needs the user's approval, an fsmeta/judge
  comparison and a HoltTest guest): a Peppermint row in `holt/src/osrel.rs`
  `SUPPORTED`. With no `VERSION_ID`, it needs a match on
  `VERSION_CODENAME` or on ID alone. Optionally `"peppermint"` in
  `DEBIAN_GRUB_IDS`. Another session has uncommitted edits in `osrel.rs`.
- **bko-holt, to check once supported:** that a restore keeps the key-file
  slot and encrypt_hook's files. It must also rerun
  `grub-install --removable` for a new LUKS UUID.
- **bs1-adopt `start_runit`** (needed for the rehearsal to pass): Debian's
  and Devuan's runit layout, as under "Open doubts".
- **testvm/janitor-rules.tsv**: the rehearsal's WORK_DIRs and DISK_DIR.
- **bs1-all.md and backshot1/README**: a row once the real run is done.
