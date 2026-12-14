# deepin 25.3.0 on the Thinkpad: groundwork for BackShot1

Status, 2026-12-14: the install-and-boot rehearsal in QEMU **PASSes** (run 6,
`b6d24066`, on Chopin). Written: `testvm/realworld/deepin-bootstrap.sh` (the
install), `testvm/realworld/deepin-bootstrap-qemu.sh` (its QEMU rehearsal) and
`testvm/test2/tests/test_deepin_bootstrap.py` (its unit tests). bko-holt and
BackShot1 are unchanged; the last section lists what they lack, so no backup
or restore of deepin has been tried. The first install on real hardware (x13,
2026-12-13) booted but was unusable, because the script passed its caller's
umask on to deepin's installer. The fixed script passed run 6 and then
reinstalled x13, where both typed boots were good ("x13, reinstall" below).
Apart from what is marked as seen in QEMU or on x13, the findings below come
from reading the ISO's files and deepin-installer's source.

The six runs, all on 2026-12-13:

| run | commit | result |
|---|---|---|
| 1 | `766308f5`'s scripts | stopped before the erase: `DI_HOOKS_LIST`'s paths hold `//`, which our check didn't take |
| 2 | `ce6047fe` | stopped before the erase: lsblk still showed the rescue's zram0 as swap (a stale udev entry) |
| 3 | `19812a70` | stopped in `before_chroot/13_mount_persistent`: `modprobe overlay` found no modules for the rescue's kernel |
| 4 | `bce6c21c` | installed, booted and unlocked; two checks failed on wrong expectations of the harness |
| 5 | `17677e2e` | **PASS**: install (hooks 379 s), first boot and settled boot unlocked by typing (SSH at 35 s each), no failed unit on the settled boot, the untyped boot stays locked for 240 s |
| 6 | `b6d24066` | **PASS**, with the script started under umask 077: the same boots as run 5, plus the directory modes, and dbus, NetworkManager, logind and the display manager active on both typed boots |

Logs: chopin, `/bkoscratch/deepin-rehearse/r1-state` to `r6-state`.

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

- It is an install-and-boot rehearsal only. A BackShot1 rehearsal (backup,
  restore, verify) of deepin needs items 1–6 and 9–12 below first: bko-holt
  dump refuses `ID=deepin`, bs1-backup's ostree preflight needs rpm-ostree,
  and backshot1 refuses attended and ostree cycles.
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
- With `bko`'s session open, deepin mounts the BackOtter stick's partitions
  under `/media/bko` (seen on the first boot, not on the second, where
  nobody had logged in).

## Unknowns that need a run

- Whether the GUI's unattended mode sets keys this script does not, such as
  `DI_COMPONENT_PACKAGES`, `DI_CM_*` or `DI_FULLDISK_MULTIDISK_DEVICE`.
- Whether the plan's sectors match the GUI's exactly. The rules are taken
  from source, not observed.
- What the installed system looks like booted:
  - whether a later deploy or update also regenerates the initramfs, and
    whether any of these drops an initramfs-tools hook;
  - whether an `apt-get install` through deepin's wrapper works on the booted
    system;
  - churn per boot under `/persistent` (run 5's `facts-settled.log` has
    counts of the files written since the boot, not analysed);
  - whether a keyscript other than usec-askpass still boots.
- What usec-askpass does where there is a TPM. The installer binds nothing to
  it (`DI_IS_AUTO_DECRYPT` is false, so crypttab has no `tpm2-device=`), but
  with a TPM it adds `rng_core.default_quality=1000` to the kernel's command
  line, and the askpass has TPM and PIN paths of its own.

## What bko-holt and BackShot1 are missing

Line numbers are at commit `9cb51392`, except those the 2026-12-11 review
added (at `efabb6b6`). Sizes: S is under a day, M a few days, L a week or
more.

### bko-holt

1. **deepin's OS identity** (S). There is no `osrel` row for `ID=deepin`
   (`holt/src/osrel.rs` around line 284), so dump refuses deepin outright
   (`holt/src/lib.rs:177` `osrel::check_supported`, before the report is
   built), and load refuses it too (`holt/src/load/layout.rs:290`).
2. **deepin is taken for Fedora-style ostree** (S). `holt/src/ostree.rs:24-31`
   `detect` returns true on `/run/ostree-booted`, which deepin's initramfs
   writes. Everything ostree-specific downstream then applies: stateroots,
   `/sysroot`, deployments, the ostree boot stage. deepin must be detected
   first and kept out of that path.
3. **A deepin-immutable dump reader** (M–L). It needs a new
   `deepin_immutable.rs` that records Roota's repo and deployment, the
   `/persistent` layout, `status.list`, `persistent_uuid.conf` and the
   overlay uppers, wired in at `holt/src/report.rs:2456-2547` next to
   `ostree::detect`. `holt/src/boot.rs:1079,1092` also reports this
   generator as "prebuilt".
