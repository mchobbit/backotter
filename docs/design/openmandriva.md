# OpenMandriva Lx ROME 26.09 on the Thinkpad (BackShot1)

OpenMandriva Lx ROME 26.09 (x86_64, Plasma 6 on Wayland), installed on the
Thinkpad (the Lenovo A100) as OpenMandriva's own installer does it, and then
used for BackShot1. The installer is Calamares 3.4.3 (calamares-3.4.3-3)
with OpenMandriva's distro-release-installer 26.09 settings, kpmcore 26.08.1
and its post script `/usr/bin/calamares-post-script`. Its default with
encryption is "Erase disk" with "Encrypt system" ticked. Secure Boot is off
on the A100, and it must stay off: OpenMandriva ships no shim, and its GRUB
is unsigned.

- `testvm/realworld/openmandriva-bootstrap.sh SERIAL ISO KEYS_DIR HOSTNAME`
  runs on the rescue stick and replays the installer's exec sequence.
- `testvm/realworld/openmandriva-bootstrap-qemu.sh TEST_IMG ISO WORK_DIR [PORT]`
  is the QEMU rehearsal.
- `testvm/test2/tests/test_openmandriva_bootstrap.py` holds the unit tests.

The ISO is
`OpenMandrivaLx.rolling-snapshot.20260927.4765-plasma6wayland.x86_64.iso`,
sha256 da25d092140288983a823e54666ae9649ea1306fb447d8d8302f000a00d9eb2a,
which the script checks. OpenMandriva publishes no GPG signature for it. A
copy is at `clementi.local:/bkoscratch/rebuild-inputs/openmandriva/`.

Everything below was read from three places:

- the ISO's live root, `LiveOS/squashfs.img`, a plain root file system with
  no nested rootfs image (studied under
  `clementi:~/backotter-work/openmandriva-wt/iso-study/`)
- Calamares 3.4.3's sources: its C++ modules and libcalamares, and the
  Python modules as the ISO has them (each `main.py` is pinned by sha256 in
  the script)
- kpmcore 26.08.1's sources

The live root's `/usr/lib/os-release` says `ID="openmandriva"`,
`VERSION_ID="26.09"`, `VERSION_CODENAME="rome"`, `BUILD_ID="20260915.01"`,
`PRETTY_NAME="OpenMandriva Lx 26.09 (ROME) Rolling"`. `/etc/os-release` is a
link to that file. There is no `ID_LIKE`. The kernel is
7.2.7-desktop-1omv2690. ROME is a rolling release, so a later snapshot is a
different installer: the script refuses any ISO but this one.

## What the installer makes

`settings.conf` has `branding: auto`, `dont-chroot: false` and
`oem-setup: false`. Its exec sequence has 23 modules:

```
partition mount unpackfs machineid locale keyboard localecfg luksbootkeyfile
dracutlukscfg fstab users removeuser displaymanager networkcfg hwclock
services-systemd dracut grubcfg bootloader shellprocess packages
preservefiles umount
```

On UEFI, with GPT, kpmcore's sfdisk backend makes two partitions.
partition.conf has `efiSystemPartitionSize: 300M`,
`efiSystemPartitionName: EFI`, `initialSwapChoice: none` and
`defaultFileSystemType: "ext4"`. It has no `luksGeneration` (so LUKS1) and
no `partitionLayout` (so one `/` over the rest of the disk).

| | Where | What |
|---|---|---|
| p1 | 2 MiB, 300 MiB | GPT name `EFI`, type EFI System, FAT32 (`mkfs.fat -F32 -I -v`), no label; `/boot/efi` |
| p2 | from 302 MiB to the end | GPT name `root` (kpmcore's default label), type Linux filesystem; LUKS1 opened as `luks-<UUID>`, holding ext4 (`mkfs.ext4 -qF`), no label; `/`, with `/boot` inside it |

- **p2's last sector.** doAutopartition takes the disk's sectors less 67
  (`lastUsable`, on GPT), then `alignEndSectorTo4K`. On 512-byte sectors that
  moves the end down to the last sector of a 4 KiB page:
  `end - (end + 1) % 8`. On any other sector size it does nothing. On the
  rehearsal's 40 GiB disk (83886080 sectors) p2 is 618496 + 83267512, ending
  at 83886007. The LUKS2-only `alignSectorRangeTo4K` doesn't apply.
- **Partition types.** The ESP is made with the default type, then set to
  FAT32's, then to EFI System by its boot flag. LUKS has no entry in
  kpmcore's type map, so p2 stays Linux filesystem.
- **No swap partition** (`initialSwapChoice: none`). The image still gets
  swap at every boot: zram-generator 1.1.2 is installed, and its
  `/usr/lib/systemd/zram-generator.conf` (`[zram0]`,
  `zram-size = min(ram/2, 8192)`) makes `/dev/zram0` swap; nothing writes an
  `/etc/systemd/zram-generator.conf` over it.
- **LUKS1.** kpmcore runs
  `cryptsetup -s 512 --batch-mode --force-password --type luks1 luksFormat DEV`
  with the passphrase on stdin, taking cryptsetup's other defaults (aes-xts,
  sha256, PBKDF2). Then it runs `cryptsetup open DEV luks-<UUID>`.

