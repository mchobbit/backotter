# MocaccinoOS v26.12 KDE on the Thinkpad (BackShot1)

2026-12-11. `testvm/realworld/mocaccino-bootstrap.sh` installs MocaccinoOS
v26.12 KDE (`MocaccinoOS-KDE-0.20261201.iso`, sha256
`2b0d871f5e167845ce450e876bb506f5b1c3c53db21484ef522d1ac81c59a895`) on the
A100 from the rescue stick. It lays the disk out the way the ISO's own
installer does when a person picks "Erase disk" and "Encrypt system". That
installer is Calamares 3.4.2 with MocaccinoOS's own `mocaccino` module. The
result is a stock installer-made system for BackShot1.
`mocaccino-bootstrap-qemu.sh` rehearses the install and bs1-adopt in QEMU,
and with TOOLS_DIR BackShot1's backup and bko-holt restore of it
("The restore round").
Unit tests are in `testvm/test2/tests/test_mocaccino_bootstrap.py`.

The script takes the same arguments as kubuntu-bootstrap.sh: `SERIAL ISO
KEYS_DIR HOSTNAME`. It makes the same disk-serial safety checks. It picks the
target disk by serial, refuses a disk that is mounted or holds the stick or
the drive (it has no size check, as kubuntu-bootstrap.sh has none). Before
the wipe it stops if an md array or an LVM volume on the disk also sits on
another disk. It closes or stops the ones that sit only on this disk (crypt,
LVM, md), children first. Each of these checks stops the run if its own
command fails.

MocaccinoOS publishes only a `.sha256` file for the ISO, with no signature.
The pinned sha256 is the only check on the image.

## Sources, and what is unverified

The ISO has not been downloaded (no large downloads in this round). The
replay was written from these sources:

- Calamares v3.4.2 (codeberg): settings, module confs, the Python modules,
  the C++ partition, users, luksbootkeyfile and dracutlukscfg modules.
- kpmcore: the sfdisk backend, fat and luks classes.
- MocaccinoOS's `mocaccino-calamares` settings and `mocaccino` module
  (`main.py`), and its desktop and os-commons repos.
- dracut-ng 112 and `mocaccino-dracut`.

At run time the script checks every fact it relies on against the ISO's own
files, and stops loudly on any difference. The checks cover:

- settings.conf: the exec sequence and the branding.
- The confs of the partition, mount, fstab, unpackfs, bootloader, grubcfg,
  users, displaymanager, machineid, keyboard and services modules. The users
  module's default groups and the service units are compared as lists.
- The `mocaccino` module: its commands and its `luet_packages2remove` list.
- The absence of confs for luksbootkeyfile, dracutlukscfg and hwclock (their
  built-in defaults are used).

Those checks passed on the fetched vendor files (they were run on a copy of
them, 2026-12-11).

**Unverified until rehearsal.** These facts only the ISO itself can confirm.
Where the script depends on one, it checks it and fails loudly. Those marked
**verified** were confirmed on 2026-12-12 from the ISO's own files (its
listing and `rootfs.squashfs`), not yet by a rehearsal:

1. **Verified.** The ISO layout: `/rootfs.squashfs` at its root, which
   unpackfs.conf names as `/tmp/mnt/device/rootfs.squashfs`.
2. **Verified.** `/etc/os-release` says `NAME="MocaccinoOS"`,
   `ID=mocaccinoos` (no `ID_LIKE` line seen).
3. **Verified.** The module path
   `/usr/lib64/calamares/modules/mocaccino/main.py`, where the vendor
   package's build.yaml puts it. The script looks only there.
4. **Verified, 6.18.65.** The kernel's name,
   `/boot/kernel-vanilla-x86_64-6.18.65-mocaccino`, its modules in
   `/usr/lib/modules/6.18.65-mocaccino`, and its initramfs
   `/boot/initramfs-vanilla-x86_64-6.18.65-mocaccino` (`uname -r` is
   `6.18.65-mocaccino`).
5. **Verified.** Plymouth and dracut being installed, which decide `splash`
   and the `rd.luks.uuid=` form of GRUB's command line.
6. **Verified.** The Plasma session file the displaymanager module looks for
   (`plasma.desktop` in `wayland-sessions`), and the absence of
   `/etc/sddm.conf`. `/etc/sddm.conf.d/01gentoo.conf` exists.
7. `chpasswd -c YESCRYPT`, which stands in for the users module's
   `crypt_gensalt` (the script checks both hashes start with `$y$`).
8. `luet uninstall` working offline in the chroot.
9. `mocaccino-dracut --rebuild-all --force` succeeding, and its initramfs
   holding dracut's crypt module, `/etc/crypttab` and `/crypto_keyfile.bin`.
   The installer ignores its exit status; the script checks the result.
10. Whether the initramfs asks for the passphrase a second time.
    - crypttab's key field is `none` (the fstab module runs before
      luksbootkeyfile), and there is no `rd.luks.key=`.
    - So dracut's crypt module likely asks again, behind Plymouth, even
      though the key file is in the image.
11. grub-install embedding `cryptomount -u` in grubx64.efi.
12. grub.cfg's format, from MocaccinoOS's own `10_linux`, which globs
    `/boot/kernel-*`.
13. The NVRAM entry `\EFI\Mocaccino_Linux\grubx64.efi`.
14. sshd_config carrying the `Include /etc/ssh/sshd_config.d/*.conf` line.
    **Verified:** the unit names `sshd.service` and `avahi-daemon.service`
    (both in `/usr/lib/systemd/system`). The Include line is not yet
    checked.
15. The fstab line order the fstab module writes.
16. GRUB's passphrase prompt appearing on OVMF's serial console.
17. bs1-adopt's behaviour on MocaccinoOS. The ISO has `/etc/gentoo-release`
    ("Gentoo Base System release 2.18") but no `/var/db/pkg`; its package
    manager is luet (`/usr/bin/luet`, database `/var/luet/db/luet.db` and
    `/var/luet/db/packages/`). bs1-adopt and bs1-common now have luet
    branches (see "Other repo changes"); how they behave on the installed
    system is for the rehearsal.

## How the script replays the installer

It follows Calamares's exec sequence, in order:

`partition mount unpackfs machineid fstab locale keyboard luksbootkeyfile
dracutlukscfg users displaymanager networkcfg hwclock services-systemd
mocaccino grubcfg bootloader umount`

The tools it runs are the ISO's own: an overlay over `rootfs.squashfs`,
chrooted into, as the live session runs them. The target is mounted where
Calamares mounts it, at the live root's `/tmp/calamares-root-XXXX`.

**Disk** (GPT, UEFI):

| Partition | Start | Size | Type and format | Name and label | Mounted at |
|---|---|---|---|---|---|
| p1 | 2 MiB | 300 MiB | ESP, `mkfs.fat -F32 -I -v` (kpmcore) | none | /boot/efi |
| p2 | after p1 | the rest, its end 4 KiB-aligned | 0FC63DAF, LUKS1 holding ext4 | GPT name `root`; no file system label | / |

