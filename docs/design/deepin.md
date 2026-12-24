# deepin 25.3.0 on the Thinkpad: groundwork for BackShot1

Status, 2026-12-14: the install-and-boot rehearsal in QEMU **PASSes** (run 7,
`1d93435d`, on Cinqcent), its experiments included. Written: `testvm/realworld/deepin-bootstrap.sh` (the
install), `testvm/realworld/deepin-bootstrap-qemu.sh` (its QEMU rehearsal) and
`testvm/test2/tests/test_deepin_bootstrap.py` (its unit tests). Support
in bko-holt, BackShot1, the stick's backup and the image tools is written and
unit-tested ("The plan: full support"), and encrypted deepin passes backup,
restore, boot, rollback and the detailed comparison in QEMU ("Restore cycles in
QEMU"), and the real BackShot1 run on x13 **PASSes** ("The run on x13"). The first install on real hardware (x13,
2026-12-13) booted but was unusable, because the script passed its caller's
umask on to deepin's installer. The fixed script passed run 6 and then
reinstalled x13, where both typed boots were good ("x13, reinstall" below).
Apart from what is marked as seen in QEMU or on x13, the findings below come
from reading the ISO's files and deepin-installer's source.

The runs, 1 to 6 on 2026-12-13, 7 on 2026-12-14:

| run | commit | result |
|---|---|---|
| 1 | `766308f5`'s scripts | stopped before the erase: `DI_HOOKS_LIST`'s paths hold `//`, which our check didn't take |
| 2 | `ce6047fe` | stopped before the erase: lsblk still showed the rescue's zram0 as swap (a stale udev entry) |
| 3 | `19812a70` | stopped in `before_chroot/13_mount_persistent`: `modprobe overlay` found no modules for the rescue's kernel |
| 4 | `bce6c21c` | installed, booted and unlocked; two checks failed on wrong expectations of the harness |
| 5 | `17677e2e` | **PASS**: install (hooks 379 s), first boot and settled boot unlocked by typing (SSH at 35 s each), no failed unit on the settled boot, the untyped boot stays locked for 240 s |
| 6 | `b6d24066` | **PASS**, with the script started under umask 077: the same boots as run 5, plus the directory modes, and dbus, NetworkManager, logind and the display manager active on both typed boots |
| 7 | `1d93435d` | **PASS**, the extended rehearsal: a third boot past the cleanup job, the rollback entry, BackShot1's keyscript, no LUKS2 token, and the locked boot |

Logs: chopin, `/bkoscratch/deepin-rehearse/r1-state` to `r6-state`; run 7's
on cinqcent, `/bkoscratch/deepin-rehearse/r7-state`.

## The ISO

- `deepin-desktop-community-25.3.0-amd64.iso`, released 2026-11-11, from
  `https://cdimage.deepin.com/releases/25.3.0/amd64/`. SHA-256
  `580b40c25ab5c437581db27dbd0fa3157499145e76dfcfefa0ec3c69ff3fe4ef`, taken from
  `SHA256SUMS` next to the ISO. deepin publishes no signature, so the pin is
  the only check. A copy is on clementi at `/bkoscratch/rebuild-inputs/deepin25/`.
- `os-release`: `ID=deepin`, `VERSION_ID="25"`, `VERSION_CODENAME=crimson`.
  `/etc/immutable.conf/base-name` reads `beige/develop/25.35/base`.
- The live root is two squashfs files stacked by `live/filesystem.module`:
  `filesystem.squashfs` (the base, which carries `/ostree/repo`) with
  `filesystem-extra.squashfs` on top (which carries
  `persistent/ostree/repo`, the "extension" layer).
- Two kernels: `6.18.56-amd64-desktop-rolling` (the default install entry)
  and `6.6.159-amd64-desktop-hwe`. The ISO's grub.cfg 6.18 install entry is
  `linux /live/vmlinuz.efi boot=live union=overlay livecd-installer
  locales=zh_CN.UTF-8 console=tty splash --`.
- avahi-daemon is installed and enabled. openssh-server is **not**
  installed, and its debs are not in the ISO's pool (51 debs, which also
  lack cryptsetup and lvm2, though the live root has both).

## The system: deepin-immutable

deepin 25 is image-based and built on ostree (deepin calls it 磐石,
`deepin-immutable-ctl`):

- **Roota** is the physical root. It holds `/ostree/repo` and the base
  deployment `/ostree/deploy/deepin/deploy/<commit>.0`.
- **_dde_data** is mounted at `/persistent`. It holds the extension repo
  (`persistent/ostree/repo`, checked out at
  `persistent/ostree/data/<c>.0/checkout`), the upper dirs of the overlays
  for `/usr`, `/etc` and `/opt` (`/persistent/overlay/data/layer-<hash>/<dir>`
  on the running system; `<ext>.0/<dir>-upper` there is a lower layer),
  `/var`, `/home` and `/root`.
- The initramfs script `scripts/ostree` takes `root=` from the command line
  and _dde_data's UUID from the initrd's `conf/conf.d/persistent_uuid.conf`,
  which wins over a `persistent=` on the command line. The installer's
  `add_persistent_conf` writes that file
  (`/usr/share/initramfs-tools/conf.d/persistent_uuid.conf`,
  `PERSISTENT=UUID=<_dde_data>`), and `deepin-immutable-grub-generate` writes
  no `persistent=` into grub.cfg. So `/proc/cmdline` has none (run 4), and a
  GUI install, which runs the same jobs, has none either. The script runs
  `deepin-immutable-mount-root --root= --persistent= --kmsg`, a 1234-line
  sh script that builds the overlays, then writes `/run/ostree-booted`.
  `init-bottom/immutable` runs `deepin-immutable-writable trigger`.
- fstab binds `/persistent/home` onto `/home` and `/persistent/root` onto
  `/root`.
- The installer installs packages with apt, in its chroot of the target,
  after it remounts `/target/usr` read-write (`ostree_funcs.sh:73`). Its
  `install_package` calls `install_package_apt`; its `_by_immutable` branch
  is commented out. On the booted system `deepin-immutable-mount-root`
  mounts the `/usr` overlay read-only (`:652`, `usr:ro opt:rw etc:rw`), so
  whether a plain `apt-get install` works there is unknown (below).
- `/usr/local` is a bind of `/var/usrlocal` (on `_dde_data`), mounted over
  the read-only `/usr` overlay (`deepin-immutable-mount-root:986-1000`), so
  it is writable and persistent.
- `deepin-immutable-cleanup.timer` runs `deepin-immutable-ctl admin deploy
  --auto-refresh --wait-boot` 5 minutes after each boot, so the deployments
  can change then. `admin deploy --backup` first masks that timer with
  `systemctl mask --runtime` (read in the binary) and leaves it so until the
  next boot; `systemctl --failed` then shows it as `masked failed failed`.
  The first boot does this on any install, at the end of
  deepin-installer-extra.service (`first_backup`).