4. **The LUKS2 token and PBKDF** (S–M). On the luksFormat path,
   `holt/src/load/commands.rs:9875` `luks_passphrase_keyslot` skips
   token-bound keyslots. Its note is at 2674 and in
   `holt/src/load/jsonout.rs:800-802` (`tokens_json`). deepin binds keyslot
   0, the only one, to the non-systemd token `usec-full-crypt`. That path
   recreates no LUKS2 token at all (load has no `cryptsetup token import`;
   its JSON lists tokens only as ones to enrol again), so:
   - (a) keep the source's pbkdf2 parameters for the new keyslot and
     re-import the `usec-full-crypt` token JSON bound to it (or show that
     usec-askpass works without the token); or
   - (b), preferred: restore with `--keep-luks-header`
     (`holt/src/luksheader.rs:178ff`, `holt/src/load/commands.rs:2970-3070`),
     which keeps the token, label and keyslots byte for byte. dump writes
     kept headers to `/run/bko-holt/luks-headers` (RAM,
     `holt/src/luksheader.rs:24-25`) unless `--luks-header-dir` says, so
     BackShot1's `dump_flags` (`bs1-backup:216`, sysupdate systems only
     today) must emit `--keep-luks-header DEV --luks-header-dir $1` on
     deepin, putting the header beside layout.json, where `bs1-backup:548`
     and load read it.
5. **The mount tree** (M). The tree needs Roota at `/` (not a deployment),
   `_dde_data` at `/persistent`, and no writes through the overlays:
   `holt/src/load/commands.rs:6019-6060`. The fstab bind lines (`/home` and
   `/root`, from inside `/persistent`) are most likely skipped already, with
   a note: `resolve()` resolves only `/dev/` paths and `TAG=value`
   (`holt/src/report.rs:402-437`), and `mounted_device_at` ignores alias
   mounts (`holt/src/load/commands.rs:6002`). The scenario test (item 8)
   should confirm it.
6. **A deepin boot stage** (M). It needs a new `load/deepin.rs` modelled on
   `holt/src/load/ostree.rs:219-250` `ostree_boot`:
   - put back `/boot` and the ESP verbatim (shim, grub, `grub.efi`,
     `usec-crypt`);
   - check that grub.cfg's `root=` UUID, the initrd's
     `persistent_uuid.conf` (grub.cfg has no `persistent=`) and crypttab
     still match;
   - recreate the `deepin` NVRAM entry (`efi_entries`) and log to
     `/persistent/var/log`.

   It is dispatched in `boot_stage` at `holt/src/load/commands.rs:7109-7114`,
   with markers at `holt/src/other/mod.rs:333`,
   `holt/src/load/status.rs:530` and `holt/src/load/reformat.rs:558`.
   Today `holt/src/load/ostree.rs:143,152` refuses LUKS and LVM. The generic
   Linux path would be wrong here: it needs etc/fstab at 7139, runs
   update-initramfs at 8680, grub-install at 7515 and update-grub at 8302.
7. **Overlay origins** (probably none; the rehearsal's mountinfo
   confirms). deepin passes no `index=`, and its kernel builds overlayfs
   with the index off (see "The system"). By holt's own analysis
   (`holt/src/ovlorigin.rs:5-10`), the upper root's origin is checked at
   mount only with the index on, and an entry whose handle can't be decoded
   is taken as "origin unknown" (`:36-39`). `trusted.overlay.redirect`
   holds a lower path, not a file handle (`:80`), and a restore keeps paths.
   What is left is small: an entry's `trusted.overlay.origin` decoding to
   an unrelated inode on the restored ext4 lower. Only if that matters
   would the SteamOS rewrite (`holt/src/ovlorigin.rs`,
   `holt/src/load/steamos.rs:774-800`) be generalized.
8. **Scenarios and tests** (M). It needs a deepin scenario in
   `holt/src/scenarios.rs`: GPT, ESP, `/boot`, LUKS2 with the usec token,
   LVM, and two ext4 filesystems with the persistent tree.
   `luks_lvm_tree` at line 878 covers the generic part already.

Already generic, and unchanged by deepin:

- GPT, and LUKS2's UUID, label and cipher;
- LVM by `vgcfgrestore` (`holt/src/load/commands.rs:3074-3130`);
- `mke2fs -U` and `mkswap -U` (4488).

UUIDs are always kept: `--new-uuids` is refused at
`holt/src/load/commands.rs:650`. That matters because grub.cfg,
`persistent_uuid.conf` and crypttab name UUIDs.

### BackShot1 (`testvm/realworld/backshot1/`)