- **The root's end:** doAutopartition ends it at `alignEndSectorTo4K(total -
  67)`. On 512-byte sectors that is `e - (e+1) % 8`, where `e = total - 67`.
  On other sector sizes it is `e` itself.
- **LUKS1 on p2:** made with `cryptsetup -s 512 --batch-mode --force-password
  --type luks1 luksFormat`. The mapper is `luks-<UUID>`. ext4 is made with
  `mkfs.ext4 -qF`.
- **Mount options:** mount.conf sets none, so every mount and every fstab
  entry is `defaults`.
- **/etc/fstab:** the ESP (pass 2), `/` (pass 1),
  `/swapfile swap swap defaults 0 0` (a 512 MiB swap file, mode 600), and on
  an SSD a `tmpfs /tmp tmpfs defaults,noatime,mode=1777` line.
- **/etc/crypttab:** `luks-<UUID> UUID=<UUID> none luks`.

**Key file (luksbootkeyfile, dracutlukscfg):**

- `/crypto_keyfile.bin` holds 2048 bytes from urandom, made under umask 077.
- It is added as a second key slot with `cryptsetup luksAddKey`, the
  passphrase on stdin. The script then checks that the file opens the volume.
- `/etc/dracut.conf.d/calamares-luks.conf` holds
  `install_items+=" /etc/crypttab /crypto_keyfile.bin "`.

**Users:**

- Each missing default group is made with groupadd.
- The user is made with `useradd -m -U -s /bin/bash -c NAME NAME`, then
  `usermod -aG` adds the groups, and `chown -R` fixes the home.
- sudoers gets `%wheel ALL=(ALL) ALL` at mode 440.
- The password is yescrypt. root gets the same password.
- `/etc/hostname` and `/etc/hosts` are written as the users module writes
  them.

**Desktop and services:**

- SDDM gets no autologin (users.conf has `doAutologin: false`). The
  module's `set_autologin` still writes `/etc/sddm.conf`'s `[Autologin]`
  section: it removes any `User=` and sets `Session=plasma`. The script
  writes it through Python's configparser, as the module does.
- networkcfg copies the live system's resolv.conf.
- umount copies no log. Calamares 3.4.2's umount module is C++ and ignores
  umount.conf's old `srcLog`/`destLog` keys, and preservefiles is not in the
  exec sequence. So a stock install has no `/var/log/Calamares.log`, and the
  script writes none.
- services-systemd: enable NetworkManager, disable cpupower-frequency-set,
  enable cups, systemd-timesyncd, cronie, yip-boot and cosmic-greeter. All
  are non-mandatory, so failures are only noted.

**The mocaccino module:**

- It writes locale.conf and rewrites locale.gen by the module's own rule,
  then runs locale-gen.
- It copies asound.state, disables vbox, and removes the installer's
  desktop files and `/install-data`.
- It runs `mos config-update` and `luet uninstall -y
  kernel/mocaccino-lts-initramfs`.
- It runs `mocaccino-dracut --rebuild-all --force`. That makes
  `/boot/initramfs-vanilla-x86_64-<V>-mocaccino` with dracut, omitting its
  systemd modules.
- It runs `luet uninstall -y` for mocaccino/live-setup,
  system/mocaccino-calamares, apps/calamares and repository/livecd, then
  env-update.

The script ignores those exit statuses as the module does. It then checks
the initramfs itself (see 9 above).

**GRUB (grubcfg, bootloader):**

- `/etc/default/grub` is rewritten as update_existing_config does:
  - `GRUB_CMDLINE_LINUX_DEFAULT='quiet rd.luks.uuid=<UUID> splash rd.udev.log-priority=3'`.
  - `GRUB_DISTRIBUTOR='Mocaccino Linux'`.
  - `GRUB_ENABLE_CRYPTODISK=y`.
  - The first matching line is replaced in place; keys not found are
    appended.
- `grub-install --target=x86_64-efi --efi-directory=/boot/efi
  --bootloader-id=Mocaccino_Linux --force` is run.
- The fallback copy goes to `EFI/boot/bootx64.efi`.
- `grub-mkconfig -o /boot/grub/grub.cfg` is run with 30_os-prober made
  non-executable meanwhile, then restored.

**SSH, for BackShot1:** the keys from KEYS_DIR go into `authorized_keys` and
the host key. A drop-in `10-backshot1.conf` is added. sshd.service and
avahi-daemon.service are enabled. These are the same additions
kubuntu-bootstrap.sh makes.

At the end the script prints `BKO-MOCACCINO-INSTALL-OK`.

## Hands-free BackShot1: not possible

MocaccinoOS's encrypted install cannot run BackShot1's hands-free cycle.
BackShot1 records it as family A (attended), for one reason:

**GRUB opens `/boot` from LUKS.** `/boot` is on the encrypted root and
`GRUB_ENABLE_CRYPTODISK=y` is set, so GRUB asks for the passphrase before
Linux runs. Nothing on the drive can answer it. bs1-common's
`grub_luks_boot` sees this. bs1-luks's `lk_grub_luks` then puts
`grub_luks_reason`'s text ("GRUB asks for the passphrase of luks-<UUID>
before Linux: /boot is inside LUKS ...") first in the record's reason, and
that makes it family A.

**The initramfs is not what makes it attended, as bs1-luks stands today.**
mocaccino-dracut builds the initramfs without systemd: `-o systemd -o
systemd-initrd -o systemd-networkd -o dracut-systemd`, on its command line
only. But bs1-luks's dracut branch does not see that:

- `lk_dracut_systemd` first asks `lk_current_image` for the running
  kernel's image. That function used to know only `/boot/initramfs-K.img`,
  `initrd.img-K`, `initrd-K`, `initrd-K.img` and the BLS paths.
  MocaccinoOS's image is `/boot/initramfs-vanilla-x86_64-K` (K is
  `6.18.65-mocaccino`), so it found nothing.
- The fallback then needs systemd as init (true: systemd 261) and no
  `omit_dracutmodules` line naming systemd in the dracut confs. MocaccinoOS's
  `/etc/dracut.conf.d/99-mocaccino.conf` omits only `fcoe`. So
  `lk_dracut_systemd` was true, and the dracut branch picked family S.

Without GRUB in the way, bs1-luks would have treated this initramfs as
family S. `lk_current_image` now also knows mocaccino-dracut's name,
`/boot/initramfs-*-$(uname -m)-$(uname -r)`, after its fixed candidates.
`lk_dracut_systemd` then reads that image's dracut modules (`lsinitrd -m`),
finds no `systemd`, and is false. So the dracut branch adds its own family-A
reason after GRUB's: "dracut without its systemd module (rd.luks.key needs
the command line)". The record stays family A, GRUB's reason first.

backshot1's cycle refuses an attended record ("restore it by hand").

**How GRUB cryptodisk was handled before:**

- **Manjaro** (GRUB cryptodisk, LUKS1): the attended run passed on
  2026-11-21 (490571c, c4917fc). The passphrase was typed at GRUB and the
  restore was done by hand. MocaccinoOS would be run the same way.
- **Guix** (family G): bs1-adopt rewrites GRUB to `cryptomount -k` with a
  key file from the drive. That makes Guix hands-free, but Guix's initramfs
  takes the key from GRUB. Guix's family G drive unlock is QEMU-only for now.

**What a hands-free MocaccinoOS would need:** a new family. It would combine
two things:

- GRUB's `cryptomount -k` from the drive, as family G does.
- dracut's crypt module (no systemd in this initramfs) taking
  `rd.luks.key=/backshot1/keys/disk-passphrase:LABEL=mybig512` from the
  command line.

That family would also have to leave the installer's crypttab line and key
slot as they are. It is listed under "Other repo changes" and is not built.

## Rehearsal

**PASS, 2026-12-12, on Chopin** (the fourth run; ISO sha256 checked, rescue
image `backotter-live-linux-dev.20261209.f5c0310`, `cmp-run.sh --reserve 8 12`,
logs in `chopin:/bkoscratch/mocaccino-wt/run{1..4}`). All three boots passed:
the install took 390 s; GRUB asked on the serial console and the volume opened
(slot 0); the layout, fstab, crypttab, key file, dracut conf, GRUB settings,
ESP files, initramfs (`initramfs-vanilla-x86_64-6.18.65-mocaccino`, with the
crypt module and crypttab), user and services matched; no unit failed;
bs1-adopt recorded family A (GRUB's reason first, then dracut's) and a second
run changed nothing; `bs1-verify --unlock` said `UNLOCK=attended`; the
passphrase leaked nowhere. Whether the initramfs asks a second time is still
unknown: the journal has no passphrase line and the typer types blind.

What the earlier runs found, each fixed and committed:

- Run 1: the squashfs has no `/sys`, so the live root's bind mount failed
  (481855c1, which also accepts sshd_config's quoted `Include`, and checks
  the initramfs was really remade).
- Run 2: this OpenSSH's `sshd -T` prints `PermitRootLogin`, mixed case; the
  rehearsals' check matched lower case only (32282433, all rehearsals).
- Run 3: the free-port probe failed on the last boot's TIME_WAIT sockets
  (8876102f, all rehearsals).
- Run 5 (the first restore round, with TOOLS_DIR, 2026-12-12): the backup,
  restore and restored boot worked, but bs1-verify found one unexpected
  change, `var/luet/db/luet.db`; the source probe showed its sha256 and
  mtime changed 11 s into bs1-backup. The writer was bs1-common's
  `luet_packages` (`luet search --installed` on the live database, which
  luet opens read-write), not bko-holt's dump (already on a copy).
  bs1-verify's package list, before its manifest, did the same on the
  restored system. Fixed: `luet_packages` reads a copy, as bko-holt does
  (see "Other repo changes"). The round's checks gained `/run/bs1-luet.*`
  in the probe's copies, bs1-backup's packages.txt listed by luet, and the
  restored luet.db the source's after bs1-verify.
- Run 6 (ab9c7c7f, bko-holt's luet also isolated from the source's tmpdir
  and log): **PASS**, the whole restore round. bs1-verify compared 211,765
  files, none unexpected; the restored volume is LUKS1 on the source's
  UUID with both key slots (the passphrase and `/crypto_keyfile.bin` each
  open it); /boot has the source's one initramfs, remade, with crypt, no
  systemd, crypttab and the key file; the drop-in gone and dracut.conf.d's
  mtime the source's; luet.db unchanged on the source and on the restored
  system; the plan's boot stage in order (luksAddKey, mocaccino-dracut,
  grub-install, cp, grub-mkconfig, efibootmgr). **The restored initramfs
  asks for the passphrase a second time** (SSH answered only after the
  keyboard typed): on the A100 the passphrase is typed twice, at GRUB and
  at Plymouth.
- Run 7 (c5a47675: `--logfile ""`, run_env fails closed, the stale-dir
  cleanup, no luet under `--sysroot`): **PASS**, as run 6; MocaccinoOS's
  real luet accepts `--logfile ""` and still lists 138 packages from its
  copy. Logs: `chopin:/bkoscratch/mocaccino-wt/run{5,6,7}/`.

```
mocaccino-bootstrap-qemu.sh TEST_IMG ISO [TOOLS_DIR] WORK_DIR [PORT]
```

Without TOOLS_DIR (the form the four runs above used) it makes the three
boots below. With it, the restore round follows them (see "The restore
round" below). TOOLS_DIR is the third argument when a fifth follows, or
when a fourth follows that isn't a port number.

It runs on a KVM host from `testvm/pick-host --reserve 8 12 --guest …`, in
`/mnt/bko-ram`, under `cmp-run.sh --reserve 8 12` with
`WEAR_TAG=mocaccino:rehearse` and `DISK_DIR` on `/bkoscratch`. The figures
are estimates, matching alma's and centos's rehearsals, whose guests also
have 8 GiB:

- Memory: QEMU's 8 GiB guest and its overhead.
- The RAM disk (WORK_DIR): the stick's copy, and the fake mybig512 holding
  a copy of the ISO.
- `DISK_DIR`: the 40G NVMe qcow2, which a full KDE install grows. It is
  deleted on a pass.

The script cannot tell whether it runs under a reservation, so the caller
must start it that way. Its SSH port defaults to 2996, which no other
bootstrap rehearsal uses, and `vm()` stops if the port is taken.

```
cd /mnt/bko-ram && WEAR_TAG=mocaccino:rehearse DISK_DIR=/bkoscratch/mocaccino-wt \
  ~/backotter-work/cmp-run.sh --reserve 8 12 ~/backotter-work/mocaccino-wt/testvm/realworld/mocaccino-bootstrap-qemu.sh \
  <rescue test img> <ISO> /mnt/bko-ram/mocaccino-wt