- The overlays of `/usr` and `/etc` are mounted with `redirect_dir=on`
  (`:810-818`); `/opt`'s with `redirect_dir=on` or `off` by a capability
  gate. No `index=` or `metacopy=` is passed, and the 6.18 kernel builds
  overlayfs with `CONFIG_OVERLAY_FS_INDEX` and `CONFIG_OVERLAY_FS_METACOPY`
  off; no modprobe option changes that.

## The layout

These are deepin-installer's own sizes. They come from
`default_settings.ini`, then `configs/os/Desktop/x86.ini`, then the ISO's
`oem/settings.ini`, merged by `deepin-installer-config init`. The GPT is
built by `deepin-installer-parted` from the operation list the GUI writes.

| | full disk (`DI_PARTITION_TYPE` 0) | full disk encryption (2, `--luks`) |
|---|---|---|
| p1 | vfat `EFI`, 300 MiB, `/boot/efi` | same |
| p2 | ext4 `Boot`, 4096 MiB, `/boot` | same |
| p3 | swap `SWAP` | LUKS2, label `System`, the rest of the disk |
| p4 | ext4 `Roota`, 23552 MiB, `/` | – |
| p5 | ext4 `_dde_data`, the rest, `/persistent` | – |
| in p3 | – | PV → VG `vg<unix seconds>` → LVs `SWAP`, `Roota` (23552 MiB), `_dde_data` (the rest) |

- Every partition starts on a 1 MiB boundary, the first at 1 MiB. The last
  one ends on the last usable sector. Partitions are made with
  `parted -s DEV mkpart primary STARTs ENDs` after `wipefs -a -f` and
  `parted -s mklabel gpt`.
- Swap is MemTotal in MiB plus round(sqrt(MiB × 1024)), capped at
  16384 MiB (`CommonFunc::getSwapSize`). On the A100's 8 GiB that is about
  10.4 GiB.
- LVs are made with `lvcreate --wipesignatures y -n NAME -L <size>M VG --yes`,
  each capped at the free extents. Filesystems are made with
  `mkfs.ext4 -F -L`, `mkswap -f -L` and `mkfs.vfat -F32 -n EFI`.
- LUKS2 is made by `echo '<pass>' | cryptsetup --pbkdf-memory 512000 --pbkdf
  pbkdf2 --key-size 256 -v luksFormat DEV`. x86.ini overrides the default,
  which includes sm4, so the cipher is cryptsetup's default
  `aes-xts-plain64` with 2 × 128-bit keys and **pbkdf2**, not argon2id. Then
  `cryptsetup config DEV --label System` and `cryptsetup open DEV
  luks_crypt0`. After that, `setup_multidisk_one_key_decrypt` imports
  token 0 `{"type":"usec-full-crypt","keyslots":["0"]}`.
- crypttab is one line: `luks_crypt0 UUID=<luks>  none
  luks,initramfs,keyscript=/lib/usec-crypt-kit/usec-askpass`. usec-askpass
  is deepin's ELF askpass. It asks through Plymouth, reads and writes LUKS2
  tokens, and has TPM2/TCM and PIN paths. It logs to
  `/boot/usec-crypt/log/` and keeps "encrypt-backup" there.
  fstab_crypt_part_option adds `x-systemd.device-timeout=0`.
- Boot uses shim and GRUB: `grub-install --target=x86_64-efi
  --uefi-secure-boot --bootloader-id=deepin --force-extra-removable`. The
  NVRAM entry "deepin" points to `\EFI\deepin\shimx64.efi`. shim is also
  copied to `EFI/boot/bootx64.efi`, and the oem hook copies `grubx64.efi` to
  `grub.efi`. grub.cfg is written by `deepin-immutable-ctl admin deploy`
  with `GRUB_DEVICE=UUID=<Roota>`. `/boot` holds the kernels, the initrds
  and `usec-crypt`, and is chmod 700.

## What the bootstrap does

`deepin-bootstrap.sh [--luks] SERIAL ISO KEYS_DIR [HOSTNAME [TIMEZONE]]`
runs as root on the rescue stick. It uses deepin's own installer backend,
not a hand-made layout, so the install is what deepin's installer produces.

1. Sets umask 022 and checks the arguments. Then the root check, and a
   re-exec under `unshare --mount --propagation private`, so none of the
   installer's mounts (`umount -Rlf /target`, binds of `/run` and `/dev`)
   reach the rescue's own mounts. The re-exec also drops what is the
   caller's: a fixed environment, stdin from `/dev/null`, SIGPIPE at its
   default ("x13, first install" has why).
2. Chooses the disk by its whole serial only (`lsblk -r`, so a serial with
   blanks never matches one of its words). It refuses USB disks, disks with
   anything mounted, the disk the ISO is on, and any swap on another disk
   (the installer's `setup_swap`, after its `swapoff -a`, turns on every
   swap partition lsblk shows and genfstab writes each into the installed
   fstab; with none on, as with `--luks`, `generate_fstab` writes the first
   swap lsblk shows, whatever device it is). It checks the ISO's SHA-256 against the pin. The
   erase comes later (step 8).
3. Stacks the chroot: `filesystem-extra` over `filesystem` in an overlay,
   the ISO bound read-only at `/usr/lib/live/mount/medium`
   (`DI_LIVE_DIR_ENV`), and an `oem/` of the run's own made from the ISO's
   plus `deb/`. It mounts `/dev`, `/proc`, `/sys` with efivarfs, a `/run`
   tmpfs with `/run/udev` bound in, and a `/tmp` tmpfs holding `.X11-unix`.
   A fake `/proc/cmdline` carries the ISO's 6.18 install line. The rescue's
   `/lib/modules/$(uname -r)` is bound in read-only, because
   `deepin-immutable-mount-root` stops unless `modprobe overlay` succeeds;
   the script runs that same `modprobe` in the chroot before the erase.
   `/target` doesn't get the directory: nothing the hooks run there calls
   modprobe (`deepin-immutable-ctl` has no call; the intel-microcode
   initramfs hook has one, only with `IUCODE_TOOL_SCANCPUS=yes`, which is
   `no` under deepin's `MODULES=most`), and `update-initramfs -k all` and the
   ostree commits would pick it up.
4. `init_config` runs `deepin-installer-config init` and the hardware
   probes. The script checks that the merged sizes and cipher options match
   the ones above, then sets what the GUI's pages would set
   (`installer_settings`, on stdin), with `DI_INSTALL_MODE
   auto-no-first-boot`. It sets the user `bko`, and with `--luks` sets
   `DI_CRYPT_PASSWORD` (base64). The user's password (kept in
   `KEYS_DIR/deepin-password`) is not set here: it goes into a file in the
   chroot's RAM `/run`. Then it runs `init_workspace` and `init_hookslist`,
   and checks the hook list has the before_chroot, ostree and user_config
   steps (its paths hold a double slash, `tools/hooks//before_chroot`).
