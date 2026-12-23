# Peppermint OS: bootstrap and BackShot1

Status 2026-12-13: scripts written and unit-tested
(`testvm/realworld/peppermint-bootstrap.sh`, `peppermint-bootstrap-qemu.sh`,
`testvm/make-peppermint.sh`, `testvm/test2/tests/test_peppermint_bootstrap.py`). The QEMU rehearsal
PASSED on Clementi (the fifth, from 5178ed2d), with bs1-adopt's Debian runit
fix (aa1ef4d8). bko-holt's support is written on
`os/peppermint` (2026-12-12, adversarial review: nothing blocking). The guest
was built on Clementi (make-peppermint.sh) and HoltTest1 PASSED on two hosts:
`pep1` on Cinqcent and `pep2` on Chopin (2026-12-12, see "HoltTest"). The user approved the fsmeta/judge result
on 2026-12-13; BackShot1 PASSED on the A100 the same day ("Real run").
Left for the main machine: publish and register the guest, and merge
`os/peppermint` into `main`.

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

## The farm guest (peppermint)

`testvm/make-peppermint.sh NAME ISO TEST_IMG WORK_DIR` builds the QEMU farm
guest `peppermint` from the bootstrap's own install, as
`make-kubuntu.sh` builds kubuntu2604 (docs/design/kubuntu.md). It runs the
rehearsal above in its guest mode: `PEPPERMINT_GUEST=NAME` and
`PEPPERMINT_GUEST_SETUP=FILE` (the farm's setup script). A rehearsal never
sets them, and its QEMU line, checks and boots are unchanged. The name has
no version: neither the ISO nor os-release has one.

- **The install** goes onto a 32 GiB virtio disk (vda, serial BKOPEPTEST)
  with OVMF without Secure Boot (vm-run `--no-secure-boot`'s firmware), and
  the host name NAME. The rescue boot and its checks are the rehearsal's.
- **Its first boot** is the disk alone, with the passphrase typed at GRUB,
  on a fresh variable store, as vm-run gives every boot. The rescue boot's
  store will not do: QEMU's boot order (the stick at bootindex 1) pruned
  the disk from its BootOrder, so the disk's new entry came after the EFI
  shell. OVMF without Secure Boot has a shell, so it started the shell and
  never reached GRUB (the first build, 2026-12-12). The rehearsal's Secure
  Boot firmware has no shell, and the rehearsal keeps one store, as the
  Thinkpad does. The first boot runs the rehearsal's checks, with two
  changes:
  - The firmware's own entry for the disk is OVMF's "UEFI Misc Device",
    not the NVMe's.
  - The fstab module's SSD test reads vda's rotational flag, which is 1 on
    the farm. Then fstab has no `/tmp` line and `/tmp` stays on `/`.
    With 0, the NVMe checks apply.
- **The setup script** then runs in bs1-adopt's place:
  - root and `tester` get one password (SHA-512), and
    `/root/tester-password` goes;
  - `console=tty0 console=ttyS0,115200n8` goes after the installer's
    `GRUB_CMDLINE_LINUX_DEFAULT="quiet splash"`, then update-grub. It
    stops if `GRUB_ENABLE_CRYPTODISK=y` is gone or grub.cfg has no
    `cryptomount`.

  Nothing else changes: runit, lightdm and Xfce stay, and the initramfs
  still opens the volume with the key file. There is no nodrive boot. The
  run prints `INSTALLED`.
- **The check boot** boots the guest as `vm-run-options` says, with
  `--snapshot`. `console-boot.py` types `console-passphrase` at GRUB's
  "Enter passphrase for" prompt; OVMF's console puts it on the serial
  port, as in the rehearsal. The boot must show ttyS0's
  `peppermint login:` prompt, and the checks run over SSH
  (`check-boot.txt`): runit is PID 1, the host name, the command line,
  the LUKS1 `/` on vda2 and the ESP on vda1, crypttab's key-file line,
  BootCurrent the firmware's own entry with no NVRAM entry of
  Peppermint's, ssh running and linked, both passwords, and no
  `/root/tester-password`. Then the qcow2 snapshot `fresh-install` is
  taken.

The guest dir holds `peppermint.qcow2`, `console-passphrase`,
`root-password`, `id_ed25519` (root's key) and `vm-run-options`:
`--uefi --no-secure-boot --disk-serials BKOPEPTEST --memory 4096`.

- There is no `uefi-vars.fd`. The installer made no NVRAM entry, so a
  fresh store boots the guest as the Thinkpad boots: the firmware's own
  entry finds `EFI/BOOT/BOOTX64.EFI`. In ht1.sh this means no `GVARS`, and
  a fresh store for the source and for the restored disk.
- The disk keeps its install serial, as kubuntu2604's does, so any by-id
  name the install recorded stays right (pep-grub-tool's
  `grub-mkdevicemap -n` writes `/boot/grub/device.map`).
- 4 GiB, as kubuntu2604. The install VM has 8 GiB.

Like `guix15-luks`, `pikaos4-luks` and kubuntu2604, the guest needs a typed
passphrase at every boot. ht1.sh, vm-mount and load take
`console-passphrase` as they do for those guests, with nothing of their
own. It is typed once, at GRUB; the initramfs asks nothing.

**The build** reserves `--reserve 8 12`, the rehearsal's figures: QEMU's
8 GiB, the stick's copy and the fake mybig512 with the ISO in `TMPDIR`
(about 5 GiB), and the disk on `/bkoscratch`. The ISO and the rescue image
are on Clementi, a non-default host, so it is named. From Bigfoot, in this
worktree:

```
H=$(testvm/pick-host --reserve 8 12 --hosts clementi) &&
  rsync -a --delete --exclude .git --exclude target ./ "$H":backotter-work/peppermint-wt/ &&
  ssh "$H" 'mkdir -p /bkoscratch/peppermint-wt/vms && cd ~/backotter-work &&
    WEAR_TAG=peppermint:guest setsid -f ./cmp-run.sh --reserve 8 12 env TMPDIR=/mnt/bko-ram \
      ~/backotter-work/peppermint-wt/testvm/make-peppermint.sh peppermint \
      /bkoscratch/rebuild-inputs/peppermint/peppermint_devuan-amd64.iso \
      /bkoscratch/rebuild-inputs/peppermint-rescue/rescue-test.img \
      /bkoscratch/peppermint-wt/vms/peppermint \
      >/bkoscratch/peppermint-wt/make-peppermint.log 2>&1 </dev/null'
```

- `TMPDIR` goes inside the reservation, because cmp-run.sh's `sudo -E`
  drops it.
- The install reaches Devuan's archive through QEMU's user network.
- It ends with `Done: .../peppermint.qcow2`, or `make-peppermint:` and
  the log to read.
- The guest is not published and not registered. It lives only in
  `/bkoscratch/peppermint-wt/vms/peppermint` on that host.

## HoltTest (HoltTest1 from the -wt copy)

**Run pep1 (2026-12-12): PASS.** Guest built on Clementi
(`/bkoscratch/peppermint-wt/vms/peppermint`, the second build; the first fell
into OVMF's shell, fixed in ac8b9f7a), copied to Cinqcent (sha256 checked) and
run there with this branch's bko-holt (594369c11a3a, built from the -wt copy),
`--reserve 15 4`: Clementi's RAM-disk ceiling is 9 GiB. Records:
`cinqcent:/bkoscratch/holttest1d/pep1/peppermint`; Test2 ledger row
`cinqcent-20261212T142116Z-b32bf697`.

- Every phase passed: dump, backup (1.9G), the three refusals and the dry run,
  every load stage, the restored disk booting alone, crypttab's key file and the
  passphrase both opening the volume (the initramfs asked nothing), health, and
  the dumps (0 differences, 8 ignored, of 552 fields).
- fsmeta: 0 differences, 341 from the boot stage: the initrd's content (rebuilt),
  mtimes in `/boot/grub` and `EFI/BOOT` (BOOTX64.CSV, BOOTX64.EFI, grub.cfg,
  grubx64.efi, mmx64.efi: the same five names, contents byte-identical, as shim
  and GRUB weren't upgraded), and `var/log/bko-holt`. No mode change (the initrd
  stays 600), no `EFI/debian` or `EFI/peppermint`.
- ht1 reports the boot state as "unknown init": its boot-state check doesn't
  know Devuan's runit. Not a failure (the same on source and restore). (Since
  2026-12-23 it has a runit branch: `runit`, and a line per service not up.)
- Peak: RAM disk 8.3 GiB, memory 2.5 GiB anon, so ram-sizes.tsv's row would be
  D 10, M 4 (ceil(1.10 x 8.3 + 0.25)); for the main machine's registration.
- **Run pep2 (Chopin, 2026-12-12): PASS**, the same guest copied from Cinqcent
  (sha256 checked) and the same bko-holt, `--reserve 10 4`: every phase as
  pep1's, fsmeta the same 341 boot-stage differences and nothing else, the
  dumps 0 differences of 552 fields, peak 8.3 GiB. Records:
  `chopin:/bkoscratch/holttest1d/pep2/peppermint`; Test2 ledger row
  `chopin-20261212T154002Z-93de3ad8`.

**How ht1.sh finds a guest.** It reads everything from
`$W/vms/GUEST/`, with `W=/home/m/backotter-work` fixed in ht1.sh:
`GUEST.qcow2`, `vm-run-options` (its `--disk`, `--guest-vars`,
`--guest-tpm`; the rest are firmware options for the source's and the
restored boots), `id_ed25519`, and the first of `console-passphrase`,
`zfs-passphrase`, `luks-passphrase`, `luks-keyfile` and `recovery-key`.

- There is no override for another guest dir, and none is needed. ht1.sh
  reads neither the vm-store nor classes.json or the README. It reads
  ram-sizes.tsv only through ram-size.sh, for a note when the reservation
  is smaller than the table's figure.
- `vms/GUEST` is a vm-store link only on a cache host. vm-store's `link`
  replaces only its own links into the store: a real dir, or a link to
  somewhere else, is left alone. `publish --changed` takes only dirs with
  an `image-state` (vm-update's) or named by `--stateless`.
- So a link from `~/backotter-work/vms/peppermint` to the built dir is
  enough. ht1.sh runs from the copy (its `T` is the copy's testvm/:
  vm-run, vm-mount, fsmeta.py, judge.py), under cmp-run.sh `--reserve`,
  with nothing published and nothing registered.
- `ram-size.sh` has no row for the guest and would say D 6, M 4, too small
  for an Xfce install. So the reservation is given by hand: D 15, M 4,
  mx25's row (Xfce on Debian: 12.4 GiB left, so ceil(1.10 x (12.4 + 1.0))).
  That is an estimate, assuming the LUKS1 install is about mx25's size. The
  run's peak replaces it.
- A UEFI source is rebuilt from `rescuer-uefi.qcow2`, which also needs
  `vms/ubuntu26-uefi/id_ed25519`, plus `bin/`'s debs. pick-host checks
  those with `--needs rescuer-uefi --needs debs`.
- If the build host has neither, or not the room, pick the host first and
  build the guest there. Copy the ISO and the rescue image to
  `/bkoscratch/peppermint-wt/inputs/`, not a built guest. A second host
  for the second run builds its own guest the same way.

**This branch's bko-holt** is needed, because the promoted one refuses
`ID=peppermint`. It is built on the host from the copy's `holt/` by
`build-holt.sh linux` (Rust 1.94.1 via rustup, as for every Linux
build):

```
ssh "$H" 'mkdir -p /mnt/bko-ram/peppermint-holt && cd ~/backotter-work &&
  WEAR_TAG=ht1:pep1:build-linux ./cmp-run.sh --reserve 3 4 env TMPDIR=/mnt/bko-ram/peppermint-holt \
    HOLT_SRC=$HOME/backotter-work/peppermint-wt/holt HOLT_OUT=/bkoscratch/peppermint-wt/holt-bin \
    HOLT_LOGS=/bkoscratch/peppermint-wt/holt-logs ~/backotter-work/peppermint-wt/testvm/holttest1d/build-holt.sh linux;
  rm -rf /mnt/bko-ram/peppermint-holt'
```

**The run.** This links the guest and starts ht1.sh, all four phases.
`HT_PORT` is a free by-hand port from 2690 to 2699, and `pep1` is the
run's name:

```
ssh "$H" 'test -e ~/backotter-work/vms/peppermint || ln -sn /bkoscratch/peppermint-wt/vms/peppermint ~/backotter-work/vms/peppermint
  cd ~/backotter-work && WEAR_TAG=ht1:pep1:peppermint HT_PORT=2694 HT_HOLT=/bkoscratch/peppermint-wt/holt-bin/bko-holt \
    setsid -f ./cmp-run.sh --reserve 15 4 sudo -E ~/backotter-work/peppermint-wt/testvm/holttest1d/ht1.sh peppermint pep1 \
    >/bkoscratch/peppermint-wt/ht1-pep1.log 2>&1 </dev/null'
```

Its records end up in `/bkoscratch/holttest1d/pep1/peppermint/`
(`report.txt`, whose last line is `RESULT:`; `logs/`; `dumps/`; the fsmeta
records).

- Like any by-hand ht1.sh run, it writes a HoltTest1 row (rule test1) to
  that host's Test2 ledger. No Test2 cell plans or reads it, since the
  guest isn't in classes.json.
- Remove the `vms/peppermint` link when done, unless the main machine
  publishes the guest.

**The fsmeta/judge comparison** is ht1.sh's verify phase:

- fsmeta.py records the source's and the restored disk's files
  (`src-meta.json.zst`, `dst-meta.json.zst`). `logs/fsmeta-compare.txt` is
  the raw comparison.
- `judge.py fs` holds every path to the source's, except what load's boot
  stage writes by design (`BOOT_STAGE`): `logs/fsjudge.txt`.
- The restored disk then boots alone, the passphrase typed, and is dumped.
  `judge.py` compares the two dumps: `logs/judge.txt`.
- The health and boot-state checks follow (runit's services, via
  `compare/boot-state.sh`).

The user approves `report.txt`, `logs/fsjudge.txt` (its `boot stage
(WHY): N: PATHS` lines say what each rule excused) and `logs/judge.txt`. To run them again on the
records:

```
K=/bkoscratch/holttest1d/pep1/peppermint
python3 testvm/holttest1d/judge.py fs testvm/compare/fsmeta.py $K/src-meta.json.zst $K/dst-meta.json.zst
python3 testvm/holttest1d/judge.py $K/dumps/src.json $K/dumps/dst.json
```

**No judge rule for Peppermint.** What load does to the ESP is already
allowed, narrowly enough:

- `judge.py fs`: `esp_stage` (grub-install writes the source's own loaders)
  allows `EFI/BOOT`'s loaders, `BOOTX64.CSV` and `grub.cfg` new times, and
  the restored packages' bytes, but not a missing file or a mode or owner
  change. So do BOOT_STAGE's rules for `/boot/grub`'s `grub.cfg` and
  modules and `x86_64-efi/core.efi`; `grubenv` may change its times only,
  `device.map` nothing. The initrds, `var/lib/initramfs-tools` and
  `var/log/bko-holt` are covered as for every Debian-like guest.
  debian13-hostile, which is LUKS1 with `/boot` inside and a key file in
  the initramfs, passes under the same rules (cg2).
- `judge.py` (dumps): an ESP file is recorded as path, size and
  `same_as` only. Sizes are ignored
  (`boot.esps.N.contents.files.N.size`), and with `--removable` alone
  `EFI/BOOT`'s files are copies of no other file. A shim or GRUB upgrade
  since the install therefore shows as allowed changes, not DIFFs.
- A judge.py change would re-key every HoltTest cell, because judge.py is
  the holt spec's `judge` input. A per-OS rule that allowed nothing new
  would cost a farm-wide rerun for nothing.

What to watch in the first run, none of it excused:

- The initrds must stay mode 600. The boot stage's update-initramfs runs
  in the restored system with its own `UMASK`; BOOT_STAGE doesn't excuse
  a mode.
- `EFI/BOOT` must hold the same file names as the source's.
- No `EFI/debian` or `EFI/peppermint` may appear, which would be a "new
  file" outside `EFI/BOOT`. The EFI rule would excuse it, so check the
  `boot stage` lines of `logs/fsjudge.txt` and `load.log`'s Peppermint
  note.

**What only the main machine can do** (an OS branch publishes and
registers nothing):

- Build the guest on Chopin's build dir, or take this one, and
  `vm-store publish peppermint` through Chopin.
- Register it:
  - `testvm/rebuild-one.sh`: its recipe, `cmd=(asm $T/make-peppermint.sh
    peppermint "$SRC/peppermint_devuan-amd64.iso"
    $IN/peppermint-rescue/rescue-test.img "$W")`, reserve 8 12, and its
    place in the desktop case list.
  - `testvm/test2/classes.json`: the holt families (1Obscure) and the UEFI
    list.
  - `testvm/test2/holt/spec.json`: an entry like kubuntu2604's: kind
    linux, firmware uefi, harness `nvboot-efivars.sh` and
    `console-boot.py`.
  - `testvm/test2/guest/spec.json`.
  - `testvm/test2/estimates.tsv`: holt and guest rows.
  - `testvm/holttest1d/ram-sizes.tsv`: a row, D 15 and M 4 until
    measured. This is plumbing: it makes the four canaries due.
  - The holttest1d README's 1Obscure row.
  - `testvm/test2/batches/holttest1all.batch`.
  - `testvm/test2/holds.json` until its corpus dump is added
    (`holt/tests/corpus/README.md`).
  - `testvm/janitor-rules.tsv` for `/bkoscratch/peppermint-wt`.

  None of these is inert, because each puts the guest in a plan or a
  batch, so this branch makes none of them.

  **Registered on main 2026-12-23**, held (holds.json): rebuild-one.sh's
  recipe (reserve 8 12) and the desktop case list, classes.json (family
  Obscure and the UEFI list: 115 HoltTest2 sources), holt/spec.json,
  guest/spec.json (118 GuestTest2 guests; pm apt, S-apt, L-grub, K-deb,
  B-lin, M-lin, established false), estimates.tsv (holt as mx25's, guest
  as lubuntu2604's, until measured), holttest1all.batch's Obscure line,
  rescuegrind/img-wide.tsv. `/bkoscratch/peppermint-wt` was already under
  janitor-rules.tsv's `/bkoscratch/*-wt`. Not yet: ram-sizes.tsv's row
  (D 10, M 4, from pep1's 8.3 GiB peak) and the holttest1d README's
  1Obscure row, as testvm/holttest1d/ was another session's that day; the
  vm-store publish through Chopin; then the first HoltTest2 (the hold says
  how) and its corpus dump.

## Real run (the Thinkpad)

**PASS on the A100, 2026-12-13** (driven from Bigfoot; bs1-all row 52).

- Bootstrap from the rescue stick (192.168.68.53) onto S7XMNF0Y787118:
  `BKO-PEPPERMINT-INSTALL-OK` in 4.5 min (03:34-03:38 UTC; the log is
  the drive's `backshot1/peppermint/install-20261213.log`). The disk held
  EasyOS before. First boot: passphrase typed at GRUB, up as "PeppermintOS
  Devuan".
- `stage` (bko-holt 594369c1, HoltTest's), `adopt` (family A, avahi under
  runit), reboot (typed), `preflight` OK, `phase1`:
  peppermint-20261213-035120, 174,559 files, 4.7 GiB, repo 2.0G.
- `plan` and `phase2`: 0 differences (154,005 files, 9,906 dirs, 20,554
  symlinks); the boot stage ran Peppermint's arm (`grub-install --removable
  --no-nvram`, the BOOTX64.EFI copy check, update-grub) and remade the
  firmware's "UEFI OS" entry. The restored system booted from it
  (BootCurrent 0029), passphrase typed at GRUB.
- `verify`: first FAIL on 11 runit-services boot writes only, then, with
  bs1-manifest's runit-services rule (9b088df5), PASS: 184,465 files
  compared, 0 unexpected, `UNLOCK=attended`.

Controller notes (Bigfoot, not fixed here): `thinkpad.local` does not
resolve until adopt starts avahi, so stage and adopt ran with
`BS1_HOST=192.168.68.53`; mybig512 has its own BACKOTTER partition, so
`to-stick` needs a conf with `STICK_SERIAL=FC27186B4E209` (as Alma's run);
`find-rescue` needs `arp` (Bigfoot has no net-tools) and its sweep's
`ping -W 700` is 700 s on Linux, so its two checks were run by hand and
the address saved in `$TMPDIR/backshot1-state/rescue-ip`.

Before the run: bko-holt's support was written (os/peppermint, 2026-12-12,
user-approved) and reviewed.

**The os-release** (`/usr/lib/os-release` in each ISO's live.squashfs,
read 2026-12-12; `/etc/os-release` links to it; base-files owns both, with
no dpkg diversion):

| | Devuan edition | Debian edition |
|---|---|---|
| `PRETTY_NAME` | `PeppermintOS Devuan` | `PeppermintOS Debian` |
| `ID` | `peppermint` | `peppermint` |
| `VERSION_CODENAME` | `excalibur` | `trixie` |
| `VERSION_ID`, `ID_LIKE` | none | none |

`/opt/pepconf/os-release` holds the same lines (ID unquoted, other URLs).
`/etc/debian_version` is 13.5 and `/etc/devuan_version` excalibur.

**What bko-holt now does** (holt/src):

- `osrel.rs`: a row `("peppermint", "", "Peppermint OS (Devuan
  excalibur)")`, beside Devuan 6's, and `peppermint_codename_ok`:
  `ID=peppermint` is taken only with `VERSION_CODENAME=excalibur`
  (`PEPPERMINT_CODENAMES`) and no `VERSION_ID`. The Debian edition
  (trixie), no codename, another codename, or a `VERSION_ID` are refused,
  each with a message. `check_supported` (dump) and load's layout check
  (`load/layout.rs`) both apply it. The Debian edition is not admitted:
  it is untested (systemd, its own ISO).
- `load/commands.rs`: `peppermint` joins `DEBIAN_GRUB_IDS`, so grub.cfg is
  remade by update-grub (as Debian's and Kali's are; it is
  `grub-mkconfig -o /boot/grub/grub.cfg`).
- `load/peppermint.rs` (new) and one boot-stage arm in `commands.rs`
  (`peppermint_grub`). Only GRUB or shim images count, in a directory under
  `EFI/` other than `BOOT`, on GRUB's ESP or in a boot entry on the disk.
  Windows's `bootmgfw.efi` and other loaders don't count. Peppermint's own
  directories are `EFI/peppermint` (pep-grub-tool's `--bootloader-id`) and
  the first word of `GRUB_DISTRIBUTOR` in lower case (Debian grub-install's
  default id).
  - **No directory of Peppermint's or of another system's**, and
    `EFI/BOOT/BOOTX64.EFI` there and Peppermint's own (the installer's
    layout, also beside Windows): load runs `grub-install --target=x86_64-efi
    --efi-directory=/boot/efi --bootloader-id=peppermint --removable
    --no-nvram` in the chroot. Then it checks that `EFI/BOOT/BOOTX64.EFI`
    is a copy of the restored system's own loader: shim (`.signed`, else
    shim's own), else the signed GRUB, else the `core.efi` grub-install
    built. Merely existing would prove nothing, since the restore wrote the
    source's file there first. The comparison runs in the chroot, so
    absolute symlinks resolve in the restored system. Then update-grub with
    os-prober off.
  - **"Peppermint's own" fallback** (review N2): the dump records each ESP
    file's size and, for an EFI binary, the first other file on the ESP it
    is a byte copy of (`same_as`). It does not record contents or hashes.
    So load requires two things:
    - The fallback's copy group, built by following `same_as` links both
      ways and transitively, has no member outside `EFI/BOOT`. Two copies
      of one loader may both point at a third (`EFI/BOOT/AAA.EFI`), so a
      direct link alone would miss the outside copy (review F2).
    - With grub-efi-amd64-signed installed, GRUB's stub `EFI/BOOT/grub.cfg`
      beside the fallback. Debian's grub-install writes it only on its
      signed path (shim, or the signed GRUB). Unsigned, the configuration
      is built into the core image at the fallback path, so no stub is
      asked for (review F1).

    A copy of Windows's `bootmgfw.efi`, a copy of systemd-boot's
    `systemd-bootx64.efi` made by bootctl, or a signed install with no stub
    is a plan problem, since grub-install would overwrite another loader.
    A loader that is no copy of anything on the ESP would still pass when
    a stub `grub.cfg` sits beside it, or on an unsigned system; none is
    known.
    Without this, the generic GRUB step would add an `EFI/debian`
    directory (`bootloader_id`'s default) that the source didn't have.
  - **Another system's GRUB on the ESP** (say `EFI/ubuntu`) and none of
    Peppermint's: a plan problem. `EFI/BOOT` may be either's, and the
    generic step would install into the other system's directory
    (review B1, 2026-12-12).
  - **Peppermint's own directory** (grub-install was run since without
    `--removable`): the generic step, if `bootloader_id` picks that
    directory. If another system's entry ranks first, a plan problem.
  - No NVRAM entry is made for Peppermint. The firmware's own entries have
    no partition, so `efi_entries` skips them. Entries on the disk (OVMF's
    "UEFI Misc Device" for `EFI\BOOT\BOOTX64.EFI`, Windows Boot Manager)
    are made again, as for every OS.
  - `bootloader_id` and `grub_esp` became `pub(crate)` (no change in what
    they do).
- Nothing new for LUKS: load's general handling covers it, as for
  Manjaro's Calamares pattern (`luks1_grub_cryptodisk_boot_inside_needs_a_passphrase`).
  The LUKS1 container is made with its UUID, cipher, key size, payload
  offset, keyslot cost (`--pbkdf-force-iterations`) and volume-key digest
  cost (`luks1-digest`), so crypttab's `luks-UUID` and the stub
  `grub.cfg`'s `cryptomount -u` stay right. GRUB's prompt gets a
  passphrase keyslot: `--key-file luks-UUID=FILE`, else asked for in
  assemble. The restored `/crypto_keyfile.bin` gets its keyslot in the boot
  stage, before `update-initramfs -u -k all`, whose `encrypt_hook` copies
  it into the initramfs. The temporary key is removed.
- `holt/README.md`: the name in its list of supported systems
  (`tests/readme.rs` holds the list to `SUPPORTED`).
- Tests: `osrel::tests::peppermint`; `scenarios/peppermint.rs`
  (`peppermint_guest`, `peppermint_not_removable_only`,
  `peppermint_shared_esp` (Windows with and without its entry, Ubuntu's
  GRUB with and without its entry, Peppermint's and Ubuntu's directories
  in either entry order, a fallback that is a copy of Windows's or
  systemd-boot's loader, directly or through a third copy in `EFI/BOOT`,
  a signed install with no stub `grub.cfg`, an unsigned install with
  none, a `GRUB_DISTRIBUTOR`-named directory),
  `peppermint_load_refuses_other_codenames`). The second also plans the
  same disk with Devuan 6's os-release and checks that everything before
  the boot stage is the same, and that Devuan's boot stage is as before
  (grub-mkconfig, `--bootloader-id=debian`).

**Known limits** (review, 2026-12-12; each fails safe or is unlikely):

- N1: a `GRUB_DISTRIBUTOR` that is a shell expression (Debian's default
  `` `lsb_release -i -s ...` ``) names no directory, so a Peppermint-owned
  `EFI/devuan`, say, counts as another system's: a plan problem.
- N3: `bootloader_id`, the generic step's, picks Windows's directory when
  Windows's entry ranks first and Peppermint has its own directory: a plan
  problem, since that is not one of Peppermint's.
- N4: no fallback loader in the dump's ESP inventory, and no GRUB
  directory: the generic step runs and makes `EFI/debian`, as before this
  change.

**Restore output for other OSes is unchanged:** every new branch is gated
on `ID=peppermint`. The supported-names list in refusal messages gains
the new name.

**Done, in order:**

1. Adversarial review of the `holt/src` changes (High effort): done
   2026-12-12, nothing blocking.
2. A HoltTest guest: `make-peppermint.sh`, built on Clementi 2026-12-12
   ("The farm guest" above), used from the -wt copy unpublished.
3. HoltTest1 of `peppermint` on two hosts, with this branch's bko-holt as
   `HT_HOLT`: PASS, `pep1` (Cinqcent) and `pep2` (Chopin), 2026-12-12
   ("HoltTest" above). The fsmeta/judge comparison needed no new rule: only
   the boot stage's `EFI/BOOT`, `/boot/grub`, initrd and `var/log/bko-holt`
   differences. **Approved by the user on 2026-12-13.**
4. The A100 (BackShot1): PASS 2026-12-13 (above). Its first verify failed
   only on runit-services' boot churn (each started service's
   `usr/share/runit/sv.now/*/.meta/wtime` and
   `etc/runit/override-sysv.d/cups.pkgrunit`), which bs1-manifest now
   excuses on a baseline with `usr/share/runit/sv.now` entries
   (`RUNIT_CHANGED`, `RUNIT_ADDED`: same mode and owner, a new
   `.pkgrunit` only as a regular file).

**Left for the main machine:**

- Publish and register the `peppermint` guest (ram-sizes.tsv D 10, M 4;
  only Chopin and Cinqcent fit). Registered 2026-12-23 and held, all but
  ram-sizes.tsv's row and the holttest1d README's (under "HoltTest" above);
  not published.
- Merge `os/peppermint` into `main` (`--no-ff`). Done (32a6c383).

**Caveat:** base-files owns `/usr/lib/os-release` with no diversion, so a
base-files upgrade from Devuan's archive could put back Devuan's own
(`ID=devuan`, `VERSION_ID=6`). That system is then taken as Devuan 6, and
load's generic GRUB step adds `EFI/debian`. Not seen yet.

Stage `peppermint-bootstrap.sh` and the ISO in `backshot1/peppermint/` on
mybig512, and the keys in `backshot1/keys/`. Then, on the stick, with a
wired network:

```
mkdir -p /mnt/bs1-backup && mount -t ext4 LABEL=bs1-a100 /mnt/bs1-backup
bash /mnt/bs1-backup/backshot1/peppermint/peppermint-bootstrap.sh S7XMNF0Y787118 \
    /mnt/bs1-backup/backshot1/peppermint/peppermint_devuan-amd64.iso \
    /mnt/bs1-backup/backshot1/keys a100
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

- **bko-holt:** written on os/peppermint (see "Real run"). It still needs
  the adversarial review, a HoltTest guest and the fsmeta/judge
  comparison.
- **bs1-adopt `start_runit`** (needed for the rehearsal to pass): Debian's
  and Devuan's runit layout, as under "Open doubts".
- **testvm/janitor-rules.tsv**: the rehearsal's WORK_DIRs and DISK_DIR,
  and the guest's `/bkoscratch/peppermint-wt`.
- **The guest's registration and vm-store publish**: the main machine's
  list under "HoltTest".
- **bs1-all.md and backshot1/README**: a row once the real run is done.