### Mounts and tables

mount.conf sets the mount options, and the fstab module copies the
partitions' options from the mount module:

- `/` gets `defaults,noatime`, plus `discard` when the disk's
  `queue/rotational` is 0. The A100's NVMe and QEMU's NVMe are both SSDs.
- `/boot/efi` gets `defaults,noatime,umask=0077,iocharset=iso8859-1`.
- The extra mounts get `defaults,noatime`: proc, sysfs, tmpfs on `/run`, and
  efivarfs. `/dev` and `/run/udev` are plain binds, so there is no
  `/dev/pts`.

fstab.conf has `crypttabOptions: luks` and `tmpfs: true` for both `default`
and `ssd`, so `/tmp` is a tmpfs with `defaults,noatime,mode=1777`.

```
UUID=<ESP>                                /boot/efi      vfat    defaults,noatime,umask=0077,iocharset=iso8859-1 0 2
/dev/mapper/luks-<U>                      /              ext4    defaults,noatime,discard 0 1
tmpfs                                     /tmp           tmpfs   defaults,noatime,mode=1777 0 0
```

```
luks-<U>              UUID=<U>                                      /crypto_keyfile.bin luks
```

The fstab module writes crypttab's key field as `/crypto_keyfile.bin`
because luksbootkeyfile made that file before it runs.

### Boot

- **luksbootkeyfile** writes 2048 random bytes to `/crypto_keyfile.bin`
  (mode 600) and adds them as a second key slot with
  `cryptsetup luksAddKey DEV /crypto_keyfile.bin`, run in the target. It
  passes no `--pbkdf`, as this is LUKS1.
- **dracutlukscfg** writes `/etc/dracut.conf.d/calamares-luks.conf` with
  `install_items+=" /etc/crypttab /crypto_keyfile.bin "`. OpenMandriva's
  dracut is not host-only (`hostonly="no"` in
  `/usr/lib/dracut/dracut.conf.d/50-dracut-distro.conf`), so this is what
  puts crypttab in the initramfs. It also adds the systemd module, so the
  initramfs's systemd-cryptsetup opens the root from the key file.
- **dracut** runs `dracut -f` in the target and writes
  `/boot/initrd-<KVER>.img`.
- **grubcfg** has `overwrite: false`, so it edits the image's
  `/etc/default/grub` in place, and `prefer_grub_d: false`.
  `keepDistributor: false` is ignored, because the module reads
  `keep_distributor`; its default is false too. dracut is installed, so the
  module uses systemd naming. Plymouth is installed, so it adds `splash`.
  The image's own words follow, less quiet, splash and resume:

  ```
  GRUB_CMDLINE_LINUX_DEFAULT='quiet rd.luks.uuid=<U> splash logo.nologo audit=0 rd.timeout=120 dm_mod.use_blk_mq=1 rd.systemd.show_status=0 systemd.show_status=0'
  GRUB_DISTRIBUTOR='openmandriva'
  GRUB_ENABLE_CRYPTODISK=y
  ```

  The image's `splash=silent` goes, since its name is splash.
  `GRUB_DISTRIBUTOR` comes from the branding's `bootloaderEntryName`. The
  module rewrites every line of the file with its whitespace stripped.
- **bootloader** runs, in the target:
  `grub2-install --target=x86_64-efi --efi-directory=/boot/efi --bootloader-id=OpenMandriva_Lx_[GRUB] --force`.
  The ID comes from bootloader.conf's `efiBootloaderId: "OpenMandriva Lx [GRUB]"`
  through `efi_label`, which maps space, `/`, `(` and `)` to `_`, `-`, `_`
  and `_`, and keeps the brackets. Then `installEFIFallback: true` copies
  `EFI/<id>/grubx64.efi` to `EFI/BOOT/bootx64.efi`. The squashfs's
  `/boot/efi` already carries an empty `EFI/BOOT` and
  `EFI/openmandriva/grub.efi`, which unpackfs copied, so the case is kept.
  Last, it runs `grub2-mkconfig -o /boot/grub2/grub.cfg`.