```

The NVMe disk has serial BKOMOCTEST. The drive is a fake
mybig512 (GPT, XFS, 12 GiB), staged as the real one is.

It makes three boots:

- **rescue:**
  - The stick runs mocaccino-bootstrap.sh.
  - It checks `BKO-MOCACCINO-INSTALL-OK` and the teardown: no mounts left,
    no LUKS mapping open, no loop devices, the drive unmounts.
  - It checks the NVRAM entry `\EFI\Mocaccino_Linux\grubx64.efi`.
- **mocaccino** (the disk and the drive, from NVRAM):
  - GRUB's prompt is answered on the serial console by
    `testvm/console-boot.py`.
  - After GRUB's console says `Slot N opened`, `omarchy/type-luks-passphrase.py`
    types the passphrase blind on the keyboard, for the initramfs, if it
    asks.
  - Then it checks the layout, fstab, crypttab, the key file, the dracut
    conf, GRUB's settings, the ESP files, the initramfs, that no installer
    is left, the user, and no passphrase leak.
  - Then bs1-adopt runs twice. The record must be `family=A
    generator=dracut`, with GRUB's reason first, and crypttab must be
    unchanged. The second run must change nothing.
- **mocaccino-nodrive** (the disk alone, typed as above):
  - `bs1-verify --unlock` must say `UNLOCK=attended`.
  - The passphrase must be in no file under /etc, /root, /var/log or /boot.

There is no drive-only boot: family A unlocks nothing from the drive.

### The restore round (QEMU, before the A100)

**Added 2026-12-12, not run yet.** No farm guest has this layout (see
"bko-holt" below), so the user chose to test MocaccinoOS's own bko-holt
restore in QEMU first. With TOOLS_DIR, after the three boots, the
rehearsal hands the installed disk to `backshot1/bs1-qemu.py`, the way
`alma-bootstrap-qemu.sh` does:

- **GUEST_DIR** is `WORK_DIR/bs1-guest`: a link to the NVMe qcow2, the
  rehearsal's client key, the NVRAM the boots left (`uefi-vars.fd`), the
  passphrase as `console-passphrase`, and `vm-run-options` `--uefi
  --no-secure-boot`. Its WORK_DIR is `DISK_DIR/bs1`; the round refuses to
  start without `DISK_DIR`, so its disks never land in the RAM disk. Its port is
  `BS1_PORT` (default 3096, no rehearsal's default), checked free first.
- **bs1-qemu.py** runs `--luks-typed --luks-monitor --luks-grub
  --source-probe WORK_DIR/source-probe.sh`. `--luks-grub` and
  `--source-probe` are new; other guests run as before without them:
  - `--luks-grub`: GRUB's prompt is answered on the serial console
    (console-boot.py). With `--luks-monitor`, the keyboard typer starts
    only once GRUB's console says `Slot N opened`, for the initramfs
    behind Plymouth, as this rehearsal's own typed boots do. The source's
    first boot and the restored boots wait 900 s for SSH, not 420.
  - `--source-probe FILE`: a script run as root on the source before
    `bs1-backup --preflight` and after bs1-backup. Its lines go into the log
    as `probe before:` and `probe after:`.
- **What bs1-qemu.py does with family A.** It runs bs1-adopt,
  `bs1-backup --preflight`, bs1-backup, then the rescue's `bs1-restore`
  onto the same disk and `bs1-verify`, directly over SSH. backshot1's cycle
  is not involved, so its refusal of an attended record ("restore it by
  hand") is unchanged. The preflight's `UNLOCK=attended` makes the restored
  boot typed (`--luks-typed`). bs1-restore passes the drive's passphrase to
  load as `--key-file`, so the plan keeps that keyslot and adds
  `/crypto_keyfile.bin` beside it (no temporary key).

Then the rehearsal checks bs1-qemu.py's log:

- bs1-qemu.py passed; its bs1-adopt said `(LUKS: A)`; the preflight said
  `UNLOCK=attended`; bs1-verify's `files compared:` line, and no
  `unexpected` count above 0; GRUB asked on `console-restored1.log`.
- luet's database (`/var/luet/db/luet.db`): the same sha256 and mtime
  before the preflight and after bs1-backup. No `/run/bko-holt/luet-db.*`
  or `/run/bs1-luet.*` left after bs1-backup.
- The passphrase is in none of bs1-qemu.py's logs.

Then one more boot, **restored-check**: the restored disk and bs1's drive,
on the NVRAM the run left, with bs1-qemu.py's firmware (OVMF without
Secure Boot). GRUB is answered on the console, and nothing is typed on the
keyboard. If root's SSH doesn't answer within 420 s of `Slot N opened`, the
screen is dumped and the keyboard types. Whether the initramfs asked goes
in `restored-check-facts.txt` and the log. It is recorded, not checked
(the open question under "Not settled"). Then it checks:

- / on `luks-<UUID>`, the source's UUID, and `rd.luks.uuid=` on the
  command line;
- `cryptsetup luksDump`: LUKS1, two key slots enabled. The passphrase opens
  the volume (`--test-passphrase`, on stdin), and so does
  `/crypto_keyfile.bin`;
- /boot's `initramfs-*` have the source's names (no new image) and are each
  newer than the source's (remade). Each has dracut's `crypt`, no
  `systemd`, `etc/crypttab` and `crypto_keyfile.bin` (lsinitrd);
- `/boot/Initrd` and `/boot/bzImage` are the source's links;
- `/etc/dracut.conf.d` has no `zz-bko-holt-keep.conf`, and its mtime is the
  source's (as the probe read it before the preflight);
- luet's database is the source's (sha256 and mtime, after bs1-verify's
  package list), and no copy of it is left in /run;
- the passphrase is in no file of /etc, /root, /var/log or /boot;
- from bs1's drive: the run's `layout.json` has
  `boot.initramfs.dracut_key.opens` true for the root's UUID and
  `boot.packages` filled, and the baseline's `packages.txt` has luet's
  `CATEGORY/NAME-VERSION` lines. The newest attempt's `plan.txt` has no problems,
  and its boot stage has, in order: the key file's `luksAddKey`,
  `MOCACCINO_DRACUT` (`mocaccino-dracut --rebuild-all`, given
  `/etc/crypttab /crypto_keyfile.bin`), `grub-install
  --bootloader-id=Mocaccino_Linux`, the fallback's `cp`, `grub-mkconfig`,
  and efibootmgr's `Mocaccino_Linux` entry. No command has `--force`.

The key slots are written down, not checked, so that an old round and a
new one can be compared (`diff` the summary blocks): `luks-source.txt`
(the mocaccino boot, before bs1-adopt; family A changes no key slot) and
`luks-restored.txt` (restored-check), in WORK_DIR. Each has a `#` line,
then `version V`, one `slot N: enabled|disabled iterations=I|-
opens=passphrase|keyfile|passphrase+keyfile|-` line per slot, and
`passphrase: rc=R slot=N|-`, `keyfile: rc=R slot=N|-`. After a blank
line comes the raw output: `cryptsetup open --test-passphrase --verbose`
for the passphrase (`--key-file=-`, on ssh's stdin) and for
`/crypto_keyfile.bin`, then the whole `luksDump` (salts, no key
material). The passphrase must not be in either file (checked).

This covers the plan, keyslot, initramfs and boot items of "What HoltTest
and the judge comparison must show", on a real MocaccinoOS install. It
replaces neither the fsmeta/judge comparison on the other guests nor the
user's approval.

**TOOLS_DIR**: bko-holt from this branch, and rustic-bko. The rehearsal
refuses a bko-holt without `mocaccino-dracut --rebuild-all` in it, which
holt-bin's promoted build lacks. Build it on the amd64 host from the
branch's copy in `~/backotter-work/mocaccino-wt` (rsynced there, never
sync-hosts). Use `build-holt.sh linux`, as holt-bin's builds are made:
static, `+crt-static`, rustup's Rust 1.94.1. The build's target/ goes in
the RAM disk under a reservation:

```
# where the worktree is (~/git/backotter-os-mocaccino), at os/mocaccino's head:
rsync -a --delete --exclude target --exclude .git ~/git/backotter-os-mocaccino/ m@chopin.local:backotter-work/mocaccino-wt/
# on chopin, as m:
mkdir -p /mnt/bko-ram/mocaccino-wt/holt-build /bkoscratch/mocaccino-wt/tools
cd /mnt/bko-ram && WEAR_TAG=mocaccino:build-holt ~/backotter-work/cmp-run.sh --reserve 3 4 \
  env TMPDIR=/mnt/bko-ram/mocaccino-wt/holt-build HOLT_SRC=$HOME/backotter-work/mocaccino-wt/holt \
  HOLT_OUT=/bkoscratch/mocaccino-wt/tools HOLT_LOGS=/bkoscratch/mocaccino-wt/build-holt \
  $HOME/backotter-work/mocaccino-wt/testvm/holttest1d/build-holt.sh linux
rm -rf /mnt/bko-ram/mocaccino-wt/holt-build
cp ~/backotter-work/bko-bin/linux/rustic-bko /bkoscratch/mocaccino-wt/tools/
```

Then the rehearsal, with the restore round:

```
cd /mnt/bko-ram && WEAR_TAG=mocaccino:rehearse DISK_DIR=/bkoscratch/mocaccino-wt/disk \
  ~/backotter-work/cmp-run.sh --reserve 8 12 ~/backotter-work/mocaccino-wt/testvm/realworld/mocaccino-bootstrap-qemu.sh \
  /bkoscratch/mocaccino-wt/img/backotter-live-linux-dev.20261209.f5c0310-amd64.img \
  /bkoscratch/mocaccino-wt/iso/MocaccinoOS-KDE-0.20261201.iso \
  /bkoscratch/mocaccino-wt/tools /mnt/bko-ram/mocaccino-wt
```

**The reserve stays `8 12`.** These are estimates, since the round hasn't
run:

- Memory: bs1-qemu.py's guests have 6 GiB and this script's 8 GiB. They
  run one at a time, so the peak is still one 8 GiB QEMU and its overhead.
- RAM disk (WORK_DIR): the round adds only logs, keys, screendumps,
  the NVRAM copy and bs1-qemu.py's log.
- `DISK_DIR` (`/bkoscratch`, not reserved): bs1-qemu.py's WORK_DIR `bs1/`
  adds about 15–20 GiB:
  - the rescue image's copy (1.2 GiB) and its overlay;
  - the restored disk's overlay, about the install's used size, since the
    restore writes it all again (a KDE install from a 2.6 GiB ISO: about
    7–9 GiB);
  - the drive, a 40G sparse raw with ext4 and its overlay holding the
    rustic repository (compressed: about 4–6 GiB).

  With the first 40G qcow2 (about 7–9 GiB), that is about 25–30 GiB at the
  peak. Chopin's /bkoscratch had 257 GiB free on 2026-12-12. Nothing in
  `bs1/` is deleted by the script: remove `DISK_DIR` after a pass. A
  failure's state is already on /bkoscratch.
- Time: the round adds the backup and the restore of about 8 GiB, four
  more boots (bs1-qemu.py's source, rescue and restored boots, then
  restored-check), and GRUB's slow unlock at each typed boot. Expect about
  45–75 minutes more.