9. **bs1-luks** (M).
   - Its `/run/ostree-booted` tests take deepin for Fedora-style ostree:
     `:1474` gives it family A ("bko-holt load refuses LUKS there");
     `lk_generator` (`:208-209`) returns `prebuilt`, so `lk_remake` never
     reaches its initramfs-tools arm (`:258`), and the `prebuilt` arm
     (`:272`) does nothing without moss. deepin must not be taken as ostree
     there; its generator is initramfs-tools.
   - `lk_ks_ours` at `:391-399` rejects any keyscript other than none,
     BackShot1's or decrypt_keyctl, so usec-askpass is refused (`:1614`
     records it).
   - What family D writes is writable on deepin: `/etc` (an rw overlay),
     `/etc/initramfs-tools/hooks` (`LK_ITH_HOOK`, `:123`), `/boot` (ext4),
     and `UNLOCK_KEY` (`:104`, `/usr/local/lib/backshot1/unlock-key`),
     which lands in `/persistent/var/usrlocal` through the `/usr/local`
     bind. The family-D hook at `:1894-1906` is never reached (family A is
     set first). The open question is whether `deepin-immutable-ctl` deploy
     or update regenerates the initrd and drops the hook.
   - A hands-free family needs the usec token and askpass understood first,
     so deepin stays attended (family A) until then.
10. **bs1-adopt** (S–M). Its ostree refusal (`:216-219`, with an
    `rpm-ostree install` hint) is inside `pkg_install`, which runs only when
    sshd (`:827-828`), python3 (`:841`), findmnt/lsblk or avahi-daemon
    (`:913-914`) is missing. deepin-bootstrap.sh installs openssh-server and
    enables avahi, so bs1-adopt may never reach that branch; it takes the
    distro from os-release's ID (`:143`) and doesn't refuse an unknown one.
    What it does on deepin is untested. Whether apt works on the booted
    system (`/usr` read-only) is an unknown above; a deepin branch may need
    deepin-immutable-ctl's or deepin-immutable-writable's way to make
    `/usr` writable.
11. **bs1-common, bs1-backup, bs1-verify, backshot1** (M).
    - bs1-common: `is_ostree` (`:167`), `root_mount=/sysroot` (`:258`),
      `UPDATERS` (`:270`), and `internal_mounts` (`:362`), which builds the
      backup tree from the layout's `backup_sources` on any `is_ostree`
      system.
    - bs1-backup: `:160-166`, `217` (the updater check), `387`
      (`unhinted_check` skipped on ostree), `435`, `484-488`, `535`,
      `622-625` and `683-686`. Its `ostree_preflight` needs rpm-ostree
      (`bs1-ostree:112-118`), so phase 1 dies on deepin.
    - bs1-verify: `:106` (`--boot` accepted on ostree), `:378-383` and
      `493-523`.
    - backshot1: `:533` refuses attended runs and `:536` refuses runs whose
      info says ostree, so a deepin cycle can only be restored by hand
      today.
12. **A bs1-deepin tool** (M). Like bs1-ostree and bs1-abroot, it would
    record and check the deployment (`deepin-immutable-ctl admin status`,
    `status.list`), the persistent UUID and the kernel, run preflight
    (pending deploys, lastore jobs) and verify that the same deployment
    booted.
13. **bs1-manifest and ostree_paths.py** (M).
    - bs1-manifest: churn paths for `/persistent` (`:140`), the logical path
      mapping from the upper dirs to `/usr`, `/etc` and `/opt` (`:651-670`),
      and the hardlink counts of the ostree checkout (`:1658-1676`).
    - `testvm/ostree_paths.py` (compare.py, vm-mount and vm-chroot use it
      too; backshot1 copies it, `:220`, `:293`) works on paths from the
      physical root, and its `_DEPLOYMENT` pattern (`:65`) matches deepin's
      base deployment `ostree/deploy/deepin/deploy/<commit>.0`. So
      `is_ostree()` (`:89-90`) is true on deepin's Roota, and
      `default_deployment()` (`:158-170`), finding no BLS entry with
      `ostree=`, returns the only deployment; `logical()` then maps its
      `etc/` to `/etc`. That is wrong for deepin, whose live `/etc` is the
      overlay with its upper in `/persistent/overlay/data/layer-<hash>/etc`:
      deepin's paths are mislabelled, not missed. deepin has to be told
      apart (by `persistent/ostree/data` or `status.list`, say) and mapped
      from the overlay uppers.

Rough total: about 5–8 weeks of work by the sizes above (item 7 probably
none), or 2–3 weeks of elapsed time only with several sessions in
parallel. The bko-holt pieces (2, 3, 5, 6) and BackShot1's (9–13) can go on
in parallel once a rehearsed install shows the booted layout, which answers
most of the unknowns above.