5. Patches the copied oem hook `in_chroot/04_set_kernel.job`, replacing
   `kernel=\`uname -r\`` with the 6.18 version. In a chroot, `uname -r` is
   the rescue's kernel, so unpatched the hook does nothing and both kernels
   stay. It adds three jobs of its own to the installer's hooks:
   - `before_chroot/02_zz_bko_scrub` clears `DI_CRYPT_PASSWORD` once
     `deepin-installer-parted` has used it, before `before_chroot/15`
     copies the whole config into the target (nothing later reads it while
     `DI_IS_AUTO_DECRYPT` is false);
   - `before_chroot/14_zz_bko_target` binds the chroot's fake
     `/proc/cmdline` over the target's fresh one (`setup_mountpoint` mounts
     a new procfs there, and `in_chroot/04`'s `setup_bootloader_x86` copies
     `nomodeset` from it into `/etc/default/grub`), and writes
     `/etc/default/grub.d/99-bko-no-os-prober.cfg`
     (`GRUB_DISABLE_OS_PROBER=true`; grub-mkconfig's default is false), so
     the grub.cfg `deepin-immutable-ctl` writes names no OS found on the
     rescue stick or the backup drive;
   - `user_config/01_bko_password` sets `DI_PASSWORD` from the `/run` file
     (the installer binds `/run` at `/target/run`) just before
     `02_setup_user_info`, after the ostree step.

   The ostree step (`deploy_persistent`, then `setup_ostree_snapshot`'s
   "First backup") commits the target before `user_config/14`'s
   `clean_password`, so a secret still in the copied config would end up in
   the ostree repos. The installed system keeps copies of the installer's
   tools, these three jobs with them (no secret in them).
6. Writes `partition_policy.json` (`partition_policy`) the way the GUI's
   `PartitionAutoManager` would: disk edit, then the new partitions, then
   the VG, then the LVs. The file holds no passphrase.
   `deepin-installer-parted` reads that from the config.
7. Gets openssh-server's debs. They come from `<iso>.debs/` if its
   SHA256SUMS checks. Otherwise the live root's apt downloads them once from
   the ISO's `DI_APT_SOURCE_DEB` (deepin's community repository) and keeps
   them there. The debs go into `oem/deb`, which the installer's own hook
   `in_chroot/08_setup_system_package` installs (`install_oem_deb_package`).
8. Only now, after every check of the ISO, its installer and the merged
   config, it turns the rescue's own swap off (zram0, through its systemd
   unit, until the end; lsblk lists it before an NVMe disk, so
   `generate_fstab` could pick it). The kernel sends no uevent when zram0 is
   reset to 0 bytes, and lsblk 2.40 and 2.41 list empty devices with the type
   udev's database still holds (seen in the rehearsal's run 2), so the script
   has udev look at zram0 again, then checks the rescue's lsblk and the live
   root's: neither may show a swap off the disk. Only then it erases the
   disk: deactivates its VGs and closes its LUKS mappings (twice, as either
   can hold the other), refuses an md, bcache or other stacked device still
   on it (wipefs would write through it to its other members), and wipes the
   disk and its partitions.
9. Runs every job in `DI_HOOKS_LIST` order (before_chroot; in_chroot;
   after_chroot; ostree; user_config; cleanup), through `hook_manager.sh`,
   as `HooksManagerPrivate::install` does, each directory's entries in
   QDir's order: by name with case ignored, which Qt does by lower-casing,
   so `_` sorts before letters (`04_set_kernel` before
   `04_setup_bootloader`; `sort -f` would fold to upper case and swap
   them). Each job's stdin is `/dev/null`.
   `deepin-installer-parted` runs through a wrapper in the chroot's `/run`
   which afterwards has udev read the disk's new partitions and LVs again,
   waits until lsblk shows a type on each, and stops if it shows a swap off
   the disk. The hooks read lsblk right after it (`shrink_filesystem`), and
   the installer's own `udevadm settle` does nothing in a chroot.
   The jobs run under `bash -e`, which doesn't say where it stopped, so a
   `BASH_ENV` file in the chroot's `/run` prints a `BKO-ERR` line for each
   command that fails in a job (its text, variables not expanded). If the run
   fails from here on, the script prints the mounts, the disk, the target's
   kernels and the kernel's last messages before it unmounts everything.