New dirs (`/bkoscratch/mocaccino-wt/{disk,tools,build-holt}` and
`/mnt/bko-ram/mocaccino-wt/holt-build`) fall under janitor-rules.tsv's
`/bkoscratch/*-wt` and `/mnt/bko-ram/mocaccino-wt` rows.

### The key-slot comparison (2026-12-20)

The restore round twice on Chopin, the same ISO and rescue image
(`backotter-live-linux-dev.20261209.f5c0310`), the round's script from
the merged branch (it writes `luks-source.txt` and `luks-restored.txt`):
OLD `run8-old` with bko-holt from 23495d30 (os/mocaccino before the
merge; sha256 bdcee8e4...), NEW `run9-new` with bko-holt from e7dfe175
(31f00d77's MocaccinoOS plans are byte-identical to it). Each round is a
fresh install, so the source's costs differ between them.

| | OLD `run8-old` | NEW `run9-new` |
|---|---|---|
| Round | PASS, 74 checks | PASS, 74 checks (same checks; only UUIDs and times differ) |
| Source slots | 0 passphrase 6335806, 1 key file 3919910 | 0 passphrase 6177178, 1 key file 6213782 |
| Restored slots | 0 passphrase 6335806, 1 key file **6797898** | 0 passphrase 6177178, 1 key file 6213782 |
| The plan's key-file command | `luksAddKey` (no slot, the rescue's benchmark) | `luksAddKey --key-slot=1 --pbkdf-force-iterations=6213782` |
| `luksAddKey` commands | 1 | 1 |

Both put the passphrase in slot 0 at the source's cost (luksFormat) and
the key file in slot 1. The difference is the
key file's cost: OLD's is cryptsetup's benchmark on the rescue, NEW's is
the source's, so NEW's restored header matches the source's slot for
slot. Records: `chopin:/bkoscratch/mocaccino-wt/run{8-old,9-new}/`
(`log`, `state/luks-*.txt`, `state/bs1-plan.txt`).

Rerun on the final code, `run10-new` (bko-holt from 0de660ce, whose
MocaccinoOS plans differ from e7dfe175's only by the boot stage's
plain-file guard around the key file's `luksAddKey`): PASS, 74 checks;
source slot 0 passphrase 6159036, slot 1 key file 6403516; restored the
same, slot for slot; one `luksAddKey --key-slot=1
--pbkdf-force-iterations=6403516`, inside the guard, which took the add
branch. Records: `chopin:/bkoscratch/mocaccino-wt/run10-new/`. **Approved by
the user, 2026-12-20.**

## Real run (the Thinkpad)

**Not done. It waits for the rehearsal.**

On the stick:

```
mkdir -p /mnt/bs1-backup && mount -t ext4 LABEL=bs1-a100 /mnt/bs1-backup
bash /mnt/bs1-backup/backshot1/mocaccino/mocaccino-bootstrap.sh S7XMNF0Y787118 \
    /mnt/bs1-backup/backshot1/mocaccino/MocaccinoOS-KDE-0.20261201.iso \
    /mnt/bs1-backup/backshot1/keys a100
```

Then the Thinkpad boots it, with the passphrase typed at GRUB and possibly
at the initramfs. bs1-adopt is run, and the backup and restore are done by
hand (attended), as with Manjaro.

## Other repo changes MocaccinoOS support needs

Done (2026-12-12; unit tests in `testvm/test2/tests/test_bs1_mocaccino.py`):

- **bs1-adopt:** `pkg_install` has a luet branch for `ID=mocaccinoos`
  (os-release's ID, checked before Gentoo's). It runs `luet install -y`
  with the GENTOO column's names. MocaccinoOS's desktop repository is
  mostly layers (`layers/system-x`, `apps/grub`) whose `provides` list the
  Gentoo packages built into them (`net-misc/openssh`, `sys-apps/dbus`,
  `sys-apps/util-linux`, `dev-lang/python`, `sys-boot/efibootmgr`), and
  luet's solver takes a provided name for its provider. If luet fails,
  adopt stops and says to install the package by hand. The 26.12 KDE
  install already has openssh, python3, util-linux and avahi, and every
  call site asks only for what is missing. efibootmgr, if missing, comes
  the same way (`apps/grub` provides it).
- **bs1-common's package list:** `is_mocaccino` (`ID=mocaccinoos`, or a
  Gentoo release file with luet and no `/var/db/pkg`) comes before the
  Gentoo branch. It lists `luet search --installed --quiet .`, which reads
  only luet's system database, offline, as `CATEGORY/NAME-VERSION` lines.
  Since run 5, never on the system's database: `luet_db` finds luet.db as
  bko-holt's `luet_db` does, `luet_packages` copies it into a new mode-700
  `/run/bs1-luet.XXXXXX` and runs luet with `--system-dbpath` on the copy
  and `--system-target /`. luet's other writes go there too (luet's
  master: `TMPDIR`, `LUET_SYSTEM__TMPDIR_BASE` (which luet removes at its
  end; by default `$TMPDIR/tmpluet`), `LUET_SYSTEM__PKGS_CACHE_PATH`
  (master's setCachePath joins even an absolute one to the database path,
  so `$t/db/$t/cache`: inside the directory all the same),
  `LUET_LOGGING__ENABLE_LOGFILE=false` with `LUET_LOGGING__PATH` there,
  `LUET_NOLOCK=true`), and `--logfile ""` turns the log file off on the
  command line too, for a luet that ignores the env (one without that
  flag fails, and lists nothing). The directory goes on every exit. Without the
  database, the copy or a luet that succeeds: "luet listed no installed
  packages".
  Gentoo's branch no longer fails without `/var/db/pkg`; it prints a line
  that says so.
- **bs1-luks `lk_current_image`:** knows mocaccino-dracut's
  `/boot/initramfs-<type>-<arch>-K`, so `lk_dracut_systemd` is false for
  this systemd-less initramfs (see "Hands-free BackShot1").
- **testvm/janitor-rules.tsv:** `/mnt/bko-ram/mocaccino-wt`, listed only.
  A failure's state and DISK_DIR's NVMe image go to
  `/bkoscratch/mocaccino-wt`, which `/bkoscratch/*-wt` covers.

Not made:

- **bs1-luks and bs1-common:** a new family for GRUB cryptodisk plus dracut
  without systemd, as described under "Hands-free BackShot1". Only if the
  user wants MocaccinoOS hands-free.