- **The ESP at the end** holds only `EFI/<id>/grubx64.efi` and
  `EFI/BOOT/bootx64.efi`. `EFI/openmandriva/grub.efi` belongs to grub2-efi
  (with `grub2-macbless` and `grub2-render-label`), which only calamares
  requires, and which dnf5's `packages.toml` marks `Dependency`. The
  packages module's `dnf5 remove calamares` takes it as an unused
  dependency (`clean_requirements_on_remove=True` in `/etc/dnf/dnf.conf`).
  grub2, which holds grub2-install and the x86_64-efi modules, is `User`
  and stays.
- **At boot.** GRUB asks for the passphrase (cryptodisk: `/boot` is inside
  LUKS1). The initramfs opens the volume from the key file with no second
  prompt.

### The post script and the packages module

shellprocess runs `/usr/sbin/calamares-post-script` in the target, with a
600 s timeout. A non-zero exit fails the install. It:

- removes the locales other than English (`dnf --disablerepo="*" -C -y remove ...`)
- removes the live session's leftovers: `/1`, `/root/tmp`, `/live` and
  `/etc/ssh/sshd_config.d/50-live-iso.conf`
- adds `DefaultSession=plasma` under `[General]` in `/etc/sddm.conf`
- removes `/etc/*.bak` and `*.rpmsave`, and kpat
- chowns `/var/lib/rpm` and removes the rpm locks
- removes virtualbox-guest-additions unless DMI's product_name is VirtualBox
- removes spice-vdagent unless DMI's sys_vendor is QEMU: it stays in the
  rehearsal, and goes on the A100

The packages module (dnf5, offline) then removes calamares, console-setup,
squashfs-tools and distro-release-installer, one at a time, ignoring
failures. Each removal also takes the unused dependencies, grub2-efi among
them (see "Boot").

## How the script replays the installer

The skeleton is q4os-bootstrap.sh's. The live system is the ISO's squashfs
under a tmpfs overlay in a private tmpfs, `/run/bko-openmandriva`, and the
script chroots into it (`live`). The ISO is bound at the live root's
`/run/initramfs/omdv`, where unpackfs.conf looks. The target is mounted
inside the live root at the installer's `tempfile.mkdtemp` name,
`/tmp/calamares-root-XXXXXXXX`. `in_root` chroots into the target.

Before anything is erased, the script checks:

- the ISO's sha256, its os-release, its `settings.conf` exec sequence and
  branding
- each replayed Python module's sha256, and the post script's
- every setting this document relies on, in each module's conf (`has` and
  `lacks`)
- that the modules replayed with their defaults have no conf: luksbootkeyfile,
  dracutlukscfg, localecfg, networkcfg, hwclock and dracut
- the disk: found by serial alone; not USB; not the disk holding the ISO,
  KEYS_DIR or the stick; nothing on it mounted; no holder that spans another
  disk; at least welcome.conf's `requiredStorage` (8 GiB)

Then, in the installer's order:

1. **partition**: wipe the old signatures, then one `sfdisk --wipe always`
   script (see "Where this differs"), kpmcore's file system and LUKS
   commands, all run with the live system's tools.
2. **mount**: as above.
3. **unpackfs**:
   `rsync -aHAXSr --filter=-x trusted.overlay.* --exclude /proc/ ...`, where
   exit 23 (xattrs FAT can't hold) passes, as in the module.
4. **machineid**: removes the entropy files and both machine-ids, makes new
   entropy files (see "Where this differs"), runs
   `systemd-machine-id-setup --root=<target>` on the live system, then
   `ln -sf /etc/machine-id /var/lib/dbus/machine-id` in the target.
5. **locale**: `/etc/localtime` links to `Europe/London` (locale.conf's
   default; GeoIP needs the network), and `/etc/timezone` is written.
6. **keyboard** (3.4.3): writes, in order:
   - vconsole.conf's `KEYMAP=` line set to `us`. The image's file is a file
     of its own, and its other lines stay.
   - `/etc/X11/xorg.conf.d/00-keyboard.conf`, with layout us and an empty
     `XkbVariant` line.
   - `/etc/default/keyboard` from the module's template: `XKBMODEL="pc105"`,
     no XKBOPTIONS line, no blank line before BACKSPACE.
7. **localecfg**: the live system has no `/etc/locale.gen`, so no locale-gen
   runs. It writes `/etc/locale.conf` and `/etc/default/locale` with the 10
   keys in QVariantMap order, all `en_US.UTF-8`.
8. **luksbootkeyfile** and **dracutlukscfg**: as above.
9. **fstab**: as above.
10. **users**, in the job order SetupSudo, SetupGroups, CreateUser,
    SetPassword (user), SetPassword (root), SetHostName:
    - `/etc/sudoers.d/10-installer` with `%wheel ALL=(ALL) ALL`, mode 440
    - `groupadd` for each missing group (network, storage, sambashare)
    - `useradd -m -U -s /bin/bash -c tester tester`
    - `usermod -aG users,lp,lpadmin,video,network,storage,wheel,audio,sambashare,pipewire,render,input,kvm tester`
    - `chown -R tester:tester /home/tester`
    - `usermod -p <hash>` for tester, then for root
    - `/etc/hostname` and `/etc/hosts`

    The hash is libxcrypt's `crypt(pw, crypt_gensalt(NULL, 0, NULL, 0))`,
    computed by the live system's python3 through ctypes (the installer
    computes it in its own process on the live system). That should be
    yescrypt, `$y$`. Root's password is the same as tester's: the installer
    asks for it apart (`doReusePassword: false`), and it is hashed apart,
    with its own salt.