10. With the target still mounted as the installer leaves it, it:
    - checks `user_config/01_bko_password` took the password file;
    - checks the passphrase opens p3 and that crypttab is the one line above;
    - clears `DI_CRYPT_PASSWORD` in the installed
      `/etc/deepin-installer/deepin-installer.conf` once more (the
      installer's `clean_password` clears only the user and root passwords);
    - checks every swap line of the installed fstab is on the disk;
    - checks nothing in the installed system is named after the rescue's
      kernel (modules, `/boot`, the deployments, the overlay layers,
      grub.cfg);
    - removes `99-bko-no-os-prober.cfg` (the "First backup" snapshot keeps
      it), and checks the installed `/etc/default/grub` has no `nomodeset`
      (the ostree step's `delete_boot_1` mounts a fresh `/proc` again before
      `deepin-immutable-ctl admin undeploy 1`, which so reads the rescue's own
      command line);
    - installs root's `authorized_keys` into the bind source from fstab
      (`/persistent/root`), and installs the fixed host key;
    - enables ssh, and avahi if it isn't enabled;
    - greps that the user's password, and with `--luks` the passphrase and
      its base64, appear in no file of `/etc`, `/var/log`, `/boot`, root's
      home, the overlay uppers or the ostree repos (`/ostree`,
      `/persistent/ostree`: a bare repo keeps file objects as plain files);
    - prints the facts and checks that the deepin NVRAM entry is first in
      BootOrder;
    - checks last that a user who isn't root can enter the installed system's
      directories and run a program there ("x13, first install").
    It prints `BKO-DEEPIN-INSTALL-OK`.

Departures from the GUI, each made to protect the rescue machine or to keep
the rescue's media out of the result. None of them changes the installed
result, except that grub.cfg names no OS from another disk (which a GUI
install alongside other systems would):

- `DI_USE_RTC_TIME_CONFIG=false`. If true, a hook runs
  `date -s "8 hours ago"` and later `+8 hours` on the running system, runs
  `hwclock --hctosys`, and keeps the RTC in local time.
- `DI_IS_SAVE_AUTHORIZED_DATA_CONFIG=false`. If true, UOS licence data is
  `dd`'d into sectors 64–2047.
- `DI_PASSWORD_ENCRYPTION_CONFIG=false`. The password is given in plain
  text, not encrypted by the GUI's command agent.
- The three jobs of step 5: the secrets kept out of the copied config, the
  install entry's command line in the target, and no os-prober while the
  installer writes grub.cfg.

Side effects the installer has on the rescue, which the script cannot avoid:

- `rm -vfr /sys/firmware/efi/efivars/dump-*` before grub-install.
- The LUKS passphrase is on a `bash -c` command line while
  `deepin-installer-parted` formats and opens the volume. For the same
  reason a `'` in the passphrase breaks it, and `check_passphrase` refuses
  one.
- The installer's `installer_set` puts each value, including the
  passphrase's base64, on `deepin-installer-config`'s command line.

The rehearsal (`deepin-bootstrap-qemu.sh TEST_IMG ISO WORK_DIR [PORT]`,
default port 3013):

- It installs and boots deepin, then tries four experiments on copies of the
  disk. The BackShot1 cycle (backup, erase, restore, verify) is
  `backshot1/bs1-qemu.py`'s, on the guest that `GUEST_OUT=DIR` leaves.
- Run it under `cmp-run.sh --reserve 10 16` with `WEAR_TAG=deepin:rehearse`,
  on a host from `pick-host --reserve 10 16`, with WORK_DIR
  `/mnt/bko-ram/deepin-rehearse` and `DISK_DIR=/bkoscratch/deepin-rehearse`.
  A pass deletes the bulk (the fake drive with the ISO, the NVMe image, the
  stick's copy); a failure keeps it, and its WORK_DIR is moved to
  `/bkoscratch/deepin-rehearse` by hand. `testvm/janitor-rules.tsv` archives
  `/bkoscratch/deepin-rehearse` (a record, 14 days) and lists
  `/mnt/bko-ram/deepin-rehearse` (report only: `/mnt/bko-ram` is protected).
- It uses an 80 GiB NVMe disk with serial `BKODEEPINTEST`, a fake mybig512
  on USB, 8 GiB of RAM, and OVMF's Secure Boot build with an empty store.
- The rescue boot runs `--luks` under umask 077 and checks that nothing is
  left mounted or open in any namespace.
- The deepin boot types the passphrase blind for usec-askpass's Plymouth
  prompt (`omarchy/type-luks-passphrase.py`), waits for root's SSH and the
  installer's first-boot work, and checks the layout (root='s UUID against
  Roota's and `persistent_uuid.conf`'s against `_dde_data`'s, on the VG on
  `luks_crypt0`, and what is mounted at `/` and `/persistent`) and services
  above, and that dbus, NetworkManager, systemd-logind and the display
  manager (lightdm) are active. The only failed unit it lets pass is the masked cleanup timer (see
  "The system"). It records what `bs1-verify --unlock` and the journal's
  lines about usec-askpass say without checking them.
- The settled boot is a second typed one, with the same checks and no failed
  unit at all. It is the system a backup would see: the initrds written again
  and the installer purged.
- Both write `facts-NAME.log` (read-only commands, for the unknowns below)
  and `journal-NAME.log`.
- A last boot of the same disk types nothing and must not answer on SSH
  for the typed boots' time plus two minutes (at least 240 s): evidence
  the unlock was attended, not a silent TPM or key-file path. The serial
  log can't show the prompt: deepin's command line has no `console=ttyS0`.
- The settled and the untyped boot run whenever the deepin boot answered on
  SSH, whatever its checks said.
- It does not run bs1-adopt, which was never tried on deepin (item 10).

## Seen in QEMU run 4 (2026-12-13)

On the first boot, with no TPM, `--luks`, 80 GiB and 8 GiB of RAM:

- **Hooks.** All of them finish in the chroot, `grub2
  -prepare-gfxmode-detect`, `admin deploy`, `undeploy 1` and the remounts of
  `/target` included. The 5 `BKO-ERR` lines are harmless: `timedatectl`
  twice, `systemctl is-enabled` of disabled units three times.
- **openssh-server** 1:10.0p1-7+deb13u4deepin11 installs cleanly. Its unit
  is `ssh.service`.
- **Mounts.** `/` is Roota (ext4, rw), `/persistent` is `_dde_data` (ext4,
  rw) and `/persistent/ostree` a read-only bind of its `/ostree`. `/usr` is
  an overlay mounted **ro**, `/opt` and `/etc` overlays mounted rw. Each has
  three lower layers, from the top: `overlay/data/<ext>.0/<dir>-upper` and
  `ostree/data/<ext>.0/checkout/<dir>` under `/persistent`, then
  `ostree/deploy/deepin/deploy/<base>.N/<dir>` on Roota. The upper is
  `overlay/data/layer-<hash>/<dir>`, the work dir
  `overlay/data/<ext>.0/<dir>-work`. The options show `redirect_dir=on` on
  all three and neither `index=` nor `metacopy=`.
  `/var`, `/home`, `/root` and `/usr/local` (`/var/usrlocal`) are
  directories of `_dde_data`. `/ostree` and `/sysroot/ostree` are read-only
  binds of Roota's `/ostree`. `/boot` is p2; `/boot/efi` is an automount of
  p1.
- **fstab** names `/`, `/persistent`, `/boot`, `/boot/efi` (noauto,
  x-systemd.automount) and the swap by UUID, then the binds of
  `/persistent/home` and `/persistent/root`. **crypttab** is the one line
  above. LUKS2 is labelled `System`: aes-xts-plain64, pbkdf2, token 0
  `usec-full-crypt`.
- **grub.cfg**: `linux /boot/vmlinuz-6.18.56-amd64-desktop-rolling
  root=UUID=<Roota> ostree=auto … luks.crypttab=n`, with `/boot/boot` a link
  to `.`. The initrd is `/boot/initrd.img-6.18.56-amd64-desktop-rolling`; its
  line in grub.cfg wasn't recorded.
- **Initramfs.** The first boot regenerates it: deepin-installer-extra runs
  `update-initramfs -k all -u`. It then makes the "First backup", after which
  there are two deployments.
- **usec-askpass with no TPM** takes the passphrase typed at Plymouth's
  prompt.
- **dpkg's database** is `/usr/lib/dpkg/var`, in the `/usr` overlay. On the
  ISO `/var/lib/dpkg` is a link to it (read there, not on the booted system).
- **Packages.** `apt`, `apt-get`, `dpkg` and `update-initramfs` are diverted
  to `immutable-adapter.sh`, which runs `deepin-immutable-ctl admin exec --
  <command>.real` in immutable mode (read in its files, not seen run).
- **The desktop** shows a screen that asks for `bko`'s password (run 5's
  screenshots of both typed boots, 150 s and 90 s after power-on). Behind it a
  session of `bko`'s is already open: in run 5's journals lightdm opens one
  through the PAM service `deepin-lightdm-autologin`, `dde-lock` starts
  seconds later, and udisks mounts the USB drive at `/media/bko/mybig512` "on
  behalf of uid 1000". That fits the installer's `DI_QUICK_LOGIN = true`
  (`quicklogin-enabled=true` in lightdm.conf). BackShot1 must expect its
  drive mounted there, before anyone types that password.

