# deepin 25.3.0 on the Thinkpad: groundwork for BackShot1

Status, 2026-12-11: groundwork only, **not yet rehearsed**. Written:
`testvm/realworld/deepin-bootstrap.sh` (the install),
`testvm/realworld/deepin-bootstrap-qemu.sh` (its QEMU rehearsal) and
`testvm/test2/tests/test_deepin_bootstrap.py` (32 unit tests, pass on
bash 3.2). Nothing has booted or installed. The user paused this work
before the rehearsal. The findings below come from reading the ISO's files
and deepin-installer's source. bko-holt and BackShot1 are unchanged; the
last section lists what they lack.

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
  for `/usr`, `/etc` and `/opt`
  (`/persistent/overlay/data/<id>/<dir>-upper`), `/var`, `/home` and
  `/root`.
- The initramfs script `scripts/ostree` reads `root=` and `persistent=`
  (the latter also from `conf.d/persistent_uuid.conf`). It runs
  `deepin-immutable-mount-root --root= --persistent= --kmsg`, a 1234-line
  sh script that builds the overlays, then writes `/run/ostree-booted`.
  `init-bottom/immutable` runs `deepin-immutable-writable trigger`.
- fstab binds `/persistent/home` onto `/home` and `/persistent/root` onto
  `/root`.
- Packages are installed with apt, through the overlay. The installer's
  `install_package` calls `install_package_apt`; its `_by_immutable` branch
  is commented out.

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

1. Checks the arguments. Then the root check, and a re-exec under
   `unshare --mount --propagation private`, so none of the installer's
   mounts (`umount -Rlf /target`, binds of `/run` and `/dev`) reach the
   rescue's own mounts.
2. Chooses the disk by serial only. It refuses USB disks, disks with
   anything mounted, and the disk the ISO is on. It checks the ISO's
   SHA-256 against the pin. Erasing takes the same steps as the siblings.
3. Stacks the chroot: `filesystem-extra` over `filesystem` in an overlay,
   the ISO bound read-only at `/usr/lib/live/mount/medium`
   (`DI_LIVE_DIR_ENV`), and an `oem/` of the run's own made from the ISO's
   plus `deb/`. It mounts `/dev`, `/proc`, `/sys` with efivarfs, a `/run`
   tmpfs with `/run/udev` bound in, and a `/tmp` tmpfs holding `.X11-unix`.
   A fake `/proc/cmdline` carries the ISO's 6.18 install line.
4. `init_config` runs `deepin-installer-config init` and the hardware
   probes. The script checks that the merged sizes and cipher options match
   the ones above, then sets what the GUI's pages would set
   (`installer_settings`, on stdin), with `DI_INSTALL_MODE
   auto-no-first-boot`. It sets the user `bko` with a password kept in
   `KEYS_DIR/deepin-password`, and with `--luks` sets `DI_CRYPT_PASSWORD`
   (base64). Then it runs `init_workspace` and `init_hookslist`.
5. Patches the copied oem hook `in_chroot/04_set_kernel.job`, replacing
   `kernel=\`uname -r\`` with the 6.18 version. In a chroot, `uname -r` is
   the rescue's kernel, so unpatched the hook does nothing and both kernels
   stay.
6. Writes `partition_policy.json` (`partition_policy`) the way the GUI's
   `PartitionAutoManager` would: disk edit, then the new partitions, then
   the VG, then the LVs. The file holds no passphrase.
   `deepin-installer-parted` reads that from the config.
7. Gets openssh-server's debs. They come from `<iso>.debs/` if its
   SHA256SUMS checks. Otherwise the live root's apt downloads them once from
   the ISO's `DI_APT_SOURCE_DEB` (deepin's community repository) and keeps
   them there. The debs go into `oem/deb`, which the installer's own hook
   `in_chroot/08_setup_system_package` installs (`install_oem_deb_package`).
8. Runs every job in `DI_HOOKS_LIST` order (before_chroot; in_chroot;
   after_chroot; ostree; user_config; cleanup), each directory's entries
   sorted by name with case ignored, through `hook_manager.sh`, as
   `HooksManagerPrivate::install` does.