- **bko-holt:** made on `os/mocaccino` (2026-12-12, see "bko-holt"
  below); it waits for the user's approval with HoltTest and an
  fsmeta/judge comparison, since it changes restore output.
  - **The key file's key slot, combined with Linux Lite's (merge of
    `origin/main`, 2026-12-20).** os/linuxlite's fix (docs/design/linuxlite.md,
    "The key file's key slot"; layload.md, "Keys follow the original
    system") also restores this slot: its dump records `content.key_files`
    (`/crypto_keyfile.bin`, the slot it opened, LUKS1's iterations) by
    `cryptsetup open --test-passphrase`, and load puts the key file back
    in that slot at that cost. Both reach load through the same
    `encrypt_hook_key` / `untabbed_key` path, so a container gets one
    key-file slot, one `luksAddKey` (see "The key file's keyslot" below
    for which record decides what). MocaccinoOS's comparison ran on this
    combination: see "The key-slot comparison (2026-12-20)" below.
    **Approved by the user, 2026-12-20.**
- **testvm/realworld/backshot1 README and docs/design/bs1-all.md:** a row for
  MocaccinoOS (attended, family A) once the real run is done.
- **Optional:** a Test2 guest (`mocaccino2612`) and its spec.json entries,
  if the user wants it in the farm.

## bko-holt

Made on `os/mocaccino` (2026-12-12), and revised the same day after an
adversarial review (see "Review fixes"). Unit tests only so far
(`holt/src/scenarios/mocaccino.rs`, `holt/src/load/mocaccino.rs`,
`holt/src/keyboard.rs`); no HoltTest, no judge comparison, no A100 run yet.

(Merged into main's line early, 2026-12-25: main's own forms are kept
where it had newer ones. The dump tries the key file on a private copy of
the header, `lukscopy`; the boot step checks the restored file with
`bko-holt key-path --expect`; a key slot a token holds is no warning in
the record, as on main; luet is one of `boot::PackageDb`'s databases; and
`dracut_key` is recorded on `keyboard::DRACUT_KEY_SYSTEMS` only.)

**What changed.**

- **Detection.** `SUPPORTED` has `("mocaccinoos", "*", "MocaccinoOS")`
  (rolling, no `VERSION_ID`). `boot::is_mocaccino` reads os-release's
  `ID=mocaccinoos`. `is_gentoo` (baselayout's `/etc/gentoo-release`) is now
  false on MocaccinoOS: the os id wins. So a MocaccinoOS dump has no Gentoo
  fields (`installkernel`, `evidence`, `lib_modules_initrd`), and load never
  takes Gentoo's arm for it. A disk that says `ID=gentoo` is still Gentoo.
- **Packages.** `boot.packages` come from luet: `luet search --installed
  --quiet .` (as bs1-common lists them), each `CATEGORY/NAME-VERSION` line
  split at the last dash a digit follows, the name bare as Portage's are.
  luet opens its bolt database read-write (storm/bbolt, mode 0600) and
  makes directories beside it, so the dump never points it at the
  source's. As root only, it copies the database file
  (`system.database_path` of /etc/luet/luet.yaml, else /var/luet/db or
  /var/cache/luet, each with `luet.db`) into a new mode-700 directory
  `/run/bko-holt/luet-db.PID`, runs luet with `--system-dbpath` that
  directory and `--system-target /`, and removes the directory (on a panic
  too; a killed dump's `luet-db.PID`, its PID gone, is removed by the next
  listing). luet's other writes go there too, by the env bs1-common's
  `luet_packages` sets (`TMPDIR`, `LUET_SYSTEM__TMPDIR_BASE`,
  `LUET_SYSTEM__PKGS_CACHE_PATH`, `LUET_LOGGING__PATH`, log off,
  `LUET_NOLOCK`; `boot::luet_env`), and `--logfile ""` on the command line.
  The cache path set is DIR/cache, but luet's master joins even an
  absolute one to its database path (setCachePath tests the empty
  `cachepath`, not the setting, for `IsAbs`), so it is really
  DIR/run/bko-holt/luet-db.PID/cache: inside DIR either way. luet runs only
  through `Runner::run_env`, which fails closed (a runner that can't set
  the env runs nothing). Without root, under `--sysroot` (which runs no
  command: nothing is copied into the dumped tree, no `run/bko-holt` made
  there), without luet installed, without the database, or when luet
  fails: no packages, and the dump goes on. The stick's dump, chrooted
  into what `source open` mounted, has the stick's /run bound in, so the
  copy is never on the source. load uses packages for little here (only informational on
  this OS).
- **Initramfs generator.** The dump says `generator: dracut` on
  MocaccinoOS, whatever luet calls its package, and records
  `boot.initramfs.mocaccino_dracut` (whether `/usr/bin/mocaccino-dracut`
  is there) and, with `/etc/mocaccino-dracut.conf` there,
  `boot.initramfs.mocaccino_dracut_conf`: which of the script's variables
  the file names (see below), `source` where it sources a file or runs
  eval, null when it can't be read.
- **The initramfs remake** (`MOCACCINO_DRACUT` in
  `holt/src/load/commands.rs`, the arm in `holt/src/load/mocaccino.rs`).
  The boot stage runs `mocaccino-dracut --rebuild-all` in the chroot,
  without `--force` (see the settled facts). It never writes
  `/boot/initramfs-<V>.img`.
  - Before it runs, the script reads each restored
    `/boot/initramfs-TYPE-ARCH-K` that has its `/boot/kernel-TYPE-ARCH-K`.
    The kernel modules still in the tree and the resume module go into a
    drop-in, `/etc/dracut.conf.d/zz-bko-holt-keep.conf`, as KaOS's step does,
    since mocaccino-dracut takes no dracut arguments. With two kernels, only
    the modules `modinfo -k` finds for both are kept. An image's
    `etc/cmdline.d/95resume.conf` (host-only dracut's `resume=`) goes in
    as `kernel_cmdline+=" ... "` (dracut writes it to
    `etc/cmdline.d/01-default.conf`); the images must agree on it, and it
    must be letters, digits, spaces and `=/:._,+-`, else the step fails
    before anything runs. The drop-in is removed after, and
    dracut.conf.d gets its mtime back.
  - After, each image must be newer than before. It must also still hold
    what the restored one held of dracut's `crypt` module, `etc/crypttab`,
    the key file `install_items` carries (`crypto_keyfile.bin`, only when
    it was there at the dump) and each word of its 95resume.conf (in
    95resume.conf or 01-default.conf), as lsinitrd shows them. And /boot
    must have no `initramfs-*` it hadn't before the run. Otherwise the
    step fails.
  - The plan refuses MocaccinoOS when the dump found no mocaccino-dracut,
    no kernel in /boot with its image, an /etc/mocaccino-dracut.conf that
    names `MOCACCINO_INITRD_DIR`, `MOCACCINO_INITRD_PREFIX`,
    `MOCACCINO_KERNEL_PREFIX`, `MOCACCINO_INITRD_SUFFIX`,
    `MOC_DEFAULT_KTYPE` or `MOC_ARCH` (or sources a file, or can't be
    read), or a key file path with white space or one of `* ? [ ] | \`.
    A conf that names only `MOCACCINO_DRACUT_COMMON_ARGS` (dracut's
    arguments) is a note: mocaccino-dracut runs with them as the source's
    did, and the checks after hold.
- **The key file's keyslot.** The dump records
  `boot.initramfs.dracut_key`, the dracut counterpart of pearOS's
  `encrypt_key`. It holds the key file `install_items` carries
  (`/crypto_keyfile.bin`, or `rd.luks.key=`'s path when no key device is
  named), whether it was there, the `rd.luks.uuid=` UUIDs of the boot
  entries' command lines, and `opens`: for each of those containers whose
  LUKS device the dump finds (the one device under its open dm-crypt
  mapping, else `/dev/disk/by-uuid/UUID`) and crypttab gives no key as
  load reads it, whether the key file opened it. A container crypttab
  gives a key by load's rule (the line named as its open mapping, or
  `UUID=` it: `load::layout::crypttab_line`, which load's
  `Layout::crypttab_entry` uses too) is left out and nothing is tried
  there (load's crypttab steps cover it). A line naming the device
  another way (`cryptroot /dev/vda2 KEY`) isn't load's line for it: the
  container is tried, though the record of key files (which reads
  crypttab by the line's resolved device) tried nothing there, and load
  adds the key file's keyslot from that answer. A key file that isn't
  plain (`lukskeys::plain_file`, the record's rule: a symbolic link on
  its path, empty, over 8 MiB) is tried nowhere: null for each container,
  a dump warning saying why, and no keyslot. That is the answer of the dump's one `cryptsetup open
  --test-passphrase --verbose --key-file=FILE DEVICE` of that file on
  that device (`lukskeys::test_key`), which the record of key files
  (`content.key_files`, below) asked first: one cryptsetup run, one
  answer for both (fix of 2026-12-20; before it, `opens` had a test of
  its own, without `--verbose`, that took a timeout or exit 1 for false).
  It is run only as root, not under --sysroot, with the file there, stdin
  null. A token must not be the evidence: the dump reads the device's
  LUKS header first (unless the record already tried the file there:
  its answer, no header read), and a LUKS2 header where a token
  (systemd-tpm2) holds a key slot is tried with
  `--disable-external-tokens`. true: exit 0 naming a key slot no token
  holds (LUKS1, as MocaccinoOS has, and LUKS2 where no token holds a
  key slot: exit 0 alone). false: exit 2. null, tried and the answer unknown:
  anything else (a token's slot, no slot named beside a token, exit 1, an
  argon2 slot out of memory, the time limit, a header the dump can't
  read), with a dump warning saying why.
  `install_items` is read as dracut reads its configuration:
  /etc/dracut.conf, then the `*.conf` of /etc/dracut.conf.d and
  /usr/lib/dracut/dracut.conf.d sorted together by name (dracut's
  `sort -Vu`), an /etc file shadowing the /usr/lib one of its name, `=`
  starting over and `+=` adding.
  - load gives that keyslot back as it does pearOS's, for each container
    crypttab gives no key file, that an `rd.luks.uuid=` names by its LUKS
    UUID, under /, and that `opens` says the key file opened. dracut opens
    every `rd.luks.uuid=` container, so there is no one-container rule
    (mkinitcpio's stays as it was). A container the key file didn't open
    gets a note and no keyslot. One whose answer is null gets a note that
    the dump tried and the answer isn't known (the dump's warnings say
    why), and no keyslot. A dump without `opens` (made before it, or
    without root or cryptsetup, or under --sysroot) gets a note and no
    keyslot: the conservative choice, since the source may have had none.
    No keyslot count stands in for the evidence any more: where `opens`
    says false or null, a record naming the file (a dump that disagrees
    with itself) doesn't add it either.
  - The container is made with a temporary key. `assemble` asks for a new
    passphrase and adds it beside the temporary key. `boot` adds the
    restored `/crypto_keyfile.bin` and then removes the temporary key.
    With `--key-file`, its key stays and the key file joins it.
  - The restored header then has the passphrase and the key file, as the
    source had. The slot numbers differ (layload.md): without `--key-file`,
    slot 0 is empty, slot 1 the passphrase, slot 2 the key file.
  - Before this change the restore made the passphrase's keyslot only.
    That was the fidelity gap.
  - With Linux Lite's record too (`content.key_files`, from a dump by a
    bko-holt with both changes, merged 2026-12-20): `dracut_key` still
    says which file and container (`HookKey::Add`), and the record names
    the same file, so `untabbed_key` takes it once, with the recorded
    slot and cost. luksFormat's temporary key goes to the highest slot
    (LUKS1: 7), the new passphrase to the lowest other (0), and `boot`
    adds the key file with `--key-slot=1 --pbkdf-force-iterations=N` (the
    source's slot and iterations), then removes the temporary key: slots
    0 and 1, as the source had. Without the record (an older dump), as
    above: slots 1 and 2. A record that names another file, or a
    `dracut_key` without `opens`, falls to the record's own rules
    (load/lukskeys.rs); with `opens` false or null for dracut's file, the
    record's other files only, and the plan's note on dracut's file is
    the refusal's (never "add it by hand").
  - The record's candidates include dracut's file (fix after the merge,
    2026-12-20). With `rd.luks.key=/etc/keys/root.key` in `install_items`
    and a `/crypto_keyfile.bin` that opens the container too, the record
    has both, each with its slot. `untabbed_key` takes dracut's file (the
    one the initramfs uses) with its recorded slot and cost.
    `/crypto_keyfile.bin` gets a note (add it by hand). Before the fix,
    dracut's file was not tried, so the record had only
    `/crypto_keyfile.bin`, it took the initramfs's slot, and a note said
    wrongly that dracut's file was not among the files that opened it.
    MocaccinoOS's own case (no `rd.luks.key=`) is unchanged: the file is
    `/crypto_keyfile.bin` either way.
  - It applies to any dracut system with this layout, not only MocaccinoOS
    (a Calamares + dracut install with crypttab `none` and
    `/crypto_keyfile.bin` in `install_items`, such as EndeavourOS or
    Garuda encrypted the same way), but only ever adds a keyslot the
    source's key file provably opened. A crypttab that names the key file
    (Manjaro's style, gentoo-systemd's) is unchanged: crypttab's own path.
- **GRUB: nothing new.** format keeps the LUKS UUID (`--uuid=`), so
  `rd.luks.uuid=` and the GRUB image's `cryptomount -u` stay true. The
  generic UEFI GRUB arm does the rest:
  - `grub-install --target=x86_64-efi --efi-directory=/boot/efi
    --bootloader-id=Mocaccino_Linux --no-nvram`, the id from the NVRAM
    entry. `GRUB_ENABLE_CRYPTODISK=y` is as restored, so the new image
    embeds `cryptomount` again.
  - The fallback copy `EFI/boot/bootx64.efi` is renewed with `cp`, because
    the dump's ESP inventory has it as a copy of `grubx64.efi`.
  - `grub-mkconfig -o /boot/grub/grub.cfg` runs with os-prober off.
  - efibootmgr makes the `Mocaccino_Linux` entry with
    `\EFI\Mocaccino_Linux\grubx64.efi`.
  - The source's `--force` isn't passed; an EFI install doesn't need it.

**Settled from mocaccino-dracut's source** (the ISO's
/usr/bin/mocaccino-dracut, read, not run):

- It sources `/etc/mocaccino-dracut.conf` if there, then defaults
  `MOCACCINO_DRACUT_COMMON_ARGS` (`-H -q -f -o systemd -o systemd-initrd
  -o systemd-networkd -o dracut-systemd`), `MOCACCINO_INITRD_DIR`
  (/boot), `MOCACCINO_INITRD_PREFIX` (initramfs),
  `MOCACCINO_KERNEL_PREFIX` (kernel), `MOCACCINO_INITRD_SUFFIX`
  (mocaccino), `MOC_DEFAULT_KTYPE` (vanilla) and `MOC_ARCH` (`uname -m`)
  with `${VAR:-default}`. Hence the plan's refusal above.
- `--rebuild-all` builds only `/boot/kernel-*-mocaccino` kernels: for
  each, the version after `kernel-TYPE-ARCH-`. A version with no
  `initramfs-*-mocaccino` image is skipped ("No image with version V
  found") unless `--force`, which then takes `MOC_DEFAULT_KTYPE` as its
  type and makes `initramfs-vanilla-ARCH-V-mocaccino`, a file the source
  didn't have. So load drops `--force`; the dracut arguments have `-f`
  already, and a kernel with an image is rebuilt under its own type.
- It never touches `/boot/Initrd` or `/boot/bzImage`: those links are
  restored as they were, and still name the remade image and its kernel.
- It swallows each kernel's dracut failure ("Something is wrong with
  kernel V but I go ahead") and exits 0. So the checks after it (newer,
  crypt, crypttab, the key file, resume=, no new image) are the only
  guard.

**What HoltTest and the judge comparison must show.**

- The plan of a real MocaccinoOS dump shows all of these:
  - `boot.initramfs.dracut_key.opens` true for the root's LUKS UUID;
  - a temporary key and the new passphrase in `assemble`;
  - in `boot`, in order: the key file's `luksAddKey` and the temporary
    key's removal, `MOCACCINO_DRACUT` with `/etc/crypttab
    /crypto_keyfile.bin` (and `mocaccino-dracut --rebuild-all`, no
    `--force`), grub-install with `Mocaccino_Linux`, the fallback `cp`,
    grub-mkconfig, efibootmgr;
  - `boot.packages` filled (luet ran on the copy), and on the source
    `/var/luet/db/luet.db` unchanged (its mtime and sha256 before and
    after the dump) and no `/run/bko-holt/luet-db.*` left;
  - no problems.
- After the restore, `cryptsetup luksDump` shows two active keyslots. The
  passphrase opens the volume, and so does `/crypto_keyfile.bin`.
- `/boot/initramfs-vanilla-x86_64-<V>-mocaccino` is remade, and /boot has
  no `initramfs-*` the source hadn't (no `/boot/initramfs-<V>.img`, no
  image for a kernel that had none). The image's `lsinitrd` shows
  `crypt`, no `systemd`, `etc/crypttab` and `crypto_keyfile.bin`; with a
  swap partition, the source image's resume= on its command line.
  `/boot/Initrd` and `/boot/bzImage` are the source's links.
- `/etc/dracut.conf.d` has no `zz-bko-holt-keep.conf`, and its mtime is
  the source's.
- The restored machine boots: GRUB asks once. Whether the initramfs asks
  again is the open question below.
- fsmeta/judge, old bko-holt against new, on guests that aren't
  MocaccinoOS: no difference. These must be in it:
  - **gentoo-systemd** (the one non-MocaccinoOS guest the user's judge
    comparison must include): dracut, LUKS2 opened at boot by
    `rd.luks.uuid=`, a key file in `install_items`
    (`/etc/cryptsetup-keys.d/cryptroot.key`) that crypttab names. It runs
    the new `dracut_conf` reading and `dracut_key`, and must get no
    `dracut_key` field (the key file isn't /crypto_keyfile.bin and no
    `rd.luks.key=` names it) and an unchanged plan;
  - a dracut guest without LUKS: endeavouros or garuda (Calamares +
    dracut, not encrypted), fedora44;
  - ubuntu26-luks and debian13-stack (not dracut), and pearOS's
    mkinitcpio path in the unit tests (`encrypt_hook_key_pearos`, the
    pearOS scenario), which must be byte-identical.
- No farm guest has the layout the new keyslot path is for (dracut,
  crypttab `none`, `/crypto_keyfile.bin` in `install_items`,
  `rd.luks.uuid=`): the testvm/test2/holt/spec.json guests with LUKS are
  debian13-hostile, elementary8-luks, kubuntu2604, pikaos4-luks,
  guix15-luks, guix15-lvm and gentoo-systemd, none of them that; the
  endeavouros and garuda guests (make-arch.sh --live) aren't encrypted.
  OpenMandriva's Calamares has it (test_openmandriva_bootstrap.py), but
  only as a realworld bootstrap, not a farm guest. So only the
  MocaccinoOS run itself exercises `Add` on real hardware.

**Judge comparison** (2026-12-12, run `mocj1`): HoltTest1 (`ht1.sh`, all
phases, judge.py and fsmeta) with this branch's bko-holt `bdcee8e4d0a9`
(built from c5a47675) and rel18's rustic-bko, from a `mocaccino-wt` copy:
`endeavouros` and `ubuntu26-luks` on Cinqcent, `gentoo-systemd` on Czerny,
`fedora44` on Copland, `debian13-stack` on Cage: **all five PASS**.
gentoo-systemd (dracut, LUKS, `rd.luks.uuid=`, an install_items key file
crypttab names): fsmeta 0 differences outside the boot stage, and neither
of its dumps has a `dracut_key` field. Reports in
`/bkoscratch/holttest1d/mocj1/` on each host. Waiting for the user's
approval of the restore-output change. **Approved by the user,
2026-12-12**, on these results and the QEMU restore round (runs 6, 7).

**Review fixes** (2026-12-12, adversarial review of e6e10581):

- `--force` dropped (it made an image for an imageless kernel); the
  script fails the step on any new /boot/initramfs-*.
- The keyslot only on evidence (`opens`), per container, no keyslot-count
  guess; no one-container rule for dracut; an older dump adds none.
- `/etc/mocaccino-dracut.conf` recorded and refused when it can move or
  rename the images.
- Key paths with white space or `* ? [ ] | \` refused at plan time; the
  key file in the image check only when it was there at the dump.
- dracut's configuration read in dracut's own order (`dracut_conf`).
  `with_dropins` is unchanged for its other callers; its dracut caller in
  keyboard.rs (`initramfs_prompt`, whether a drop-in omits i18n) has the
  same flaw (no /etc-over-/usr/lib shadowing, no merged sort), left as it
  is and reported.
- luet reads a private copy of its database, never the source's.
- resume= carried through the drop-in and checked.

**Review fixes** (2026-12-20, adversarial re-review of ee3c1435):

- One test of a key file per device (`lukskeys::test_key`, kept in
  `Sys`): the record of key files and `dracut_key.opens` read the same
  answer, with the same rules (above), so they can't disagree, and an
  argon2 header is tried once. A timeout or exit 1 on LUKS1 is null now,
  never false.
- `opens` null means "tried, not known" (a dump warning says why); load's
  note says so, and no record of the file adds it by a keyslot count
  where `opens` is false or null.
- `dracut_key` under --sysroot has no `opens` (no command runs).
- Second re-review (2026-12-20): `opens` leaves out a container crypttab
  gives a key and runs nothing there, as the record (main ran no
  cryptsetup on such systems: OpenMandriva, EndeavourOS); the record's
  kept answer is read before the LUKS header; `--disable-external-tokens`
  and the no-slot refusal again only where a token holds a key slot, as
  on main; with `opens` false or null and another recorded file added,
  the refusal's note is in the plan, and no note asks to add dracut's
  file by hand.
- Third re-review (2026-12-20): `opens` leaves out a container for a
  crypttab key by load's rule (`load::layout::crypttab_line`: open name
  or `UUID=`), not the record's (resolved device): with crypttab
  `cryptroot /dev/vda2 KEY` and the root open as `luks-UUID`, the dump
  tries the key file again and load adds its keyslot (as e7dfe175 did),
  instead of a note saying the dump didn't try. A dracut key file that
  isn't plain (`lukskeys::plain_file`) runs no cryptsetup: null, a
  warning, no keyslot. The boot step's regular-file guard covers
  dracut's key file recorded or not (before: recorded files only), so
  MocaccinoOS's plans from a dump without `content.key_files` differ
  from 31f00d77's by that guard alone. An `opens` without
  the container (device not found) gets its own note.
- `untabbed_key` prefers dracut's `install_items` file only; mkinitcpio's
  plans take the record's first file, as on main.
- MocaccinoOS's own plans (LUKS1, no token, /crypto_keyfile.bin, no
  `rd.luks.key=`) are unchanged, and so are Linux Lite's and pearOS's.

**Not settled.**

- **luet's listing.** That `luet search --installed --quiet .` prints
  `CATEGORY/NAME-VERSION` comes from bs1-common, not from a holt run on
  the machine; nor has the copy (`--system-dbpath`, `--system-target`)
  been run on it. luet may still make its temporary directory under
  $TMPDIR or /tmp (its garbage collector's `tmpluet`), and a luet.yaml
  that turns on its log file would write it; neither is the database.
  bs1-common's copy (run 5) and bko-holt's dump both point them into
  their own directory (by luet's master, every command ends by removing
  `system.tmpdir_base`, `/tmp/tmpluet` by default, and logs to
  `/var/log/luet.log` if luet.yaml enables it). Whether MocaccinoOS's
  luet release reads these `LUET_*` variables as master does is unverified.
- **Does the initramfs use the key file?** dracut's crypt module without
  systemd, with crypttab's key field `none` and no `rd.luks.key=`, likely
  asks for the passphrase. The key file would then sit in the image
  unused. The rehearsal could not tell (the typer types blind). The
  restore round's restored-check boot types nothing on the keyboard at
  first, so it records the answer (not a check). The
  keyslot is restored either way, since the source had it.
- **An image with no kernel beside it** isn't checked (mocaccino-dracut
  ignores it too).