## Seen in QEMU run 5 (2026-12-13)

On the second, "settled" boot, after the installer's first boot work:

- **Overlay defaults.** The module's `index`, `metacopy` and `redirect_dir`
  are all `N`; `redirect_dir=on` comes from the mount options.
- **grub.cfg** has two entries, the second a "Rollback to ..." to the first
  deployment, with its kernel and initrd under `/boot/immutable/<ext>.0/`.
  The default's initrd line is
  `initrd /boot/initrd.img-6.18.56-amd64-desktop-rolling`.
- **The initrd** ran `deepin-immutable-mount-root` with Roota's `root=` and
  `_dde_data`'s `--persistent=`; its `conf/conf.d/persistent_uuid.conf` is
  in it.
- **Writable**: `/`, `/etc`, `/opt`, `/var`, `/usr/local` and `/boot`.
  `/usr` is read-only, so `apt-get.real` alone can't install there. `-s`
  works.
- **dpkg's database**: `/var/lib/dpkg` is a link to `/usr/lib/dpkg/var` on
  the booted system too.
- **Timers.** `deepin-immutable-cleanup`, `apt-daily`, `apt-daily-upgrade`,
  `dpkg-db-backup` and `deepin-appstore-checkappupgrade` are enabled, and
  lastore-daemon starts transient ones (`lastoreAutoCheck`, `AutoClean`,
  `AutoUpdateToken`, `RetryPostMsg`). `lastore-auto-download` and
  `lastore-abort-auto-download` are disabled. `deepin-immutable-cleanup`
  fires about 5 minutes after a boot, so BackShot1 must hold it and lastore
  during a backup.

## x13, first install, 2026-12-13

The first install on real hardware (the laptop x13, `--luks`) ended with
`BKO-DEEPIN-INSTALL-OK`. deepin booted and the typed passphrase unlocked the
disk, but **that system was unusable** (redone the same day, next section):
dbus, systemd-resolved, systemd-timesyncd and polkit fail with "Failed to
execute ...: Permission denied", logind and lightdm fail for want of dbus, so
there is no network and no login screen, and `deepin-installer-extra.service`
(the first boot work) failed.

**Cause.** The caller ran the script with `umask 077` from a systemd-run unit,
and the script passed that on. deepin's installer and its
`deepin-immutable-mount-root` make the installed system's directories with a
plain `mkdir -p`. On Roota `/usr`, `/etc`, `/opt`, `/var`, `/home`, `/mnt`,
`/dev`, `/proc`, `/run` and `/sys`, and on `_dde_data` `/ostree/data`,
`/overlay`, `/overlay/data`, the `*-upper` dirs and
`layer-<hash>/{usr,etc,opt}` were 0700. An overlay's top directory takes the
mode of its upper dir, so `/usr` and `/etc` were closed to everyone but root.
The rehearsal ran with the default umask, where all of these are 0755, and
nothing in the script or the harness looked at the modes.

**Fix** (`b6d24066`; run 6 passed with it, and x13's reinstall used it):

- The script sets umask 022 before anything else. Each secret it writes (the
  user's password on the drive and in the chroot's `/run`, the leak check's
  patterns, the host key) and `authorized_keys` and the hooks' logs are made
  under a umask 077 of their own. The live root's copy of the installer's
  config, which holds the passphrase until `deepin-installer-parted` has used
  it, keeps the installer's mode, behind the run's 0700 tmpfs.
- Its last check, before `BKO-DEEPIN-INSTALL-OK`, stops with a list if one of
  those directories isn't readable and enterable by others, through `/target`
  and, for what lies under its mounts, through plain binds of Roota and
  `_dde_data`. Run 5's logs show 0755 for `/`, `/persistent`, its `home`,
  `var`, `ostree` and `overlay`, and for what is directly in `overlay/data`.
  They don't show the rest: that those are 0755 too rests on the comparison
  made when x13's disk was looked at, on the ISO's own modes and on the
  installer's plain `mkdir -p`. Run 6 confirmed that the check takes a good
  install. `/boot` and `/root` are 0700 on a good system too and are
  left out, as are the overlays' work dirs and the deployments' own top
  directories, whose modes run 5 didn't record (the rehearsal's facts now do).
- It also runs `dbus-daemon --version` as uid 65534 in `/target`. That is the
  view the booted system has: the installer's `delete_boot_1` mounts
  `/target` with `deepin-immutable-mount-root`, the initramfs's own script,
  and in run 5 base, layer and upper dirs there were those of the booted
  system.
- The rehearsal starts the script under umask 077, and checks on both typed
  boots that dbus, NetworkManager, systemd-logind and lightdm
  (`display-manager.service` is a link to it) are active.