9. With the target still mounted as the installer leaves it, it:
   - checks the passphrase opens p3 and that crypttab is the one line above;
   - clears `DI_CRYPT_PASSWORD` in the installed
     `/etc/deepin-installer/deepin-installer.conf` (the installer's
     `clean_password` clears only the user and root passwords);
   - installs root's `authorized_keys` into the bind source from fstab
     (`/persistent/root`), and installs the fixed host key;
   - enables ssh, and avahi if it isn't enabled;
   - greps that the passphrase, and its base64, appear in no file of
     `/etc`, `/var/log`, `/boot`, root's home or the overlay uppers;
   - prints the facts and checks that the deepin NVRAM entry is first in
     BootOrder.
   It prints `BKO-DEEPIN-INSTALL-OK`.

Departures from the GUI, each made to protect the rescue machine. None of
them changes the installed result:

- `DI_USE_RTC_TIME_CONFIG=false`. If true, a hook runs
  `date -s "8 hours ago"` and later `+8 hours` on the running system, runs
  `hwclock --hctosys`, and keeps the RTC in local time.
- `DI_IS_SAVE_AUTHORIZED_DATA_CONFIG=false`. If true, UOS licence data is
  `dd`'d into sectors 64–2047.
- `DI_PASSWORD_ENCRYPTION_CONFIG=false`. The password is given in plain
  text, not encrypted by the GUI's command agent.

Side effects the installer has on the rescue, which the script cannot avoid:

- `swapoff -a`, which also stops the rescue's own swap.
- `rm -vfr /sys/firmware/efi/efivars/dump-*` before grub-install.
- The LUKS passphrase is on a `bash -c` command line while
  `deepin-installer-parted` formats and opens the volume. For the same
  reason a `'` in the passphrase breaks it, and `check_passphrase` refuses
  one.
- The installer's `installer_set` puts each value, including the
  passphrase's base64, on `deepin-installer-config`'s command line.

The rehearsal (`deepin-bootstrap-qemu.sh TEST_IMG ISO WORK_DIR [PORT]`,
default port 3013):

- Run it under `cmp-run.sh --reserve 10 16` with `WEAR_TAG=deepin:rehearse`,
  on a host from `pick-host --reserve 10 16`, with `DISK_DIR` on
  `/bkoscratch`.
- It uses an 80 GiB NVMe disk with serial `BKODEEPINTEST`, a fake mybig512
  on USB, 8 GiB of RAM, and OVMF's Secure Boot build with an empty store.
- The rescue boot runs `--luks` and checks that nothing is left mounted or
  open in any namespace.
- The deepin boot types the passphrase blind for usec-askpass's Plymouth
  prompt (`omarchy/type-luks-passphrase.py`), waits for root's SSH, and
  checks the layout and services above. It records what
  `bs1-verify --unlock` says without checking it.
- It does not run bs1-adopt, which refuses deepin today (below).

## Unknowns that need a run

