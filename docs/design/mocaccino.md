# MocaccinoOS v26.12 KDE on the Thinkpad (BackShot1)

2026-12-11. `testvm/realworld/mocaccino-bootstrap.sh` installs MocaccinoOS
v26.12 KDE (`MocaccinoOS-KDE-0.20261201.iso`, sha256
`2b0d871f5e167845ce450e876bb506f5b1c3c53db21484ef522d1ac81c59a895`) on the
A100 from the rescue stick. It lays the disk out the way the ISO's own
installer does when a person picks "Erase disk" and "Encrypt system". That
installer is Calamares 3.4.2 with MocaccinoOS's own `mocaccino` module. The
result is a stock installer-made system for BackShot1.
`mocaccino-bootstrap-qemu.sh` rehearses the install and bs1-adopt in QEMU.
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

```
mocaccino-bootstrap-qemu.sh TEST_IMG ISO WORK_DIR [PORT]
```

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

## Real run (the Thinkpad)

**Not done. It waits for the rehearsal.**

On the stick:

```
mkdir -p /mnt/bs1-backup && mount LABEL=mybig512 /mnt/bs1-backup
bash /mnt/bs1-backup/backshot1/mocaccino/mocaccino-bootstrap.sh S7XMNF0Y787118 \
    /mnt/bs1-backup/backshot1/mocaccino/MocaccinoOS-KDE-0.20261201.iso \
    /mnt/bs1-backup/backshot1/keys thinkpad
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
- **testvm/realworld/backshot1 README and docs/design/bs1-all.md:** a row for
  MocaccinoOS (attended, family A) once the real run is done.
- **Optional:** a Test2 guest (`mocaccino2612`) and its spec.json entries,
  if the user wants it in the farm.

## bko-holt

Made on `os/mocaccino` (2026-12-12). Unit tests only so far
(`holt/src/scenarios/mocaccino.rs`, `holt/src/load/mocaccino.rs`); no
HoltTest, no judge comparison, no A100 run yet.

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
  Nothing when luet fails. load uses packages for little here (only
  informational on this OS).
- **Initramfs generator.** The dump says `generator: dracut` on
  MocaccinoOS, whatever luet calls its package, and records
  `boot.initramfs.mocaccino_dracut` (whether `/usr/bin/mocaccino-dracut`
  is there).
- **The initramfs remake** (`MOCACCINO_DRACUT` in
  `holt/src/load/commands.rs`, the arm in `holt/src/load/mocaccino.rs`).
  The boot stage runs `mocaccino-dracut --rebuild-all --force` in the
  chroot. It never writes `/boot/initramfs-<V>.img`.
  - Before it runs, the script reads each restored
    `/boot/initramfs-TYPE-ARCH-K` that has its `/boot/kernel-TYPE-ARCH-K`.
    The kernel modules still in the tree and the resume module go into a
    drop-in, `/etc/dracut.conf.d/zz-bko-holt-keep.conf`, as KaOS's step does,
    since mocaccino-dracut takes no dracut arguments. With two kernels, only
    the modules `modinfo -k` finds for both are kept. The drop-in is removed
    after, and dracut.conf.d gets its mtime back.
  - After, each image must be newer than before. It must also still hold
    what the restored one held of dracut's `crypt` module, `etc/crypttab`
    and the key file `install_items` carries (`crypto_keyfile.bin`), as
    lsinitrd lists them. Otherwise the step fails.
  - The plan refuses MocaccinoOS when the dump found no mocaccino-dracut,
    or no kernel in /boot with its image.
  - Not carried: the images' `95resume.conf`. The installer swaps on
    `/swapfile`, and host-only dracut writes no `resume=` for a swap file.
- **The key file's keyslot.** The dump records
  `boot.initramfs.dracut_key`, the dracut counterpart of pearOS's
  `encrypt_key`. It holds the key file `install_items` carries
  (`/crypto_keyfile.bin`, or `rd.luks.key=`'s path when no key device is
  named), whether it was there, and the `rd.luks.uuid=` UUIDs of the boot
  entries' command lines.
  - load gives that keyslot back as it does pearOS's. It applies when
    crypttab gives the container no key file, `rd.luks.uuid=` names it by
    its LUKS UUID, it is under / (one container only), and the source's
    header had two keyslots or more.
  - The container is made with a temporary key. `assemble` asks for a new
    passphrase and adds it beside the temporary key. `boot` adds the
    restored `/crypto_keyfile.bin` and then removes the temporary key.
    With `--key-file`, its key stays and the key file joins it.
  - The restored header then has the passphrase and the key file, as the
    source had. The slot numbers differ (layload.md): without `--key-file`,
    slot 0 is empty, slot 1 the passphrase, slot 2 the key file.
  - Before this change the restore made the passphrase's keyslot only.
    That was the fidelity gap.
  - It applies to any dracut system with this layout, not only MocaccinoOS.
    A crypttab that names the key file (Manjaro's style) is unchanged.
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

**What HoltTest and the judge comparison must show.**

- The plan of a real MocaccinoOS dump shows all of these:
  - a temporary key and the new passphrase in `assemble`;
  - in `boot`, in order: the key file's `luksAddKey` and the temporary
    key's removal, `MOCACCINO_DRACUT` with `/etc/crypttab
    /crypto_keyfile.bin`, grub-install with `Mocaccino_Linux`, the
    fallback `cp`, grub-mkconfig, efibootmgr;
  - no problems.
- After the restore, `cryptsetup luksDump` shows two active keyslots. The
  passphrase opens the volume, and so does `/crypto_keyfile.bin`.
- `/boot/initramfs-vanilla-x86_64-<V>-mocaccino` is remade. No
  `/boot/initramfs-<V>.img` exists. The image's `lsinitrd` shows `crypt`,
  no `systemd`, `etc/crypttab` and `crypto_keyfile.bin`.
- `/etc/dracut.conf.d` has no `zz-bko-holt-keep.conf`, and its mtime is
  the source's.
- The restored machine boots: GRUB asks once. Whether the initramfs asks
  again is the open question below.
- fsmeta/judge, old bko-holt against new, on guests that aren't
  MocaccinoOS (ubuntu26-luks, debian13-stack, a dracut guest such as
  fedora or endeavouros): no difference. On a dracut guest whose crypttab
  names no key file and that has no `install_items` key file, the plan is
  unchanged.

**Not settled.**

- **luet's listing.** That `luet search --installed --quiet .` prints
  `CATEGORY/NAME-VERSION` comes from bs1-common, not from a holt run on
  the machine. luet opens its bolt database read-write, as root. So a dump
  run as non-root, or on a read-only source (the stick's `source open`),
  lists no packages. load does not depend on them here.
- **Does the initramfs use the key file?** dracut's crypt module without
  systemd, with crypttab's key field `none` and no `rd.luks.key=`, likely
  asks for the passphrase. The key file would then sit in the image
  unused. The rehearsal could not tell (the typer types blind). The
  keyslot is restored either way, since the source had it.
- **`--rebuild-all`'s kernel list.** It is assumed to remake the image of
  every `/boot/kernel-*` (the rehearsal had one kernel). An image with no
  kernel beside it isn't checked. A kernel without an image may get a new
  one, a file the source didn't have.
- **`/boot/Initrd` and `/boot/bzImage`.** These links are restored as they
  were. Whether mocaccino-dracut rewrites them is unknown.
- **What `/etc/mocaccino-dracut.conf` can change.** It is honoured, since
  mocaccino-dracut itself runs, but its options are unknown.