**The rest of the caller's environment.** The hooks already had a fixed one
(`env -i` with PATH, HOME, TERM and LANG; the variables the hooks print are
the same in run 5 and on x13), cwd `/` (chroot's) and stdin `/dev/null`.
What the script still passed on, or used itself, is now fixed too:

- its own variables on the rescue (`LC_*`, `TMPDIR`, `BASH_ENV`, LVM's),
  which its lsblk, LVM and efibootmgr calls would see;
- stdin of the installer calls outside the hooks: ssh's pipe or a unit's
  `/dev/null`;
- SIGPIPE, which systemd ignores for a unit, and every child inherits that: a
  writer whose reader has left then gets an error instead of dying. No effect
  was seen; it differed between the two callers, so it is set.

Neither has a controlling terminal, and the installer's apt calls that
install packages set `DEBIAN_FRONTEND=noninteractive`. Resource limits are
left as the caller has them: nothing in either log points to one.

## x13, reinstall, 2026-12-13

With `b6d24066`, 21:23 to 21:28 UTC, after the user's OK for a second erase:
exit 0, `BKO-HOOKS-OK` (189 s), `BKO-DEEPIN-INSTALL-OK`, deepin first in
BootOrder. A separate read-only look at the disk showed 0755 on every
directory that had been 0700.

Two boots on 2026-12-14, each with the passphrase typed at the machine and
then checked over SSH (logs: Bigfoot, `~/backotter-work/deepin-x13-20261213/`,
`boot1*` and `boot2*`):

- **First boot**: it had waited about 7.5 hours at the passphrase prompt.
  The first-boot work succeeded; dbus, NetworkManager, logind, the display
  manager, ssh and avahi were active. "degraded" by one unit,
  `coredump-reporter.service`: its timer has `OnBootSec=5m`, already past
  after the long wait, so it ran before `/var/log/deepin` existed.
- **Second boot**: "running", no failed unit.
- x13 has a TPM; the typed passphrase unlocks the disk as in QEMU. The LUKS2
  header has one pbkdf2 keyslot and the one token, `usec-full-crypt`.
- deepin mounts the BackOtter stick's partitions under `/media/bko` on both
  boots, without anyone logging in: lightdm opens a session for `bko` behind
  the lock screen.

## The installed system, read on x13 (2026-12-14)

- **Overlays.** `/usr`, `/etc` and `/opt` each have one upper and three
  lowers, topmost first: `/persistent/overlay/data/layer-<hash>/X` (upper),
  `/persistent/overlay/data/<ext>.0/X-upper`,
  `/persistent/ostree/data/<ext>.0/checkout/X`, and on Roota
  `/ostree/deploy/deepin/deploy/<base>.N/X`. The chain: the first line of
  `/persistent/ostree/data/status.list`, that id's `config` (`upper=`,
  `lower=`, `opt_upper=`, `opt_lower=`), then
  `checkout/usr/share/deepin-immutable-ctl/state/ostree-parent` for the base.
- **Layers merge at boot.** With a `merge_modification_flag` in `<ext>.0`, the
  initramfs merges the upper into `<ext>.0/*-upper` and starts an empty upper.
  `admin status -d booted` shows `MergeModification` and `PendingClean`. The
  merge leaves `*.trash` dirs, which the cleanup job removes.
- **Two deployments** after the first boot, always: the installer's first boot
  work ends in `admin deploy --backup`, the GRUB entry "Rollback to ...". It
  has its own base checkout (`.1` and `.2` of one commit) and a `var-upper`
  that is mounted over `/var` when it is booted.
- **The initrd** was regenerated once, by `update-initramfs` through deepin's
  wrapper; the deploy only copied it to `/boot/immutable/<ext>.0/`. The
  rollback entry boots that copy.
- **Roota's raw `/etc`** holds `fstab` (the live one, byte for byte) and
  `lsb-release`, and no os-release. `/boot/boot` is a link to `.`, and every
  path in grub.cfg goes through it.
- **usec-askpass** (disassembled) reads no token and no TPM unless crypttab
  says `tpm2-device=`; it asks through Plymouth. Nothing but the installer
  names `usec-full-crypt`.
- **What a restore must keep**: about 168,000 hard-linked inodes (lost links
  would triple Roota's data), overlay whiteouts and `trusted.overlay.opaque`,
  6 programs with file capabilities, one `+i` file, ACLs, grubenv. Overlay
  origins need no rewrite. `ostree fsck` passes on all three repos
  (`/ostree/repo`, `/persistent/ostree/repo`, `/boot/immutable/repo`).
- **Jobs**: `deepin-immutable-cleanup.timer` fires 5 minutes after the
  kernel's start (the wait at the passphrase prompt counts) and runs
  `admin deploy --auto-refresh`; lastore's units are transient and D-Bus
  started.

## Seen in QEMU run 7 (2026-12-14)

- **A third boot**, past the cleanup job, changes no deployment, grub.cfg or
  file of `/boot`.
- **The rollback entry** boots (by `grub-reboot`), "running", and the default
  after it. The visit makes that deployment's layer and its `*-upper` and
  `*-work` dirs, so a file comparison comes before it.
- **Another keyscript works**: BackShot1's, at
  `/usr/local/lib/backshot1/unlock-key`, installed through deepin's
  `update-initramfs` wrapper, unlocks from the drive with nothing typed, and
  asks for the passphrase without the drive.
- **The LUKS2 token isn't needed**: without it the typed passphrase unlocks.

## Restore cycles in QEMU (2026-12-14)

On Cinqcent, run 7's encrypted guest. c: a whole BackShot1 cycle (backup,
erase, restore, `bs1-verify`, rollback visit); stick: `deepin-stick-qemu.py`.

| run | commit | result |
|---|---|---|
| c1 | `f7280556` | FAIL before any erase: `bs1-deepin` refused the unbooted rollback's missing layer; the drive's mode kept the LUKS2 header out (`654337b6`) |
| c2 | `ab356be7` | backup PASS, restore FAIL at pvcreate: the old LVM came back under the kept header's old key (`3e0c944c`) |
| c3 | `3e0c944c` | restore and boot PASS; verify FAIL on the harness: another graphics card than the install's made dde search for a GRUB screen mode; symlinks counted as hard links (`059bfe6b`) |
| c4, c5 | `059bfe6b` | verify PASS, attended and hands-free; the rollback visit FAILed: the harness's typed Enter most likely hit deepin's "roll back?" question (`01a3e16d`) |
| c6 | `01a3e16d` | verify FAIL on one file: the power mode's tlp drop-in, written after 5.5 minutes idle (`92d0d22b`) |
| c7 | `01a3e16d` | **PASS**, hands-free, with the rollback visit and a confirmed rollback |
| c8, c9 | `92d0d22b` | **PASS**, attended and hands-free |
| stick1 | `5a4a9120` | comparison clean; FAIL on the NVRAM entry, which the harness had let OVMF delete (`9eaa43ce`) |
| stick2 | `9eaa43ce` | **PASS**: the stick's backup of a switched-off deepin, its restore with the kept header, one without it, both booted; both disks against the original before their first boot: 0 unexpected of about 682,500 paths, GPT, LUKS2, LVM and filesystems |

Differences in stick2: 78,023 hard-linked symlinks come back separate
(bazzite.md), load's own log, and without the kept header the new container's
own salts, digest, sequence number and missing token. **The user approved this
restore output, for encrypted deepin, on 2026-12-14.**

Unencrypted deepin (`deepin-bootstrap-qemu.sh --plain`, `fc0fbcbf`: install,
third boot and rollback PASS): the stick's backup, restore and boot **PASS**
(stickD, `9eaa43ce`), 0 unexpected differences; besides the above, /boot's ext4
journal lacks the `journal_incompat_revoke` flag. **Approved by the user on
2026-12-14.** Its BackShot1 cycle p1 (`92d0d22b`) passed up to `bs1-verify`,
then the harness crashed at the rollback visit; p2 (`faf035f3`) **PASS**es,
the visit and a confirmed rollback included.

- deepin never confirms a rollback by itself: it asks and waits. During the
  visit press nothing.
- After a confirmed rollback the default boots on the rollback's own initrd,
  without BackShot1's keyscript: the passphrase is asked for until `bs1-adopt`
  runs again (that rerun is untested).

Logs: cinqcent, `~/backotter-work/deepin-results` and
`/bkoscratch/deepin-rehearse/c*-out.log`.

## The run on x13 (2026-12-14)

Run `deepin-25-20261214-140342`, scripts and bko-holt from `b77a60cd`
(`holt/src` as in `92d0d22b`), hands-free (family D), repository on Bigfoot's
REST server. The user approved the erase. **PASS**:

- `bs1-adopt`, then one reboot unlocked by the drive. Deepin's cleanup job had
  failed on the boot before: adopt's `update-initramfs` held
  deepin-immutable-ctl's lock when its timer fired. Harmless; the next boot's
  ran. Adopt later than 5 minutes after a boot, or reboot after it as here.
- Phase 1: 642,156 files, 37.7 GiB, 7.0 GiB stored; `check --read-data` clean.
- Phase 2: `nvme0n1` (214532A60C34) erased, restored with the kept LUKS2
  header, PASS in about 11 minutes.
- The restored system booted by its own NVRAM entry, `UNLOCK=drive`, "running".
  `bs1-verify`: 682,628 files compared, 0 unexpected; the deployments, /boot,
  grub.cfg, link counts and LUKS2 metadata the baseline's; `ostree fsck` clean.
- The rollback entry (by `grub-reboot 1`, the passphrase typed, deepin's
  question left alone): `BOOT: rollback: PASS`. It presents the fixed host key
  on x13. The visit's own stop leaves lastore-daemon and the cleanup timer
  "failed", which is c7's "degraded". The default after it:
  `BOOT: default: PASS`, `UNLOCK=drive`.

x13 now runs the restored deepin. Records: Bigfoot,
`~/backotter-work/backshot1-runs/214532A60C34/deepin-25-20261214-140342` and
`~/backotter-work/deepin-x13-run`. `release-drive` left the stick's
`/media/bko/Ubuntu-Server 26.10 amd64` and `BACKOTTER` (auto-mounted by
deepin) and said "NOT SAFE TO PULL"; unmounted by device instead. It only
ever unmounted the drive's own label; since then it unmounts what a desktop
mounted of the disk's other partitions too (README, "Pulling the drive").
Not run on x13 yet.

## After merging main (2026-12-14)

`84af5e64` merges origin/main `78305652`. On `3ebd8d85`, in QEMU: a hands-free
cycle with both rollback steps (c10) and `deepin-stick-qemu.py` with the
encrypted and the unencrypted guest (stick3, parts A, B and D) **PASS**, 0
unexpected differences. `bs1-release` changed after that (`ae987cc2`), with
unit tests only.

For the main machine: the merge into `main`, and the HoltTest guest. The QEMU
guests are on cinqcent, `/bkoscratch/deepin-rehearse/guest/deepin25` (LUKS2,
its `luks-passphrase` beside it) and `deepin25-plain`; a new rescue image is
needed before a stick knows deepin.

## The farm guest (2026-12-14, main)

`deepin25`, the encrypted guest above (run 7's GUEST_OUT, the disk as its
third boot left it), is a HoltTest2 source, family Obscure (HoltTest1's
1Obscure), and a HoltTest2 source only: immutable deepin has no vm-update path
(in-guest.sh has no section for `deepin-immutable-ctl`, whose upgrade is
untested, below), so guest/spec.json lists it as excluded and GuestTest2 has
no cell for it. The unencrypted `deepin25-plain` isn't registered: the LUKS
guest covers more of bko-holt, and the harness unlocks it as it does Omarchy's
(below). Its folder:

- `deepin25.qcow2`, the 80 GiB NVMe disk (17.7 GiB allocated: 7.0 GiB used
  in Roota, 7.2 GiB in _dde_data, 0.5 GiB in /boot), with a `fresh-install`
  snapshot; `uefi-vars.fd`, the install's store (BootOrder first: `deepin`,
  `\EFI\deepin\shimx64.efi`); `id_ed25519` (root); `luks-passphrase`, typed on
  the keyboard through QEMU's monitor (`omarchy/type-luks-passphrase.py`:
  usec-askpass asks through Plymouth), as ht1.sh, compare.py and vm-update do
  for a guest whose first passphrase file is that one.