- Whether the hooks finish in a chroot under `bash -e`. In particular:
  - `setup_grub_theme`'s `/usr/lib/deepin-daemon/grub2
    -prepare-gfxmode-detect`, which may want X or D-Bus;
  - `deepin-immutable-ctl admin deploy` and `undeploy 1` against the
    rescue's kernel;
  - the ostree job's remount of `/target`.
- Whether the GUI's unattended mode sets keys this script does not, such as
  `DI_COMPONENT_PACKAGES`, `DI_CM_*` or `DI_FULLDISK_MULTIDISK_DEVICE`.
- Whether the plan's sectors match the GUI's exactly. The rules are taken
  from source, not observed.
- Whether openssh-server from the community repository installs cleanly
  into the target (dependencies, its postinst under the overlay, ssh's unit
  name).
- What the installed system looks like booted:
  - the mountinfo layout and overlay options (`index=`, `redirect_dir=`,
    `metacopy=`);
  - the fstab text and the initrd path in grub.cfg;
  - whether deploy regenerates the initramfs;
  - whether `/usr/local` is writable;
  - churn per boot under `/persistent`;
  - where the dpkg database lives;
  - lastore's updater units;
  - what usec-full-crypt and usec-askpass do with no TPM, and whether a
    keyscript other than usec-askpass still boots.

## What bko-holt and BackShot1 are missing

Line numbers are at commit `9cb51392`. Sizes: S is under a day, M a few
days, L a week or more.

### bko-holt

1. **deepin's OS identity** (S). There is no `osrel` row for `ID=deepin`
   (`holt/src/osrel.rs` around line 284), and no load guard for it
   (`holt/src/load/layout.rs:284`).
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
4. **The LUKS2 token and PBKDF** (S). On the luksFormat path,
   `holt/src/load/commands.rs:9875` `luks_passphrase_keyslot` skips
   token-bound keyslots. Its note is at 2674 and in
   `holt/src/jsonout.rs:802`. deepin binds keyslot 0, the only one, to the
   non-systemd token `usec-full-crypt`. Either honour non-systemd tokens and
   recreate pbkdf2 with the source's parameters, or restore with
   `--keep-luks-header` (`holt/src/luksheader.rs:178ff`,
   `holt/src/load/commands.rs:2970-3070`), which keeps the token, label and
   keyslots byte for byte. BackShot1 would then add that flag in
   `bs1-backup:216` `dump_flags`.
5. **The mount tree** (M). The tree needs Roota at `/` (not a deployment),
   `_dde_data` at `/persistent`, the fstab bind lines skipped (`/home` and
   `/root` are inside `/persistent`), and no writes through the overlays:
   `holt/src/load/commands.rs:6019-6060`.
6. **A deepin boot stage** (M). It needs a new `load/deepin.rs` modelled on
   `holt/src/load/ostree.rs:219-250` `ostree_boot`:
   - put back `/boot` and the ESP verbatim (shim, grub, `grub.efi`,
     `usec-crypt`);
   - check that grub.cfg's `root=` and `persistent=` UUIDs and crypttab
     still match;
   - recreate the `deepin` NVRAM entry (`efi_entries`) and log to
     `/persistent/var/log`.

   It is dispatched in `boot_stage` at `holt/src/load/commands.rs:7109-7114`,
   with markers at `holt/src/other/mod.rs:333`,
   `holt/src/load/status.rs:530` and `holt/src/load/reformat.rs:558`.
   Today `holt/src/load/ostree.rs:143,152` refuses LUKS and LVM. The generic
   Linux path would be wrong here: it needs etc/fstab at 7139, runs
   update-initramfs at 8680, grub-install at 7515 and update-grub at 8302.
7. **Overlay origins** (M–L, maybe none). If deepin mounts its overlays with
   `index=on` or `redirect_dir`, the `trusted.overlay.origin` and redirect
   xattrs in the upper dirs name the lower layer's file handles, which a
   restore changes. The SteamOS rewrite (`holt/src/ovlorigin.rs`,
   `holt/src/load/steamos.rs:774-800`) would have to be generalized. Whether
   this is needed is an unknown above.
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
   - `:1474` gives every `/run/ostree-booted` system family A ("bko-holt
     load refuses LUKS there").
   - `lk_ks_ours` at `:391-399` rejects any keyscript other than none,
     BackShot1's or decrypt_keyctl, so usec-askpass is refused (`:1614`
     records it).
   - `UNLOCK_KEY` (`:104`) would sit on the read-only base `/usr`; it has to
     be in an upper layer, or `/etc`.
   - The initramfs hooks at `:1894-1906` and `lk_remake` at `:258` assume a
     writable root with `update-initramfs`.
   - A hands-free family needs the usec token and askpass understood first,
     so deepin stays attended (family A) until then.
10. **bs1-adopt** (S–M). `:216` refuses any ostree system with an
    `rpm-ostree install` hint. On deepin, apt does work through the overlay.
    Its sshd (`:828`), python3 (`:841`) and avahi (`:914`) steps need a
    deepin branch.
11. **bs1-common, bs1-backup, bs1-verify, backshot1** (M).
    - bs1-common: `is_ostree` (`:167`), `root_mount=/sysroot` (`:258`) and
      `UPDATERS` (`:270`).
    - bs1-backup: `:160-166`, `435`, `484-488`, `535`, `622-625` and
      `683-686`. Its `ostree_preflight` needs rpm-ostree
      (`bs1-ostree:112-118`), so phase 1 dies on deepin.
    - bs1-verify: `:378-383` and `493-523`.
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
    - `ostree_paths.py`: `:65-86`, `158-170` and `197` assume Fedora's
      `/sysroot/ostree/deploy/<stateroot>` paths.

Rough total: about 2–3 weeks of work. The bko-holt pieces (2, 3, 5, 6) and
BackShot1's (9–13) can go on in parallel once a rehearsed install shows the
booted layout, which answers most of the unknowns above.