11. **removeuser**: `userdel -f -r live`.
12. **displaymanager**: sddm's `Autologin` section, through Python's
    configparser on the live system, as the module does: User dropped,
    `Session=plasma`, written with no spaces around `=` and the comments
    lost.
13. **networkcfg**: no NetworkManager connections in the image. Its
    `/etc/resolv.conf` stays the link to systemd-resolved's stub.
14. **hwclock**: `hwclock --systohc --utc`, falling back to `--directisa`,
    failures ignored.
15. **services-systemd**: services-systemd.conf has only pre-3.2 keys and
    no `units:`, so the module does nothing.
16. **dracut**, **grubcfg** and **bootloader**: as above.
17. **shellprocess**: the post script, unchanged, run under `/bin/sh -c` in
    the target.
18. **packages**: the four `dnf5 --disablerepo=* -C -y remove` runs.
19. **preservefiles**: stand-ins (see below).

Then come the BackShot1 additions, which the installer does not make:

- root's `authorized_keys`
- `sshd_config.d/10-backshot1.conf` with `PermitRootLogin prohibit-password`
- the ISO's shared host keys removed (every install from this ISO has the
  same ones), the fixed ed25519 key installed, and `ssh-keygen -A` for the
  rest
- `avahi-daemon.service` enabled

sshd stays socket-activated (`sshd.socket`, `Accept=yes`), as the image has
it.

Last come the checks:

- the passphrase in no file of `/etc`, `/root`, `/boot` or `/var/log`
- the initramfs holding the key file and crypttab, and dracut's systemd
  module (read with the target's bsdtar, not lsinitrd: see "The initramfs
  and bsdcpio")
- `grubx64.efi` holding `cryptomount -u <UUID>`
- an NVRAM entry for `\EFI\OpenMandriva_Lx_[GRUB]\grubx64.efi` on the ESP's
  PARTUUID
- grub.cfg booting a kernel and listing no other system
- the installer's packages gone, and the live user and its sshd file gone

Then the teardown. The script prints `BKO-OPENMANDRIVA-INSTALL-OK`.

### The passphrase

The passphrase is `KEYS_DIR/disk-passphrase`: `printf '%s'`, no final
newline, 8 to 254 bytes of printable ASCII (it must be typeable at GRUB's
prompt). 254 is all GRUB's cryptodisk prompt keeps: `grub_password_get`
reads into a `GRUB_CRYPTODISK_MAX_PASSPHRASE` (256) buffer and stores a key
only while `cur_len + 2 < 256`, dropping the rest without a word, so a
longer passphrase would format the volume but never open it at boot. Only cryptsetup reads it, on stdin (`--key-file=-`), at
luksFormat, open and luksAddKey. It is never printed, logged, copied or put
on a command line. The leak check greps for it with `-f` on the key file.
kpmcore and Calamares send the passphrase plus a newline on cryptsetup's
interactive stdin. `--key-file=-` with a file that has no newline gives the
same key.

## Where this differs from the installer

Each of these is deliberate:

- **One sfdisk script.** kpmcore runs a create-table job, then one
  `sfdisk --append` job per partition with its type, name and flags. The
  script writes the same table in one `sfdisk --wipe always` script, with
  the final types and names. The bytes on disk should be the same, but the
  disk's GPT GUID and the partitions' GUIDs are random either way.
- **Wipes.** Before partitioning, the script wipes old signatures and zeroes
  the first 4 MiB and last 1 MiB of the disk. kpmcore's own wipe differs in
  detail. Nothing of the old disk survives either way.
- **Mount failures.** Calamares only warns when a mount fails; the script
  stops. This matters for the ESP: `iocharset=iso8859-1` needs the rescue
  kernel's `nls_iso8859-1`.
- **No chcon.** The mount module runs `chcon --reference` on the host. There
  is no SELinux on this system or the rescue stick, so it is skipped.
- **Entropy files.** The installer copies the live session's
  `/var/lib/systemd/random-seed` (mode 600). The script writes fresh random
  bytes of the image's own seed's size, mode 600. The live session has no
  `/var/lib/urandom/random-seed`, so the module makes a new one of the
  kernel's poolsize bytes (`/proc/sys/kernel/random/poolsize`), never fewer
  than 512 (`getUrandomPoolSize`'s `minimumPoolSize`): 512 on kernels 5.18
  and later, whose poolsize is 256. The script's `urandom_pool_size` does
  the same. Its mode follows the umask (644) [inferred].
- **No GeoIP.** The time zone is locale.conf's default, Europe/London.
- **The keyboard model.** pc105 is inferred: the keyboard page's default,
  because the live session's `pc105+inet` is not in its list.
- **dracut gets `--kver`.** The installer runs a bare `dracut -f` in the
  target, so dracut takes `uname -r`, the live kernel. On the rescue stick
  `uname -r` is the rescue kernel, so the script names the image's kernel.
  The output is the same `/boot/initrd-<KVER>.img`.
- **os-prober.** grub2-mkconfig runs with `GRUB_DISABLE_OS_PROBER=true` in
  its environment, so the rescue stick and the backup drive are not listed.
  `/etc/default/grub` is left as the installer leaves it, without that
  setting. On the A100 with one disk, a real install's os-prober would find
  nothing, so grub.cfg is the same.
- **preservefiles.** Calamares copies its log to `/var/log/Calamares.log`
  and its settings to `/var/log/Calamares-install.json`, root:wheel 644.
  The script writes short stand-ins with the same owners and modes.
- **The live session's other state.** The installer runs as the live user's
  pkexec'd process on a booted live system. The script's chroot has no
  running services, D-Bus or udev of its own. The modules replayed here
  don't depend on those.

## BackShot1: family A, attended

bs1-adopt finds `dracut`. `lk_current_image` finds `/boot/initrd-$(uname -r).img`
(Mageia's name), and the image's dracut modules list `systemd` (read with
bsdtar, as lsinitrd can't read them here: see "The initramfs and
bsdcpio"), so this is a family S candidate. The root's crypttab line names a key file, `/crypto_keyfile.bin`,
so the volume is **own**: it opens with no one typing. But GRUB reads
`/boot` from that LUKS1 volume, and `lk_grub_luks` puts its reason first in
`unhandled`. `GRUB_DIRS` includes `/boot/grub2`. So the family is **A**:

```
family=A generator=dracut volumes= own=luks-<U>:<U>
reason=GRUB asks for the passphrase of luks-<U> before Linux: /boot is inside LUKS (GRUB_ENABLE_CRYPTODISK=y in /etc/default/grub)
```

Nothing else changes: crypttab, the dracut drop-ins and the initramfs are
left as the installer made them. `bs1-verify --unlock` says
`UNLOCK=attended`. backshot1's cycle refuses an attended run, so the backup
and restore are done by hand, as for Q4OS, Manjaro and Mocaccino. The unit
test `AdoptFamilyA` runs bs1-luks's `luks_adopt` on a fake root laid out
this way and gets this record, twice. It needs bash 4: it is skipped on the
Mac's bash 3.2, and passed under bash 5.2 on clementi.

## Rehearsal

```
openmandriva-bootstrap-qemu.sh TEST_IMG OpenMandrivaLx.rolling-snapshot.20260927.4765-plasma6wayland.x86_64.iso WORK_DIR [PORT]
```

It is modelled on Q4OS's. Run it on a KVM host that
`pick-host --reserve 8 12` gives, under `cmp-run.sh --reserve 8 12`, with
WORK_DIR on the RAM disk and DISK_DIR a directory of the run's own on
`/bkoscratch`:

```
cd /mnt/bko-ram && WEAR_TAG=openmandriva:rehearse DISK_DIR=/bkoscratch/openmandriva-wt \
  ~/backotter-work/cmp-run.sh --reserve 8 12 \
  ~/backotter-work/openmandriva-wt/testvm/realworld/openmandriva-bootstrap-qemu.sh \
  <rescue test img> /bkoscratch/rebuild-inputs/openmandriva/OpenMandrivaLx.rolling-snapshot.20260927.4765-plasma6wayland.x86_64.iso \
  /mnt/bko-ram/openmandriva-wt
```

Never `DISK_DIR=/bkoscratch` itself: the disk is `DISK_DIR/internal.qcow2`,
a name most rehearsals use, and the script removes it and makes it anew. A
pass deletes the bulk (the stick's copy and its overlay, the fake mybig512
with its copy of the ISO, the NVMe disk); logs, screens and keys stay. A
failure leaves everything: move WORK_DIR to `/bkoscratch` with the disk. The default PORT is 3021, which no other
rehearsal uses (2026-12-11).

The setup: a 40 GiB NVMe disk (serial `BKOOMVTEST`), host `omvtest`, a fake
mybig512, 8 GiB of RAM, and OVMF's Secure Boot build with an empty store.
The install itself needs no network. There are three boots:

1. **rescue:** stages the script, the ISO and the keys as on mybig512, runs
   openmandriva-bootstrap.sh, and checks the teardown. It then checks the
   NVRAM entry for `\EFI\OpenMandriva_Lx_[GRUB]\grubx64.efi`.
2. **omv:** the disk and the drive. console-boot.py types the passphrase at
   GRUB's prompt on the serial console, and nothing else is typed: root's
   SSH answering proves the initramfs asked nothing. Then it checks:
   - no failed unit
   - the firmware booted the NVRAM entry
   - the layout: p1 at 4096 with 614400 sectors, GPT name EFI; p2 at 618496,
     GPT name root, ending at `align(N - 67)`; no third partition; no swap
     but the image's zram0
   - LUKS1 with two key slots, the key file opening it
   - fstab (mount.conf's options, discard), crypttab, GRUB's line and
     `/proc/cmdline`
   - the ESP's files: `bootx64.efi` the same as `grubx64.efi` (by
     sha256sum: the installed system has no cmp), no shim, no
     `EFI/openmandriva/grub.efi`, grub2-efi not installed
   - the initramfs (600, with the key file and crypttab)
   - no installer or live session left, and sddm's sessions
   - spice-vdagent kept (QEMU), VirtualBox's guest additions and kpat gone
   - the user tester (wheel, yescrypt hashes), no leak
   - sshd.socket and avahi-daemon enabled
   - then bs1-adopt twice: the record above, crypttab unchanged, the second
     run changing nothing
3. **omv-nodrive:** the disk alone, typed. Checks no failed unit,
   `UNLOCK=attended`, and that the passphrase is in no file.

**First run (clementi, 2026-12-11): failed** in the rescue boot, right
after `dracut -f --kver K`. The target's `lsinitrd` printed
`cpio: Option --to-stdout is not supported` seven times, and the script
stopped with no message (set -e on `initrd_list=$(in_root lsinitrd ...)`).

**Second run (clementi, 2026-12-11): two checks failed**, the rest passed.
The bootstrap ran to its end. The omv boot came from the NVRAM entry, with
the passphrase typed at GRUB only; the initramfs opened the root with the
key file, and bs1-adopt gave family A twice. The two failures were the
rehearsal's own:

- **The ESP check.** It compared the two EFI files with `cmp` in the
  installed system, which has none (no diffutils): it now compares their
  sha256sum. And it expected the image's `EFI/openmandriva/grub.efi`, which
  a real install doesn't keep either: grub2-efi owns it, and goes with
  calamares (see "Boot"; found with the ISO's own rpmdb and dnf5 state).
  The check now wants it gone, and grub2-efi not installed. The bootstrap's
  facts list `rpm -q grub2-efi`.
- **sshd -T.** OpenMandriva's prints `PermitRootLogin prohibit-password`,
  in mixed case; the check grepped lower case. It now matches in any case,
  still the whole line. No other `sshd -T` output is parsed, here or in the
  backshot1 tools.

sshd -T also printed `Unable to load host key` for the RSA and ECDSA keys.
That is bs1-adopt's doing, as on every system: it removes them and keeps
the fixed ed25519 key, and the image's `sshd_config` names all three
`HostKey`s, so sshd says so and carries on. A real install keeps the ISO's
three shared keys: sshd-keygen.service only runs when something pulls it
in, and `sshd@.service` wants an `sshd-keygen.target` the image doesn't
have. The bootstrap replaces them, as "Then come the BackShot1 additions"
says; the image's `ssh-keygen -A` (OpenSSH 10.5p1) also makes an
`ssh_host_mldsa44_ed25519_key`, which no `HostKey` line names.

### The initramfs and bsdcpio

OpenMandriva's `/usr/bin/cpio` is libarchive's bsdcpio (package
cpio-3.8.9, from libarchive 3.8.9; `/usr/bin/tar` is bsdtar). There is no
GNU cpio in the image. dracut 112's `lsinitrd` uses GNU cpio (or 3cpio,
which it prefers, and which the image lacks):

- the listing is `cpio --extract --verbose --quiet --list`. bsdcpio takes
  it, so the names come out, past the early cpio with dracut's skipcpio.
- everything else is `cpio --extract --quiet --to-stdout`: the version,
  the build arguments, `-m`'s `modules.txt`, `-f`'s files, the command
  line, and the squashfs/erofs images. bsdcpio has no `--to-stdout`, so
  these print nothing, and lsinitrd exits non-zero.

So on a real install too, `lsinitrd` exits non-zero, `lsinitrd -m` lists
no module and `lsinitrd -f` prints nothing. dracut itself is not affected:
it builds the image with bsdcpio (`-o -H newc --null -R 0:0`; names with no
`./`). With `early_microcode="yes"` there can be an early cpio before the
main archive, which is zstd.

Checked on clementi with the ISO's own lsinitrd, skipcpio, bsdcpio and
bsdtar (run from the squashfs through its own loader), on images made the
way dracut makes them. This reproduces the seven errors.

What changed:

- **openmandriva-bootstrap.sh:** `initrd_read` reads the image as lsinitrd
  would, with the target's own tools. It checks the first archive with
  bsdtar; if that has `early_cpio` or microcode, it reads past it with
  `/usr/lib/dracut/skipcpio`. The main archive is read with bsdtar, which
  handles zstd. It returns the names, `modules.txt`, or one file. A target
  with GNU cpio or 3cpio gets lsinitrd. The checks are as strict as before,
  with the same messages. A failure to read the image now dies with a
  message.
- **openmandriva-bootstrap-qemu.sh:** the omv boot's initramfs check and
  its facts list with `bsdtar -tf` and `skipcpio | bsdtar -tf -`.
- **backshot1/bs1-luks:** `lk_dracut_ls`, `lk_dracut_cat` and
  `lk_dracut_modules` are used for dracut's listing, its `etc/crypttab`
  and its `-m`. Where cpio is bsdcpio and there is no 3cpio, they read
  with bsdtar the same way (skipcpio from `LK_DRACUT_LIB`). Elsewhere they
  are lsinitrd, as before. Before this, bs1-adopt found no systemd module
  here, and so gave dracut's reason ("without its systemd module"). GRUB's
  reason still replaced it, so the record was the same, family A.
- **Tests:** `InitrdRead` and `AdoptFamilyABsdcpio` fake a bsdcpio-only
  target. Their lsinitrd fails as OpenMandriva's does. They use real
  newc images (an early cpio, then a gzip main archive), and bsdtar (the
  real one, or a stand-in where there is none). The tests that fake
  lsinitrd also fake GNU cpio, since macOS's cpio is bsdcpio.

## Real run (the Thinkpad)

**Not done. It waits for the rehearsal.** Stage `openmandriva-bootstrap.sh`
and the ISO in `backshot1/openmandriva/` on mybig512, next to
`backshot1/keys/`. Then, on the stick:

```
mkdir -p /mnt/bs1-backup && mount -t ext4 LABEL=bs1-a100 /mnt/bs1-backup
bash /mnt/bs1-backup/backshot1/openmandriva/openmandriva-bootstrap.sh S7XMNF0Y787118 \
    /mnt/bs1-backup/backshot1/openmandriva/OpenMandrivaLx.rolling-snapshot.20260927.4765-plasma6wayland.x86_64.iso \
    /mnt/bs1-backup/backshot1/keys a100
```

Boot it, typing the passphrase at GRUB. Then run bs1-adopt, and do the
backup and restore by hand (attended). The A100's spice-vdagent is removed
by the post script, as on a real install.

## Other repo changes OpenMandriva support needs (not made)

- **holt/src/osrel.rs:** `SUPPORTED` needs a row such as
  `("openmandriva", "*", "OpenMandriva Lx ROME")`. It must match by ID: ROME
  is rolling, `VERSION_ID` follows the snapshot, and there is no `ID_LIKE`.
  The existing tests assert that `ID=openmandriva` is refused, in the
  Mageia and PCLinuxOS cases, and need changing with it. Pinning
  `VERSION_CODENAME=rome` would keep out OpenMandriva Rock, whose tools
  differ by release.
- **holt/src/load/commands.rs:** with no shim (`via_shim` false) and not
  Mageia, OpenMandriva falls into the "UEFI GRUB 2 through shim (Fedora,
  Rocky, openSUSE)" arm, which only remakes grub.cfg. But its `grubx64.efi`
  is grub2-install's own image, with `cryptomount -u <LUKS UUID>` built in
  for `/boot` inside LUKS. A restore that gives the volume a new LUKS UUID
  needs grub2-install rerun with `--no-nvram`, as the Mageia arm does
  (excluded the way `!pclinuxos` is). The bootloader ID
  `OpenMandriva_Lx_[GRUB]` has brackets, which the command must quote. The
  initramfs is `/boot/initrd-<KVER>.img`, the same naming as Mageia's. The
  remake must keep `calamares-luks.conf`'s key file in it.
- **holt/src/redact/tables.rs (optional):** an entry in `SYSTEMS` for
  OpenMandriva, if the redaction tables name systems this way.
- **testvm/realworld/backshot1/bs1-adopt:** `start_service ssh sshd`
  enables and restarts `sshd.service`. On OpenMandriva, `sshd.socket` has
  `Conflicts=sshd.service`, so the restart stops the socket. It works, since
  the running per-connection sshd stays, but it leaves both units enabled.
  They then conflict at every boot, and systemd drops one of the two jobs.
  bs1-adopt should leave an enabled `sshd.socket` alone. The rehearsal's
  "no unit failed" check on the nodrive boot will show whether this matters.
  bs1-adopt's dnf branch of `pkg_install` is not needed: openssh-server and
  avahi are in the image.
- **testvm/janitor-rules.tsv:** the rehearsal's work dirs (WORK_DIR, and
  DISK_DIR's NVMe image). A pass deletes the bulk itself; what a failure
  leaves (and a pass's logs and keys) has no rule yet.
- **docs/design/bs1-all.md and the backshot1 README:** a row for
  OpenMandriva ROME (attended, family A) once the real run is done.
- **bko-holt and bsdcpio:** holt runs the target's `lsinitrd`, which can't
  read files here (see "The initramfs and bsdcpio"). rewrite.rs's image
  check needs lsinitrd to exit 0, so it fails loudly on every image.
  commands.rs's `dracut_keep_read` (`DRACUT_EACH_KERNEL`,
  `DRACUT_ONE_IMAGE`) and `DRACUT_REBUILD_RESUME` find the "dracut modules:"
  section empty. So they never keep the resume module or its
  `95resume.conf`, and say nothing. The kernel modules come from the
  listing, which works. mkinitrd_rh.rs is reached only with Red Hat's
  mkinitrd installed, which OpenMandriva doesn't have.
- **bko-holt restore fidelity:** check on the first restore that it gives
  back:
  - the `/crypto_keyfile.bin` key slot, and crypttab naming the key file
  - the initramfs remade with the key file inside
  - grub2-install rerun for the new LUKS UUID
  - the `EFI/BOOT/bootx64.efi` fallback

  A fix there changes restore output, so it needs the user's approval and an
  fsmeta/judge comparison.

## Open questions

These can only be settled by a rehearsal or a look at a real install:

- **The keyboard model** (pc105 vs pc105+inet), which depends on whether
  the live session's Calamares used setxkbmap or locale1.
- **The new entropy file's mode** (644 assumed). Its size is 512 bytes on
  recent kernels (poolsize 256, raised to `minimumPoolSize`).
- **The hash method:** libxcrypt's default prefix should be `$y$` on
  OpenMandriva. The rehearsal checks it. The ctypes code was checked
  against Debian's libxcrypt (`$y$`).
- **grub2-install's embedded config:** that its `grubx64.efi` holds a
  greppable `cryptomount -u <UUID>` is inferred from GRUB 2.12's
  `load.cfg`. The script stops if it doesn't, so a false stop is possible.
- **GRUB_DEFAULT=saved with GRUB_SAVEDEFAULT=true** (the image's) and
  grubenv inside LUKS: GRUB may print an error after the menu on each boot.
  console-boot.py nudges Enter after 30 s if the console stalls.
- **One prompt only:** the initramfs's systemd-cryptsetup should open the
  root from the key file. The rehearsal proves it by SSH answering with
  nothing typed after GRUB.
- **Services of removed packages:** calamares-locale.service and VirtualBox's
  vboxadd.service may be left enabled, dangling, after dnf removes their
  packages. The "no unit failed" checks will show it.
- **The rescue kernel's `nls_iso8859-1`**, which the ESP's mount needs.
- **IDs:** the uid and gid that useradd and groupadd pick may differ from a
  real install's, depending on the live user's removal order. The installer
  removes `live` after creating tester, as the script does, so tester gets
  uid 1001.
- **PBKDF2's iteration count** depends on the CPU, the rescue's or the live
  session's. Either way it is set by benchmark.
- **ROME drift:** a newer snapshot ISO is a different installer. The pins
  stop the script on it.

## Checks done without a VM

- `bash -n` on both scripts.
- shellcheck 0.10.0 on clementi. The bootstrap gives only notes (SC2015,
  SC2018, SC2019), the same classes as q4os-bootstrap.sh's. The rehearsal
  script gives no findings.
- The unit tests (2026-12-11, after the second run): 86 tests, OK on
  Bigfoot (bash 5.2), with 1 skipped (Hash). With the bsdcpio tests: 84. Before that: 69 tests. On the Mac (bash 3.2, Python 3.14): OK, with 2
  skipped (AdoptFamilyA, Hash). On clementi (bash 5.2, Python 3.13): OK,
  with 1 skipped (Hash: no libcrypt.so.2 on Debian).
- The script's settings-check block, run unchanged (with the module and
  post-script hashes) against the ISO's real `/etc/calamares`: it passes.
  An edited partition.conf stops it.