- `vm-run-options`: `--uefi --no-secure-boot --guest-vars uefi-vars.fd
  --disk-bus nvme --disk-serials BKODEEPINTEST --vga virtio --memory 4096`.
  `--no-secure-boot`: the install's firmware was OVMF's Secure Boot build with
  an empty store (Secure Boot off), and ht1.sh boots a guest on copies of its
  own store (GVARS: through deepin's NVRAM entry, as x13) only with it. The
  install's NVMe disk and serial. `--vga virtio`, new in vm-run for this guest:
  the card it was installed on, as bs1-qemu.py's guest_vga gives it (run c3).

A check boot of that folder on Cinqcent (vm-run with those options,
`--snapshot`, the passphrase typed as ht1.sh types it): SSH after 41 s,
"running" with no failed unit, booted by Boot0002 (deepin's entry), the
virtio GPU, the layout above. Not published yet: Chopin has the folder as
`vms/deepin25` (sha256 of the disk the stage's), but `vm-store publish deepin25
--no-relink --dry-run` refuses it, as a raw copy of 17.73 GiB would leave
183 GiB on the mirror, under its 200 GiB floor (store README, "The floor":
`VM_STORE_FLOOR_REFLINK=1`, the copy being a reflink on Chopin's XFS, or a
lower floor, is the user's call). Until then Cinqcent has it behind the by-hand
link `~/backotter-work/vms/deepin25` -> `/bkoscratch/deepin25-stage/deepin25`
(janitor-rules.tsv parks it 30 days). Once published (state-less: an `i`
version), remove that link and the stage folder, run `vm-store link deepin25`
on Cinqcent (link refuses to replace a link to somewhere else), and
`vm-store relink-caches deepin25` for the other cache hosts.
`testvm/make-deepin.sh` (rebuild-one.sh's recipe) builds it again: the
rehearsal with no experiments and GUEST_OUT, then the options and the
snapshot; not run yet. Its inputs on Chopin: `rebuild-inputs/deepin25` (the
ISO) and `rebuild-inputs/deepin25-rescue/rescue-test.img`
(backotter-live-linux-dev.20261212.cf9c247-amd64.img, the image run 7 used).

Registered in classes.json (Obscure, holt.uefi), holt/spec.json,
estimates.tsv and ram-sizes.tsv (both estimates: D 27, MEM 5, so Chopin or
Cinqcent only), holttest1all.batch's 1Obscure; held in holds.json until its
first HoltTest2 PASS gave holt/tests/corpus its dump (golden_plans.rs fails
on a source without one; released 2026-12-15, below). Its first run, the owner's, from the Mac:
`T2_UNHOLD=deepin25 testvm/test2/t2 HoltTest2 deepin25 --hosts cinqcent`.
Then the corpus dump (corpus README, "Adding a source"), the measured peak in
ram-sizes.tsv, the hold's line out. Not yet known for HoltTest: whether the
source's boot must wait out deepin-immutable-cleanup.service (5 minutes after
the kernel starts) before ht1.sh powers it off, as BackShot1's tools do (plan
item 8); the run will say.

The first run (`t2h-20261214T1941-c179`, at `23e3e6bf`) FAILED on the
harness's side only: ht1.sh dumped without the LUKS2 header, so load made a
new container (no `usec-full-crypt` token, `sequence_id` 3, not 5), and
judge.py fs knew no deepin rule for load's log in
`/persistent/var/log/bko-holt`. ht1.sh now keeps the header for a deepin
source (`dump --keep-luks-header`, as BackShot1 and the stick do; aeon's
path), and judge.py fs's `DEEPIN_STAGE` excuses that log and
`persistent/var/log`'s times only, in place of the generic boot-stage rules:
the stage regenerates nothing, so `/boot` and the ESP are held to the
source's.

The run after those fixes (`t2h-20261215T0027-33f7`, at `b8ad3c63`, cinqcent)
PASSED: fsmeta 0 differences (78026 excused as the boot stage's: load's log
and its directory, and 78023 hardlinked ostree symlinks restored as separate
symlinks), the dumps 0 differences (32 ignored, of 1128 fields), the restored
disk booted through deepin's NVRAM entry; disk peak 22.8 GiB, now in
ram-sizes.tsv (D 26, MEM 6). Its corpus dump first failed
`collect-dumps.sh --scan` on Cinqcent (the guest's NVMe serial left in the
UTF-16 bytes of OVMF's NVMe boot entry, `load_option_hex`), so the hold
stayed until redact gave names in blobs stand-ins of the same length
(`9897f63a`).

The corpus dump went in on 2026-12-15, from the same PASS (corpus README,
"Adding a source"): collected and built twice on Cinqcent in a private
directory (the same sha256, 29 identifiers, a plan of 256 lines, check_plan
ok), `--scan` 0 findings on all six farm hosts and leakscan 0 on the Mac;
golden_plans' report differed in deepin25 only (new, no invariant broken),
plan.txt and plan.json blessed, no other guest's files changed, and
`holt-warm test` passed. Its plan puts the source's LUKS2 header back
(`luksHeaderRestore`, no luksFormat), restores the VG with `vgcfgrestore`,
restores /boot, the ESP and the deployments verbatim and makes the `deepin`
NVRAM entry: no chroot, no update-initramfs, no update-grub, no grub-install.
The hold's line is out of holds.json, so HoltTest2 runs deepin25 without
`T2_UNHOLD`. Still open: the publish (above).

## Unknowns that need a run

- A real `deepin-immutable-ctl upgrade`, and whether it keeps an
  initramfs-tools hook.
- A real `apt-get install` on the booted system (a purge worked).

## The plan: full support

Approved by the user on 2026-12-14, in the full version: rollback, automatic
unlock and stick backups included. The reviews behind it (code at `f1d6298b`
and x13): Bigfoot,
`~/backotter-work/deepin-x13-20261213/plan-review.json`.

**Landing order.** deepin's `osrel` row lands in the same commit as the boot
stage, or after it. Without the stage, load's generic path finds Roota's raw
`/etc/fstab`, erases the disk, then fails in a chroot whose `/usr` is empty.

### bko-holt

1. **Detection**: `ID=deepin` plus deepin's own files, tested before
   `ostree::detect`, which both `/run/ostree-booted` and `ostree=auto` would
   trigger. The sources are then `/`, `/persistent`, `/boot` and `/boot/efi`.
2. **Dump** records Roota's, `_dde_data`'s and `persistent_uuid.conf`'s UUIDs,
   status.list and each deployment's base. It refuses: a deepin that is not
   immutable, `deepin-immutable-writable` enabled, a deploy running, a merge
   or clean pending.
3. **LUKS**: a note in dump advises `--keep-luks-header`; load's message for
   the missing key says what deepin's key is. Keeping the header stays optional
   (user, 2026-12-14): BackShot1 and the stick keep it, a plain dump only
   advises it. A container made without the header keeps the source's own key
   derivation (user, 2026-12-14): type, hash and cost, pbkdf2 with sha256 and
   the source's iterations, not cryptsetup's benchmarked argon2id. load copies
   a passphrase slot's cost and skips a slot that a token names, as it holds a
   machine's key (TPM2, FIDO2, clevis, a recovery key). `usec-full-crypt` is
   the exception: the installer imports it for the slot of the passphrase typed
   into it, and that passphrase opens the slot with or without the token. Only
   deepin's token may name the slot and only one such slot may be there; it
   then goes before a slot that no token names, such as a key file's the owner
   added, which may be far cheaper. Else the old rule stands: the first slot
   that no token names, or with none cryptsetup's default, and the plan says so
   (`luks_passphrase_keyslot`). Where GRUB reads /boot through the container
   (not on a stock deepin: its /boot is a partition of its own), layload.md's
   rule ("Encryption") begins with the same slot. The volume key, the salts
   and the token still come back only with the kept header.
4. **Boot stage**: regenerates nothing. It checks the marker
   (`persistent/ostree/data/status.list`), `/boot/boot`, every kernel and
   initrd of both GRUB entries, the UUIDs, and each deployment's base; then
   makes the NVRAM entry and logs to `/persistent/var/log/bko-holt`.
5. **From the stick**: an installed deepin that is switched off is recognised
   and backed up.
6. **Scenarios**, the README's list, the `osrel` row.

### BackShot1 and the test tools

7. `is_ostree` false on deepin, a **bs1-deepin** tool (preflight, record,
   compare, rollback boot check), the kept LUKS header, `ostree fsck` and the
   token in verify.
8. **Jobs**: wait until the cleanup job has run once, then mask it and
   lastore for that boot (`--runtime`).
9. **Manifest**: the raw layer paths mapped to `/etc`, `/usr`, `/opt`, `/var`,
   `/home` and `/root`; narrow churn rules from a two-boot comparison; boot
   files and link counts compared as they are.
10. **Automatic unlock** by initramfs-tools (family D), if the keyscript run
    below shows that it can work, through deepin's `update-initramfs` wrapper.
11. **ostree_paths.py, vm-mount, vm-chroot, compare.py**: a deepin root from
    its layers, for HoltTest and the fsmeta/judge comparison.

### Runs

12. QEMU: a third boot past the cleanup job, the rollback entry, BackShot1's
    keyscript; then full cycles, attended and hands-free, and a restore
    without the kept header (a new container must boot too).
13. x13: a real cycle. **Erasing it needs the user's OK**, as does the A100.
14. The user approves the restore's output on the fsmeta/judge comparison.
    The HoltTest guest is added on the main machine, not from this branch.

The user approved that run's restore comparison on 2026-12-15, the 78023
hardlinked ostree symlinks restored as separate symlinks included. The gate
(docs/os-branches.md) names an A100 run for its real-hardware step; deepin's
BackShot1 PASS was on x13 ("The run on x13"), and its bs1-all row is in
rows.json (`lib-deepin-x13`).
The user ruled on 2026-12-15 that the x13 run counts in place of the A100 run:
deepin has passed the gate and is supported.
