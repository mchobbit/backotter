# openmamba (rolling) support

2026-12-15. Status: the bootstrap and its QEMU rehearsal are written
(`testvm/realworld/openmamba-bootstrap.sh`, `-qemu.sh`, unit tests in
`testvm/test2/tests/test_openmamba_bootstrap.py`); rehearsals 1 and 2
stopped at the bootstrap's own checks, rehearsal 3 at one wrong expectation
of the installed system's (/ is 555 at boot); all fixed ("Rehearsal",
below). Rehearsal 4 (Chopin, 5d94bcb3) PASSed: 59 checks, 0 FAIL, all three
boots. Gate step 2 met. Gate step 3: bko-holt's support (46179224, "What
bko-holt has"); its HoltTest guest is approved (2026-12-15), written
(`GUEST_OUT`, "HoltTest guest"), not yet built.
Branch `os/openmamba`, worktree `~/git/backotter-os-openmamba`, cut from
origin/main 7e83c4a7.

openmamba is an independent rolling distribution (not a Fedora or Mandriva
derivative) packaged as RPM, installed and updated with dnf5, with systemd,
dracut and GRUB (shim for Secure Boot). It is maintained essentially by one
person, Silvan Calarco. Its installer is Calamares, with openmamba's own
config and a postinstall module. os-release has `ID=openmamba`,
`VERSION_ID="2026.11"` (the snapshot's month, so it changes with each
snapshot) and `OPENMAMBA_MILESTONE="rolling"`.

## Install target

| | |
|---|---|
| ISO | `openmamba-livecd-en-snapshot-20261210.x86_64.iso`, KDE Plasma, x86_64, 2,502,049,792 bytes |
| URL | `https://cdn.openmamba.org/pub/openmamba/media/rolling/livecd/en/` |
| md5 (the site's only checksum) | `aaafc72e30d32a1f9d9ec12a339d56c4`, checked OK 2026-12-15 |
| sha256 (recorded by us) | `55cc6dc84812819c03700fdd5baf7b6a2e76c210c38b947cbd652405511fe556` |
| Copy | Clementi `/bkoscratch/rebuild-inputs/openmamba/` (ISO, `.MD5.txt`, `.sha256`); the extracted config read below is in `inspect/` there |
| Newer snapshot? | None on 2026-12-15: 20261210 was the newest, and the undated `openmamba-livecd-en-snapshot.x86_64.iso` is the same file (size and date) |
| Signature | None published |
| Layout chosen | UEFI, Calamares "Erase disk", default btrfs + Snapper, with "Encrypt system" (LUKS1, see below), Secure Boot off. The prompt asked for LUKS2 if Calamares offers it; it offers only LUKS1 (`luksGeneration: luks1`), and the user chose LUKS1 over plain btrfs (2026-12-15) |

## Sources

- **The ISO itself** (read 2026-12-15, nothing run from it): `boot/grub/grub.cfg`,
  `LiveOS/squashfs.img` (the live root, which unpackfs copies whole):
  `/etc/calamares/settings.conf`, `/etc/calamares/modules/*.conf`,
  `/usr/lib64/calamares/modules/openmamba-postinstall/main.py`,
  `/usr/bin/sb-setup`, `/usr/bin/update-grub`, `/etc/default/grub`,
  `/etc/sysconfig/snapper`, `/etc/dnf/libdnf5-plugins/actions.d/snapper.actions`,
  os-release.
- **The image's Calamares:** `libcalamares.so.3.4.3` and
  `libkpmcore.so.26.08.3`; the Python modules' `main.py` compared with
  upstream Calamares 3.4.3 (Codeberg): identical but for displaymanager
  (one line: LXQt's session path), which this install doesn't reach. The
  C++ modules (partition, users, machineid, locale, keyboard,
  luksbootkeyfile, dracutlukscfg, luksopenswaphookcfg) and kpmcore's
  commands read from upstream 3.4.3's and 26.08.3's sources; openmamba's
  patches to those, if any, are not read (its package source wasn't), but
  the image's `libkpmcore.so.26.08.3` was disassembled (2026-12-15):
  `FS::luks::create` (LUKS1) passes `cryptsetup -s 512 --batch-mode
  --force-password --type luks1 luksFormat DEVICE`, then `cryptsetup open
  DEVICE luks-<UUID>`, the passphrase and a newline on stdin each time,
  as upstream's `luks.cpp`; `--use-random --sector-size 4096 --key-size
  512 --hash sha512` and `--pbkdf` are `FS::luks2::create`'s only. The
  script pins the library's sha256 and checks its LUKS strings; the
  rehearsal checks the result.
- **The image's rpmdb** (`/var/lib/rpm/rpmdb.sqlite`): the kernel package's
  scriptlets, live-user-environment's `%postun`, the installed packages.

## What the installer does (from the ISO's config)

**Live boot:** `root=live:LABEL=openmamba_livecd rd.overlay selinux=0`, a
dracut live initramfs (`boot/initrd.gz`). GRUB, shim (`EFI/BOOT/bootx64.efi`,
`grubx64.efi`, `mmx64.efi`) and `ENROLLME.cer` on the ISO.

**Exec sequence** (`settings.conf`): partition, mount, unpackfs, machineid,
fstab, locale, keyboard, localecfg, luksbootkeyfile, luksopenswaphookcfg,
dracutlukscfg, plymouthcfg, users, displaymanager, networkcfg, hwclock,
services-systemd (no units), dracut (`-f -H`), packages (dnf5: remove
livecd-tools, live-user-environment, calamares), grubcfg, bootloader,
openmamba-postinstall, umount.

**Partitioning** (`partition.conf`): ESP at `/boot/efi`, 300 MiB recommended,
label `EFI`, mounted `defaults,umask=0077`. Default file system btrfs;
offered btrfs, ext4, f2fs, nilfs2 (no XFS). Swap choice default `file`
(a swap file in `@swap`). `luksGeneration: luks1`: "Encrypt system" makes
**LUKS1**, not LUKS2. /boot is not a separate partition, so it is inside the
encrypted root: GRUB unlocks LUKS1 itself (cryptodisk). `luksbootkeyfile`
adds `/crypto_keyfile.bin` in a second key slot and dracutlukscfg puts it
in the initramfs, but it does **not** spare the second prompt: the fstab
module runs before luksbootkeyfile and writes crypttab's password field
only when `/crypto_keyfile.bin` already exists, so crypttab says `none`;
dracut -H's crypt module rewrites the initramfs's copy but keeps `none`
(below), grubcfg adds no `rd.luks.key` (only with a systemd mkinitcpio
hook; the image has no mkinitcpio.conf), and no
`/etc/cryptsetup-keys.d/luks-<U>.key` exists, so the initramfs's
systemd-cryptsetup asks again (Plymouth's prompt). A stock install asks
twice at every boot: GRUB, then the initramfs.

**Btrfs subvolumes** (`mount.conf`), all top-level, mounted
`defaults,compress=zstd:1`:

| subvolume | mount |
|---|---|
| `@` | `/` |
| `@home` | `/home` |
| `@cache` | `/var/cache` |
| `@log` | `/var/log` |
| `@snapshots` | `/.snapshots` |
| `@swap` | swap file (`btrfsSwapSubvol`, `defaults,noatime`) |

This is the Arch/CachyOS layout (snapshots in a sibling subvolume), not
openSUSE's (snapshots nested under `@`, the root a snapshot, the default
subvolume moved by rollback).

**Snapper** (openmamba-postinstall, root on btrfs only): writes
`/etc/snapper/configs/root` from the default template with
`TIMELINE_CREATE="no"`, `NUMBER_LIMIT="2-10"`, `NUMBER_LIMIT_IMPORTANT="4-10"`
(mode 640), sets `SNAPPER_CONFIGS="root"`, `chmod 0750 /.snapshots`, enables
`snapper-cleanup.timer`, takes snapshot 1 "after installation"
(`important=yes`) and runs `update-grub`. dnf5's snapper actions then make a
pre/post pair for every transaction. grub-btrfs is installed (a snapshot
submenu in GRUB). On a non-btrfs root the module removes snapper,
snapper-dnf5, grub-btrfs and btrfs-assistant instead. Timeshift is not in
the live image.

**Boot loader:** `bootloader.conf` GRUB (`grub-install`, `grub-mkconfig`,
`/boot/grub/grub.cfg`: no `grub2-` names), `installEFIFallback: true` (so
`EFI/BOOT/bootx64.efi` is written too). The live image's `/etc/default/grub`
(which unpackfs copies): `GRUB_DISTRIBUTOR="openmamba"`, `GRUB_DEFAULT=saved`,
`GRUB_SAVEDEFAULT=true`, `GRUB_DISABLE_OS_PROBER=false`, cmdline `quiet
splash`. The installed system's differs: Calamares's grubcfg edits it in
place and, the root being btrfs, writes `GRUB_SAVEDEFAULT=false` (with the
`rd.luks.uuid=` cmdline and `GRUB_ENABLE_CRYPTODISK=y`; "How the script
replays the installer", grubcfg, checked by rehearsal 4). The scenario's
fixture has `false`, as the installed system does. `sb-setup` (in
postinstall) does nothing when Secure Boot is off; with it on it makes a MOK,
re-runs `grub-install --bootloader-id=openmamba --no-nvram`, signs grubx64.efi
and every `/boot/vmlinuz-*`, and copies shim and MokManager into
`EFI/openmamba`.

**Kernel and initramfs:** `/boot/vmlinuz-6.18.67-1mamba-x86_64`,
`/boot/intel-ucode.img`, modules in `/usr/lib/modules/6.18.67-1mamba-x86_64`.
dracut (`70crypt`, `70btrfs`, systemd modules) with `-H`, host-only; the
image is dracut's default `/boot/initramfs-<kver>.img`. Kernel updates
rebuild it from the kernel package's `%posttrans` (`dracut -H -f -q
/boot/initramfs-K.img K`, then `update-grub` and `grub-set-default 0`), not
through kernel-install (whose `50-dracut.install` is installed, but nothing
calls it).

**Package store:** the RPM database is at `/var/lib/rpm` (not
`/usr/lib/sysimage/rpm`); dnf5.

**Users:** root password set (`setRootPassword: true`, reused from the
user's), autologin on, user groups `users` (primary per postinstall's chown),
lp, video, filesharing, sysadmin, lpadmin, audio, systemd-journal; home 0700
then chmod 0711 by postinstall; hostname `${first}-${product}`. Time zone
default Europe/London.

## What bko-holt has

Gate step 3 (46179224, 2026-12-15; review fixes below). One row with a
milestone check, one gated initramfs arm and the key file's keyslot
(os/mocaccino's, gated; it replaced a gated plan note); the rest
of openmamba's install goes through paths that exist. Holt's tests: 1863
passed, 0 failed (`testvm/holt-warm test linux-og-openmamba`, on cinqcent);
after the review fixes 1864 passed, 0 failed (the same, on cinqcent).

- **Done: the `SUPPORTED` row** (`holt/src/osrel.rs`):
  `("openmamba", "*", "openmamba")`, any VERSION_ID (each snapshot's
  month), and `osrel::tests::OPENMAMBA`, its os-release, with the test
  `openmamba` (no ID_LIKE; a look-alike ID refused).
- **Done: rolling only** (`check_supported`, as Qubes' and Slackware's
  per-ID checks): `OPENMAMBA_MILESTONE=rolling` is required. openmamba's
  older fixed releases (another milestone) were never tested, and an
  os-release without the field isn't the one read here; dump refuses both
  by name ("supports only openmamba's rolling distribution"). The test
  `openmamba` holds rolling accepted, a `2.5` milestone and a missing one
  refused.
- **Done: host-only dracut** (`holt/src/load/commands.rs`,
  `OPENMAMBA_DRACUT_EACH_KERNEL` and `_TAB`, the arm in
  `Builder::initramfs` after KaOS's). openmamba's dracut 113 has no
  host-only default: /etc/dracut.conf only comments, and the subdirectories
  of /usr/lib/dracut/dracut.conf.d it ships aren't read (the ISO's
  squashfs, read on Clementi). Its installer (`dracut -f -H`) and kernel
  %posttrans (`dracut -H -f -q`) pass `-H` themselves. Without the arm,
  load's generic `DRACUT_EACH_KERNEL_TAB` would make a generic image, every
  module and firmware in it, that GRUB reads through LUKS1 at each boot.
  The scripts are the generic ones with `--hostonly` and each kernel's
  image named on the command line, `/boot/initramfs-K.img`, as the kernel
  %posttrans names it (`dracut -H -f -q /boot/initramfs-K.img K`) and
  grub.cfg loads it; left to itself (`--kver K`), dracut could choose
  `/boot/efi/<machine-id>/K/initrd` or `/lib/modules/K/initrd` (as the
  Gentoo arm notes) and GRUB would keep loading the restored image. lsinitrd
  reads that same file (`lsinitrd /boot/initramfs-K.img`, never `-k K`'s
  guess), so the modules and resume kept are that image's. The test
  `openmamba_dracut_is_the_loop_host_only` holds the scripts to exactly
  that difference from `DRACUT_EACH_KERNEL(_TAB)`, and
  `openmamba_dracut_names_the_image_it_reads` runs both under sh with a
  fake lsinitrd and dracut. The arm is gated on `os.id == "openmamba"`, so no other system's
  plan changes (`openmamba_dracut_only_for_openmamba`: the same dump under
  another ID gets `DRACUT_EACH_KERNEL_TAB`, as before). This changes
  openmamba's restore output only; it needs the user's approval with the
  HoltTest's fsmeta/judge comparison (below).
- **Worked unchanged: LUKS1.** `Builder::luks` keeps version 1:
  `luksFormat --type=luks1` with the source's UUID, cipher, key size, hash,
  payload offset and slot 0's iterations, the volume key kept
  (`luks1-digest` with the source's MK iterations), so GRUB 2.16's
  cryptodisk opens it as before. crypttab's key `none` gives a passphrase
  key; luksFormat asks for the new one.
- **Done: the key file's keyslot** (user, 2026-12-15: "Re-add it now";
  replaces the plan note `Builder::openmamba_key_file_note`, removed with
  its tests). The source has /crypto_keyfile.bin (2048 bytes, 600) in slot
  1 of the root's LUKS1 container, carried into the initramfs by
  calamares-luks.conf's `install_items`; crypttab names no key. This is
  os/mocaccino's mechanism (e6e10581, 74b09983, user-approved 2026-12-12,
  not merged yet), brought here hunk for hunk:
  - Dump: `boot.initramfs.dracut_key` `{file, present, luks_uuid, opens}`
    (`holt/src/keyboard.rs` `dracut_key`, `dracut_install_items`,
    `dracut_conf`, `dracut_key_opens`, `luks_device_of` and their test:
    the file byte-identical to os/mocaccino's; `holt/src/boot.rs` its
    `dracut_key` lines): the key file dracut's configuration (read as
    dracut reads it) puts in `install_items`, the boot entries'
    `rd.luks.uuid=` containers, and, as root, whether the file opens each
    one (`cryptsetup open --test-passphrase --key-file FILE DEV`, nothing
    mapped). Recorded on every dracut system, as on os/mocaccino: a dump
    field isn't restore output.
  - Load: os/mocaccino's hunks of `Layout::encrypt_hook_key` (its dracut
    arm), `Layout::dracut_key_opens`, `Builder::encrypt_hook_key` (its
    dracut branch and notes), `hook_by_dracut` and the plan's words in
    `luks` and `restored_key_files`, verbatim. The keyslot comes back only
    for a container under / that an `rd.luks.uuid=` names and that the
    file opened when the dump tried it (`opens`), never from the keyslot
    count; otherwise a note (the file didn't open it, the dump didn't try,
    no file at the dump, a path the restore doesn't bring back) and the
    passphrase alone.
  - Gated here, unlike os/mocaccino: `Builder::dracut_key_restored`, the
    first test in `Builder::encrypt_hook_key`, lets dracut's key file
    through only for os id `openmamba` or `mocaccinoos`; any other dracut
    system gets no keyslot and no note, its plan as before. mkinitcpio's
    key file (pearOS) isn't affected.
  - How the slot is made (pearOS's FILES= path): without `--key-file`,
    luksFormat with a temporary key (`RUN_DIR/keys/luks-<U>`), then the
    new passphrase asked for into a keyslot of its own (`cryptsetup
    luksAddKey --key-file=TMP --pbkdf-force-iterations=<slot 0's> DEV`);
    in the boot stage, before dracut, `cryptsetup luksAddKey
    --key-file=TMP DEV /mnt/bko-target/crypto_keyfile.bin` (the restored
    file: the source's bytes) unless the file opens DEV already, then
    `luksRemoveKey DEV TMP` while it still opens. That leaves slots 1
    (passphrase) and 2 (key file): `keyslots_active` 2 as on the source,
    not slot for slot (docs/design/layload.md). With `--key-file`
    (HoltTest, BackShot1): luksFormat with the given passphrase (slot 0),
    and the boot stage's `cryptsetup luksAddKey --key-file=GIVEN DEV
    /mnt/bko-target/crypto_keyfile.bin` (slot 1): the source's order. The
    key file's slot takes cryptsetup's LUKS1 defaults (PBKDF2 with the
    header's hash, iterations for 2 s), as luksbootkeyfile's own
    `luksAddKey` made it.
  - A dump without the field (an older build's, or one whose dump found no
    key file in `install_items`): no keyslot, and on the gated systems a
    note when the root's container (`reaches`, crypttab naming no key file)
    had two keyslots or more (`source_open_keyslots`): the source had N,
    the dump recorded no key file, load makes the passphrase's alone, and
    /crypto_keyfile.bin opens nothing until `cryptsetup luksAddKey
    /dev/disk/by-uuid/U /crypto_keyfile.bin` (`Builder::dracut_key_unrecorded_note`,
    a function and call of this branch's own, so os/mocaccino's code stays
    as it is).
  - Boot is unchanged: two prompts, GRUB's and the initramfs's (crypttab
    names no key, so the initramfs's copy of the file opens nothing by
    itself, on the source too). The restored /crypto_keyfile.bin opens the
    container again.
  - Tests (`holt/src/scenarios/openmamba.rs`): `openmamba_dump` (the
    field, `opens` true), `openmamba_restore` (the temporary key, the
    asked passphrase's luksAddKey after luksFormat, the boot stage's
    key-file step before dracut, the temporary key removed, no note),
    `openmamba_key_file_slot_with_key_file`, `_only_on_evidence` (opens
    false, no `opens`, no file: a note each and no keyslot; mkinitcpio,
    initramfs-tools: nothing; a dump without the field: the note),
    `openmamba_key_file_unrecorded_note` (that note; none as Fedora, with one
    keyslot, with crypttab's key file, or for a second container),
    `_only_for_the_root` (a second LUKS1 container no `rd.luks.uuid=`
    names: none for it) and `_only_for_openmamba` (the same dump as
    Fedora: nothing, the whole plan the same as without the field). Holt's tests: 1869 passed, 0 failed
    (`testvm/holt-warm test linux-og-openmamba`, on cinqcent); Rust 1.85.1
    `--no-run --lib --bins` builds. This changes openmamba's restore
    output; it needs a HoltTest1 run and the user's approval of its judge
    comparison.
- **Worked unchanged: GRUB.** The `("grub", true)` arm of the boot stage:
  `grub-install --target=x86_64-efi --efi-directory=/boot/efi
  --bootloader-id=openmamba --no-nvram` under the plain names (`grub_tool`,
  `grub_dir` = /boot/grub from the dump), the id from the NVRAM entry's
  `\EFI\openmamba\grubx64.efi` (`bootloader_id`), EFI/BOOT/BOOTX64.EFI
  renewed as a copy since it was one on the source (`fallback_is_grub_copy`,
  the ESP inventory's `same_as`), os-prober bound to `true`
  (`qubes::os_prober_off`), `grub-mkconfig -o /boot/grub/grub.cfg` with the
  source's LANG, and the NVRAM entry made again (`efi_entries`).
  `GRUB_ENABLE_CRYPTODISK` and `rd.luks.uuid=` stay in the restored
  /etc/default/grub. SELinux is disabled, so no setfiles.
- **Worked unchanged: the subvolumes and snapper** (`load/shared.rs`, the
  "Arch's @snapshots" case, as for CachyOS). @, @home, @cache, @log,
  @snapshots and @swap are made in the top level and mounted with fstab's
  options; snapshot 1 (`@snapshots/1/snapshot`, parent @) is left out of
  the main restore, made a snapshot of @, restored `--exact --clone-from`
  from the backup's /.snapshots/1/snapshot, and set read-only again.
- **Not needed: remaking the swap file.** rustic-bko sets FS_NOCOW_FL on a
  fresh file before writing its data (rustic_core's
  `osattrs/linux.rs`, `FLAGS_BEFORE_DATA`) and writes a swap file whole,
  not sparse, so the restored /swap/swapfile is a valid swap file with
  `C` (and `m`) as on the source. Kubuntu 26.04's identical Calamares @swap
  swap file passed BackShot1 that way (docs/design/kubuntu.md).
- **Worked unchanged: `/` 555 and the /.snapshots ACL.** `/`'s mode,
  owner, xattrs and times come from the layout's `snapshot_root`
  (`load/rootmeta.rs`, `root-meta`). /.snapshots is @snapshots' root,
  backed up through its mount; its `system.posix_acl_access` is an xattr
  rustic-bko restores like any other (the mode after it), not left to
  snapper's re-sync. HoltTest's fsmeta comparison checks both (its `acl`
  kind, `testvm/compare/fsmeta.py`).
- **Worked unchanged: the rpmdb.** Dump reads packages with `rpm -qa` from
  /var/lib/rpm (`boot/packages.rs`); the generator is `dracut` by its
  package.
- **Scenario** (`holt/src/scenarios/openmamba.rs`): the "Encrypt system"
  install as the bootstrap replays it (GPT, ESP, LUKS1 with two slots, the
  six subvolumes and snapshot 1, the swap file, GRUB and its fallback copy,
  the NVRAM entry). `openmamba_dump` checks what dump reads (no warnings);
  `openmamba_restore` the plan: LUKS1's luksFormat line, the subvolumes and
  mounts, the shared snapshot, the host-only dracut before grub-install,
  the fallback copy, grub-mkconfig and efibootmgr, in that order, and no
  `grub2-*`.

### Review (2026-12-15)

An adversarial review of 46179224 found five things; all fixed in the
commit after 7e4d75c9:

1. (medium) The key file's keyslot was lost without a word: mkinitcpio's
   FILES= paths give a note, dracut's install_items didn't. Then a plan
   note, openmamba's only; the keyslot itself was left to os/mocaccino's
   `dracut_key`. Since superseded: the keyslot is re-added (above).
2. (low) The initramfs path was dracut's guess (`--kver K`). Now named,
   `/boot/initramfs-K.img`, and lsinitrd reads that file (above).
3. (nit) Any VERSION_ID and milestone were accepted. Now
   `OPENMAMBA_MILESTONE=rolling` only (above).
4. (nit) A 102-column line in the `initramfs` arm: formatted as rustfmt
   does.
5. (nit) The doc's `GRUB_SAVEDEFAULT=true` seemed to contradict the
   scenario's `false`: the fixture is right (the installed system's,
   written by grubcfg); the doc now says which file has which
   ("Boot loader" above).

A second review, of d6a5b9df, found three; all fixed in the commit after
it: (bug) `Builder::luks` called the note through a let chain, stable only
from Rust 1.88, while holt's rust-version is 1.85 (gate:holt's msrv step):
now a nested `if let`, and nothing else in this branch's holt/src diff is
newer than 1.85 (holt-warm on Rust 1.85.1, `--no-run --lib --bins`:
library and binaries build, their unit tests too); (nit) the note fired for any container with two keyslots,
now only for the one under / (`reaches`, as `encrypt_hook_key`), with
`openmamba_key_file_note_only_for_the_root` (a second LUKS1 container on
sda, ext4 at /data, two keyslots: no note for it); (test gap) the dracut
gate is held by `openmamba_key_file_note_only_with_dracut` (mkinitcpio,
initramfs-tools: no note). The note and both tests have since gone with
the keyslot's return (`_only_for_the_root` and the generator cases live
on in `openmamba_key_file_slot_only_for_the_root` and `_only_on_evidence`).

A third review, of 474121f6 (os/mocaccino's `dracut_key` brought over),
found three; fixed in the commit after e5d6dfc8: (low) a gated dump without
`dracut_key` restored to one keyslot with no note, which the removed
`openmamba_key_file_note` had covered: now `dracut_key_unrecorded_note`
(above), its own function and call, os/mocaccino's hunks untouched; (nit)
`_only_for_openmamba` now holds the whole plan as Fedora the same with and
without the field; (docs) os/mocaccino's text on `dracut_key` in
docs/design/holt-json.md and layload.md, byte for byte.

Known, inherited from os/mocaccino (left as they are here, to be fixed on
both branches together): a key file that is an absolute symlink is
followed on the host running the dump (the rescue system, for a mounted
source root), not inside the source's root (`holt/src/keyboard.rs`:
`present` by `sys.is_file`, `dracut_key_opens`' `cryptsetup --key-file`
on `sys.p(file)`); and the keyslot's only evidence is `opens` (the file
opened the container at dump time), with no check of the header's keyslot
count beside it.

## HoltTest guest (approved 2026-12-15; built on Cinqcent)

**The exception (user, 2026-12-15).** An OS branch adds no farm guests
(docs/os-branches.md). For openmamba the user allowed one, as for KaOS
("HoltTest guest" in docs/design/kaos.md): an `openmamba` guest for
HoltTest1, built on ONE big farm host and kept there, never put in the
vm-store (no `vm-store publish`, no other host's copy). It is the
installer's system as `openmamba-bootstrap.sh` leaves it, booted once.

**How it is built.** `GUEST_OUT=DIR openmamba-bootstrap-qemu.sh TEST_IMG
ISO WORK_DIR [PORT]`, DIR `~/backotter-work/vms/openmamba` on that host.
It is the rehearsal's install (the same `openmamba-bootstrap.sh`, the same
serial `BKOMAMBATEST`), with these differences:

- **The disk is virtio-blk** (`TARGET_BUS=virtio`, its default with
  GUEST_OUT; `/dev/vda`, the serial on the device). dracut is host-only, so
  an NVMe install's initramfs has no `virtio_blk`, and ht1.sh boots every
  guest on virtio. `openmamba-bootstrap.sh` takes any bus, and now checks
  the drivers on every install: before the erase, that the image's kernel
  has those the stick's sysfs names for the disk (its own driver and its
  controller's must be there; a name the kernel doesn't know, as a PCIe
  root port's `pcieportdrv`, is dropped and said), with `dm_crypt` and
  `btrfs`; after `dracut -H`, that the initramfs holds each of them that
  isn't built in (kaos-bootstrap.sh's functions; a driver the stick has
  built in with no module link is named by the device's modalias in the
  image's kernel's aliases: guest build 1, below). The rehearsal checks the
  log's line names `virtio_blk` (`nvme` on NVMe).
- **The firmware is vm-run's `--uefi --no-secure-boot`:** `OVMF_CODE_4M.fd`
  on a plain q35 (no SMM), with `OVMF_VARS_4M.fd`'s store, so
  grub-install's `openmamba` NVRAM entry is made in the store HoltTest
  boots from. QEMU's HPET stays, as vm-run has it (KaOS's `hpet=off` was
  for dinit's hwclock service; systemd has none, and the rehearsals' boots
  had the HPET with no unit failed).
- **The boots:** rescue, as in the rehearsal; then `mamba` without the
  drive, the passphrase typed at both prompts as in the rehearsal (GRUB's
  on the serial console by console-boot.py, the initramfs's Plymouth
  prompt on the keyboard through QEMU's monitor once GRUB has printed
  "Slot 0 opened"), with the rehearsal's checks. `/tmp` is checked as the
  installer decides it: a tmpfs (fstab's ninth line) only when the stick
  saw the disk as an SSD (the bootstrap log's `fstab module: vda ssd=...`;
  a virtio disk may be rotational, and then fstab has no `/tmp` line). No
  bs1-adopt and no `mamba-nodrive`: BackShot1 changes the system, and
  HoltTest restores the installer's. Then the installed system powers
  itself off (systemd's poweroff, checked: a clean disk to copy).

When every check passes, it reads the store back (virt-fw-vars, where the
host has it: an entry titled `openmamba` for `\EFI\openmamba\grubx64.efi`
whose device path starts with `Partition(`, which is what ht1.sh counts as
`GV_ENTRY`). It then makes DIR as `DIR.part` and renames it. It refuses a
DIR or `DIR.part` that exists, before it makes anything. DIR holds what
ht1.sh reads of a guest's folder:

| file | what |
|---|---|
| `openmamba.qcow2` | the installed disk after the clean power-off (`qemu-img convert`) |
| `uefi-vars.fd` | the store, with grub-install's `openmamba` entry (`EFI/boot/bootx64.efi`, installEFIFallback's copy, is on the ESP too) |
| `vm-run-options` | `--uefi --no-secure-boot` |
| `id_ed25519`, `.pub` | root's login key (the rehearsal's `authorized_keys`; `PermitRootLogin prohibit-password`) |
| `luks-passphrase` | the volume's passphrase, as typed (24 lower-case letters and digits, no final newline) |

The guest keeps the host name `mambatest` and the rehearsal's fixed host
key. vm-run gives it 2 CPUs and 2 GiB, as KaOS's (its build boots with 8).

**Two prompts under ht1.sh.** ht1.sh boots the source and the restored
disk each on a copy of `uefi-vars.fd`. With a `luks-passphrase` it types it
and Enter on the keyboard through QEMU's monitor (type-luks-passphrase.py)
at 25 s after power-on and every 30 s after, to 295 s, blind; it gives it to
`vm-mount --key` and load's `--key-file`. openmamba asks twice: GRUB's
cryptodisk prompt (on OVMF's console; OVMF's ConIn includes the PS/2
keyboard, so a typed key reaches it, though the rehearsals typed it on the
serial), then the initramfs's (Plymouth, on the screen). In the rehearsals
GRUB asked 4-5 s after power-on and took about 10 s to open the volume
(LUKS1's PBKDF2 in GRUB); its menu then counts down 5 s (the image's
`GRUB_TIMEOUT` is commented out: grub-mkconfig's 5). Under ht1.sh, then:
the 25 s round answers GRUB, which opens the volume by about 37 s and
leaves its menu by about 43 s; the 55 s round (or the 85 s one, if Plymouth
isn't asking yet; keys typed while GRUB loads the kernel are lost when
Linux starts) answers the initramfs. That holds with about 12 s to spare,
and nothing in ht1.sh makes sure of it: a round that lands while GRUB
works out the key or shows its menu is read by the menu (the firmware
keeps the keys), stops its countdown, and an `e` or `c` in the passphrase
(three boots in four, for 24 random letters and digits) opens GRUB's editor
or command line, where the boot stays until the run's SSH wait gives up (a
FAIL with the screen at GRUB). A round that comes early to GRUB's prompt,
in part, makes GRUB fail to open the volume. The two prompts would be
safe with ht1.sh typing GRUB's on the serial console (console-boot.py, as
a `console-passphrase` guest has it) and the keyboard rounds only from
GRUB's "Slot N opened" on, as the rehearsal does: a mode for a guest
folder with both kinds of prompt. That is a change to the shared ht1.sh,
not made; the first runs show whether the timing holds.

**Where.** ram-sizes.tsv's `openmamba` row is an estimate, D 16 M 4: as
kaos's measured peak (14.0 GiB, KDE Plasma, LUKS1); openmamba's install is
6.5 GiB in / (du, rehearsal 4), btrfs zstd:1 inside LUKS1. D 16 is over the
small hosts' 10 GiB RAM disks, so the guest belongs on a big host: Chopin,
which ran the rehearsals and has the ISO
(`/bkoscratch/rebuild-inputs/openmamba/`, its sha256 checked by the
bootstrap) and the rehearsals' rescue test image
(`backotter-live-linux-dev.20261214.846a1f2-amd64.img`, now in
`~/backotter-work/images/linux/prev-x20261215-161542/`: copied to
`/bkoscratch/openmamba-wt/inputs/` first, as that folder is a rotated
one). From Bigfoot, in this worktree:

```
testvm/pick-host --reserve 16 4 --needs rescuer-uefi --needs debs --hosts chopin
H=m@chopin.local
rsync -a --delete --exclude .git --exclude target ./ "$H":backotter-work/openmamba-wt/
ssh "$H" 'test ! -e ~/backotter-work/vms/openmamba && mkdir -p /mnt/bko-ram/openmamba-wt/guest /bkoscratch/openmamba-wt/guest /bkoscratch/openmamba-wt/inputs &&
  cp -n ~/backotter-work/images/linux/prev-x20261215-161542/backotter-live-linux-dev.20261214.846a1f2-amd64.img /bkoscratch/openmamba-wt/inputs/rescue-test.img &&
  cd ~/backotter-work && WEAR_TAG=openmamba:guest setsid -f ./cmp-run.sh --reserve 8 12 \
    env GUEST_OUT=/home/m/backotter-work/vms/openmamba DISK_DIR=/bkoscratch/openmamba-wt/guest \
    /home/m/backotter-work/openmamba-wt/testvm/realworld/openmamba-bootstrap-qemu.sh \
    /bkoscratch/openmamba-wt/inputs/rescue-test.img \
    /bkoscratch/rebuild-inputs/openmamba/openmamba-livecd-en-snapshot-20261210.x86_64.iso \
    /mnt/bko-ram/openmamba-wt/guest >/bkoscratch/openmamba-wt/guest-build.log 2>&1 </dev/null'
```

- `--reserve 8 12` is the rehearsal's: QEMU's 8 GiB in memory; the stick's
  copy and the fake mybig512 (the ISO, 2.5 GB) in WORK_DIR; the 40 GiB
  disk on `/bkoscratch` (DISK_DIR, the guest's own folder there: never
  `/bkoscratch/openmamba-wt` itself, where the rehearsals' logs are). The
  guest folder's qcow2 (the installed disk, about as big as what LUKS
  holds) goes to Chopin's `~/backotter-work/vms`.
- cmp-run.sh runs from `~/backotter-work`, so every path is absolute, and
  the script's variables go through `env`, inside the reservation.
- It ends with `PASS` (the folder made), or `FAILED:` and the checks. On a
  PASS remove `/mnt/bko-ram/openmamba-wt/guest` and
  `/bkoscratch/openmamba-wt/guest` (the pass deletes the bulk; logs,
  screens and keys stay); on a failure move them to
  `/bkoscratch/openmamba-wt/fail-guest-N`.
- PORT is the rehearsal's 3027 unless given, so one build or rehearsal per
  host at a time.

**bko-holt.** holt-bin's promoted build (`COMMIT` 7e83c4a7, the branch's
base) has no openmamba (46179224 is on this branch only), so until this
branch is in main and promoted ht1.sh needs `HT_HOLT`, a Linux build of
this branch (static, `build-holt.sh linux`), as Alma's and CentOS's runs
had:

```
ssh "$H" 'mkdir -p /mnt/bko-ram/openmamba-holt && cd ~/backotter-work &&
  WEAR_TAG=ht1:openmamba1:build-linux ./cmp-run.sh --reserve 3 4 env TMPDIR=/mnt/bko-ram/openmamba-holt \
    HOLT_SRC=/home/m/backotter-work/openmamba-wt/holt HOLT_OUT=/bkoscratch/openmamba-wt/holt-bin \
    HOLT_LOGS=/bkoscratch/openmamba-wt/holt-logs /home/m/backotter-work/openmamba-wt/testvm/holttest1d/build-holt.sh linux;
  rm -rf /mnt/bko-ram/openmamba-holt; ls -l /bkoscratch/openmamba-wt/holt-bin/bko-holt'
```

**The run**, all four phases (`HT_PORT` a free by-hand port from 2690 to
2699; `openmamba1` the run's name):

```
ssh "$H" 'cd ~/backotter-work && WEAR_TAG=ht1:openmamba1:openmamba HT_PORT=2697 HT_HOLT=/bkoscratch/openmamba-wt/holt-bin/bko-holt \
    setsid -f ./cmp-run.sh --reserve 16 4 sudo -E /home/m/backotter-work/openmamba-wt/testvm/holttest1d/ht1.sh openmamba openmamba1 \
    >/bkoscratch/openmamba-wt/ht1-openmamba1.log 2>&1 </dev/null'
```

The records end up in `/bkoscratch/holttest1d/openmamba1/openmamba/`
(`report.txt`, whose last line is `RESULT:`; `logs/fsjudge.txt`;
`logs/judge.txt`). Like any by-hand ht1.sh run it writes a HoltTest1 row to
Chopin's Test2 ledger; no Test2 cell plans it, since the guest isn't in
classes.json. Its first passes' peaks replace the ram-sizes.tsv estimate.
Its fsmeta/judge comparison is what the user approves the restore's
host-only dracut change on.

**Guest build 1 (2026-12-15, Cinqcent, from 1c5356bd): FAIL, the driver
discovery.** The install finished (`BKO-OPENMAMBA-INSTALL-OK`), but the
bootstrap named the disk's drivers `virtio_pci` only (`disk drivers, all in
kernel 6.18.67-1mamba-x86_64: btrfs dm_crypt virtio_pci`), so the qemu
script's check for `virtio_blk` on that log line failed; every other check
passed. The cause: the stick's Ubuntu kernel (7.3.0-11-generic) has
`virtio_blk` built in (its dmesg binds vda at 1.07 s, before `Run /init`
at 1.27 s), and a built-in driver of the virtio bus (as SCSI's `sd`) registers
no module name, so `virtio1/driver` has no `module` link, and
kaos-bootstrap.sh's walk read only those links. `virtio_pci`, a PCI
driver, has the link built in or not. The initramfs itself was right:
read-only through vm-mount, `/boot/initramfs-6.18.67-1mamba-x86_64.img`
holds `kernel/drivers/block/virtio_blk.ko` (a module in openmamba's kernel,
as `virtio_pci.ko`); the image has the other virtio drivers too
(`virtio_scsi`, `virtio_console`, ...), which dracut's qemu module adds in
a VM. The fix: `device_modules` names a bound driver with no module link by
the device's modalias, looked up in the image's kernel's `modules.alias`
and `modules.builtin.alias` (`alias_modules`), as modprobe and dracut -H
resolve it; failing that, by the driver's name. So vda's own drivers are
`virtio_blk virtio_pci`, and the initramfs check asks for `virtio_blk`.
KaOS's functions have the same gap (its guest build never checked for
`virtio_blk`); they are left as they are on this branch.

### Guest build 2 and HoltTest1 openmamba1 (2026-12-15, Cinqcent)

Guest build 2 (from ed72f56b, rescue test image 20261215.7e83c4a) PASSed,
46 checks; the guest is Cinqcent `~/backotter-work/vms/openmamba`
(`openmamba.qcow2` 4.7 GB, `uefi-vars.fd`, `vm-run-options`, key,
`luks-passphrase`), not in the vm-store. Logs: Cinqcent
`/bkoscratch/openmamba-wt/guest-build2-logs/`.

HoltTest1 run `openmamba1` (`HT_HOLT` = this branch's static bko-holt
b702fa5777e4, built from ed72f56b by `build-holt.sh linux`; HT_PORT 2697;
`cmp-run.sh --reserve 16 4`): `RESULT: FAIL (1)`. Every load step passed
(the refusals and the dry run wrote nothing; partition, assemble, format,
mount, restore, boot, close). ht1.sh's blind typing every 30 s got through
both prompts (GRUB's, then the initramfs's) on the source's and the
restored boots. The restored disk booted alone through the source's NVRAM
entry `openmamba`; boot state running; @snapshots/1/snapshot kept
read-only with shared extents; health (fstab, 7 mounts, swap on, LUKS
open). fsmeta: 0 differences, 374 from the boot stage. judge: 1 difference
of 982 fields, 34 ignored:
`storage.disks.16.partitions.1.content.keyslots_active: 2 -> 1`, the
key file's slot (`/crypto_keyfile.bin`) that load doesn't make again
(the plan's `openmamba_key_file_note`; os/mocaccino's `dracut_key`, not in
origin/main 69fd1b31, would). Measured RAM disk peak 8.0 GiB (the
provisional ram-sizes row says 16), memory peak 2.5 GiB. Records: Cinqcent
`/bkoscratch/holttest1d/openmamba1/openmamba/` (report.txt,
logs/judge.txt, logs/fsjudge.txt). Waits on the user's decision on the
keyslot difference and approval of the restore output. The user chose
(2026-12-15) to re-add the keyslot now: that one difference is what
"Done: the key file's keyslot" (above) fixes; a new HoltTest1 run checks
it.

### HoltTest1 openmamba2 (2026-12-15, Cinqcent): PASS

The same guest, `HT_HOLT` = this branch's static bko-holt from e5d6dfc8
(474121f6's key-file slot; `build-holt.sh linux`), HT_PORT 2697,
`cmp-run.sh --reserve 10 4`: `RESULT: PASS`. Every load step passed; the
restored disk booted alone through the source's NVRAM entry `openmamba`,
both prompts typed; @snapshots/1/snapshot read-only with shared extents;
health ok. judge: 0 differences of 986 fields, 33 ignored (dump times,
btrfs generations and UUIDs, usage, a creation time, the rebuilt
initramfs's size); `keyslots_active` 2 as on the source. fsmeta: 0
differences, 374 from the boot stage (333 under /boot/grub, the ESP's two
loaders, the host-only initramfs, 30 Samba sockets, bko-holt's load log,
/tmp and /var/tmp, the swap file's btrfs no-compress flag). Records:
Cinqcent `/bkoscratch/holttest1d/openmamba2/openmamba/`. cd130531 (a plan
note for dumps without `dracut_key`) changes no command for this dump.
**The user approved this restore output on 2026-12-15** (host-only
dracut to `/boot/initramfs-K.img`, the key file's slot re-added).

## How the script replays the installer

`testvm/realworld/openmamba-bootstrap.sh SERIAL ISO KEYS_DIR HOSTNAME`, as
root on the rescue stick, replays the exec sequence with every choice at
its default: "Erase disk", "Encrypt system" (the passphrase from
`KEYS_DIR/disk-passphrase`), btrfs, the swap file, en_US.UTF-8, the US
keyboard, Europe/London, user `tester` (a random password in
`/root/tester-password`, root's the same), Secure Boot off. The live
system is the ISO's `LiveOS/squashfs.img` under a tmpfs overlay, chrooted
into, with the ISO at its `/run/initramfs/live` (unpackfs.conf's source);
the commands the installer runs on the live system are the live system's
own, those it runs in the target are run there (`chroot`, with
`LANG=en_US.UTF-8 LC_ALL=C`: the live session's LANG and Calamares's
runner's LC_ALL). It needs no network. Before writing to the disk it
checks the ISO's sha256, the exec sequence, the branding, the 14 replayed
Python modules' `main.py` and 9 of the image's files by sha256,
libcalamares 3.4.3, libkpmcore 26.08.3 (pinned by sha256) and its LUKS
strings (`--batch-mode` to `--pbkdf`, exactly as read), and every
setting below in the confs (each mismatch stops the run with the reason).

**Disk** (doAutopartition, kpmcore's sfdisk backend; GPT):

| | start | size | GPT name | type | content |
|---|---|---|---|---|---|
| p1 | 2 MiB | 300 MiB | `EFI` | EFI System | FAT32 (`mkfs.fat -F32 -I -v`), no label, `/boot/efi` |
| p2 | after p1 | to the disk's last sector less 67, its end on a 4 KiB boundary | `root` | Linux filesystem | LUKS1 (`cryptsetup -s 512 --batch-mode --force-password --type luks1 luksFormat DEVICE`, kpmcore's `FS::luks::create` as disassembled: no `--use-random`, cipher, hash or pbkdf flag, so cryptsetup 2.8.6's defaults, aes-xts-plain64, sha256, pbkdf2), opened as `luks-<LUKS UUID>`, btrfs (`mkfs.btrfs --force`), no label |

The script refuses a disk under partition.conf's `requiredStorage` (10 GiB).
Key slot 0 is the passphrase; slot 1 `/crypto_keyfile.bin` (2048 random
bytes, mode 600, luksbootkeyfile).

**Mounts** (mount module): the whole btrfs mounted
`defaults,compress=zstd:1`; subvolumes `@`, `@home`, `@cache`, `@log`,
`@snapshots`, then `@swap` (the swap choice is a file) made; unmounted;
each mounted at its place (`subvol=/@X,defaults,compress=zstd:1`, `@swap`
at `/swap` with `defaults,noatime`); the ESP `defaults,umask=0077`; then
mount.conf's extraMounts (`/dev`, `/proc`, `/run`, `/run/udev`, `/sys`,
efivarfs).

**fstab** (the fstab module, its own column format):

```
UUID=<ESP>                                /boot/efi      vfat    defaults,umask=0077 0 2
/dev/mapper/luks-<U>                      /              btrfs   subvol=/@,defaults,compress=zstd:1 0 0
/dev/mapper/luks-<U>                      /home          btrfs   subvol=/@home,defaults,compress=zstd:1 0 0
/dev/mapper/luks-<U>                      /var/cache     btrfs   subvol=/@cache,defaults,compress=zstd:1 0 0
/dev/mapper/luks-<U>                      /var/log       btrfs   subvol=/@log,defaults,compress=zstd:1 0 0
/dev/mapper/luks-<U>                      /.snapshots    btrfs   subvol=/@snapshots,defaults,compress=zstd:1 0 0
/dev/mapper/luks-<U>                      /swap          btrfs   subvol=/@swap,defaults,noatime 0 0
/swap/swapfile                            swap           swap    defaults   0 0
tmpfs                                     /tmp           tmpfs   defaults,noatime,mode=1777 0 0
```

The `/tmp` line only when the root's disk is an SSD (fstab.conf's
tmpOptions). Before fstab, the swap file: `/swap/swapfile`, `chattr +C +m`,
512 MiB of zeros, mode 600, `mkswap`. No zram-generator in the image, so
the swap file is the only swap.

**crypttab:** `luks-<U> UUID=<U> none luks` (the header as Calamares writes
it). `none`, because `/crypto_keyfile.bin` doesn't exist yet when the fstab
module runs.

**The initramfs's crypttab** is not that file. dracut 113 (the image's,
`dracut -f -H`) installs `install_items` (calamares-luks.conf's
`/etc/crypttab /crypto_keyfile.bin`, verbatim) before its modules; then
`70crypt/module-setup.sh`, host-only, overwrites `etc/crypttab` with each
`/etc/crypttab` line whose device is one of the host's `crypto_LUKS`
devices (`-ef`; or an option `force` / `x-initrd.attach`), comments
dropped, `UUID=` turned into `/dev/disk/by-uuid/`, written as `"$_mapper
$_dev $_luksfile $_luksoptions"`; with no line left it removes the file.
So the initramfs has exactly `luks-<U> /dev/disk/by-uuid/<U> none luks`
(systemd's cryptsetup-generator matches it to `rd.luks.uuid=<U>` by the
by-uuid path) and `/crypto_keyfile.bin`, which nothing uses.

**The other modules**, in order:

- machineid: the random-seed files anew (`/var/lib/urandom/random-seed`,
  `/var/lib/systemd/random-seed`, 512 bytes, mode 644),
  `systemd-machine-id-setup --root`, `/var/lib/dbus/machine-id` a link.
- locale: `/etc/localtime` to `Europe/London`, `/etc/timezone`.
- keyboard: `/etc/vconsole.conf` (its KEYMAP=us line, so unchanged),
  `/etc/X11/xorg.conf.d/00-keyboard.conf`, `/etc/default/keyboard` (pc105,
  us).
- localecfg: `/etc/locale.gen` with Calamares's block appended (nothing
  uncommented: en_US.UTF-8 is on already), `locale-gen`; `/etc/locale.conf`
  and `/etc/default/locale` (every key en_US.UTF-8; the image's
  `LC_COLLATE=C` goes).
- luksbootkeyfile: the key file and its slot. luksopenswaphookcfg: nothing
  (no swap partition). dracutlukscfg:
  `/etc/dracut.conf.d/calamares-luks.conf`
  (`install_items+=" /etc/crypttab /crypto_keyfile.bin "`). plymouthcfg:
  nothing (no theme set).
- users: every group exists in the image; `useradd -m -U -s /bin/bash -c
  tester -K UMASK=077 tester`, `usermod -aG users,lp,video,filesharing,
  sysadmin,lpadmin,audio,systemd-journal`; the password hashed by the live
  system's libxcrypt (`crypt_gensalt`'s default method) for tester and,
  salted apart, root; `/etc/hostname`, `/etc/hosts`. No sudoers file.
- displaymanager: sddm only; `/etc/sddm.conf` becomes `[Autologin]
  User=tester Session=plasma` (configparser, as the module writes it).
- networkcfg: no live connections to copy; `/etc/resolv.conf` the link to
  systemd-resolved's stub. hwclock: `hwclock --systohc --utc`.
- services-systemd: no units. dracut: `dracut -f -H --kver K` makes
  `/boot/initramfs-K.img`, checked with the target's `lsinitrd` for the key
  file, crypttab (exactly `luks-<U> /dev/disk/by-uuid/<U> none luks`,
  dracut -H's rewrite, above), and the systemd and cryptsetup modules.
- packages: `dnf5 --disablerepo=* -C -y remove livecd-tools
  live-user-environment calamares` (offline, exit ignored).
  live-user-environment's `%postun` removes the live user `liveuser` and
  its home, resets sddm.conf's `User=liveuser` (already tester) and
  removes `/etc/ssh/ssh_host_*`. The script then stops if any of the three
  packages or the live user is left.
- grubcfg (overwrite false: the image's file edited in place):
  `GRUB_SAVEDEFAULT=false` (btrfs root), `GRUB_CMDLINE_LINUX_DEFAULT='quiet
  rd.luks.uuid=<U> splash'`, `GRUB_DISTRIBUTOR='openmamba'`,
  `GRUB_ENABLE_CRYPTODISK=y` appended; `GRUB_DEFAULT=saved` stays.
- bootloader: `grub-install --target=x86_64-efi --efi-directory=/boot/efi
  --bootloader-id=openmamba --force` (NVRAM entry `openmamba`,
  `\EFI\openmamba\grubx64.efi`, no shim), its copy as
  `EFI/boot/bootx64.efi` (installEFIFallback), `grub-mkconfig -o
  /boot/grub/grub.cfg`.
- openmamba-postinstall: `chmod 0755 /`; two `rm -f` whose globs are
  passed literally (no shell), so they remove nothing; `sb-setup` (Secure
  Boot off: it does nothing); tester's home again (`cp -r /etc/skel/.`,
  mode 711, `.config/autostart/mambabase.desktop` a link to
  `/usr/share/mambabase/mambabase-autostart.desktop`, which the image
  doesn't have, so it dangles; owner `tester:users`); snapper:
  `/etc/snapper/configs/root` from the template (the three keys it sets
  already have those values there), mode 640, `SNAPPER_CONFIGS="root"`,
  `/.snapshots` 750, `snapper-cleanup.timer` enabled, snapshot 1 "after
  installation" (`important=yes`; this snapper run also gives `/.snapshots`
  its ACL, "What bko-holt needs"), `update-grub`. The 755 of `/` lasts
  until the first boot: systemd-tmpfiles' `root.conf` (`z / 555`, owned by
  the systemd package) sets it back to 555 at every boot.
- umount: the script unmounts, checks nothing of the target is mounted in
  any mount namespace, closes the volume and prints
  `BKO-OPENMAMBA-INSTALL-OK`.

**BackShot1's additions** (after snapshot 1, so the snapshot is the
installer's system):

- `/root/.ssh/authorized_keys` from `KEYS_DIR`.
- `# BackShot1` and `PermitRootLogin prohibit-password` at the top of
  `/etc/ssh/sshd_config` (no `Include` there: the script checks; bs1-adopt
  then sees its mark and leaves it).
- The fixed host key `ssh_host_ed25519_key{,.pub}`; the other host keys are
  made by `sshdgenkeys.service` at the first boot.
- ufw is on in the image (input policy DROP; mDNS allowed by
  `before.rules`): the rule `ufw allow 22/tcp` writes is put in
  `/etc/ufw/user.rules` and `user6.rules` (its `### tuple ###` line and
  its `-A ufw-user-input` line), without running ufw.
- `sshd.socket`, `avahi-daemon` and `NetworkManager` stay enabled, as the
  image has them (the script checks).

The stock install, so: two prompts at every boot (GRUB's on the serial or
EFI console, then Plymouth's on the screen), no BackShot1 hook. bs1-adopt
records family A (`generator=dracut`, no volume, no `own`, GRUB's reason:
"/boot is inside LUKS (GRUB_ENABLE_CRYPTODISK=y in /etc/default/grub)"),
and `bs1-verify --unlock` says `UNLOCK=attended`.

**Where the script differs from the installer:**

- dracut runs with `--kver`, because the running kernel is the stick's.
- os-prober is a no-op from `grub-mkconfig` through
  openmamba-postinstall's `update-grub` (a script bind-mounted over the
  target's `/usr/bin/os-prober`, unmounted after): the image's
  `GRUB_DISABLE_OS_PROBER=false` would list the rescue stick's and the
  backup drive's systems. The installed system's own later `update-grub`
  runs os-prober as stock.
- Before `grub-install`, NVRAM entries labelled exactly `openmamba` or
  naming one of the erased disk's old partitions are deleted.
- The mount module's `chcon --reference` on each mount point is skipped
  (no SELinux: the image's config says disabled; the module ignores its
  failure anyway).
- Parts of the live session are stood in for: no GeoIP (the time zone is
  locale.conf's default, Europe/London), the live session's LANG
  (en_US.UTF-8; see Unverified), the keyboard model pc105 (the keyboard
  page's default).
- The sfdisk commands are one script (kpmcore runs one per partition).
- The passphrase goes to cryptsetup as `--key-file=-` (kpmcore writes it
  with a newline to an interactive prompt: the same key).

## Rehearsal (QEMU, on a KVM host)

`testvm/realworld/openmamba-bootstrap-qemu.sh TEST_IMG ISO WORK_DIR
[PORT]` (PORT 3027; disk serial `BKOMAMBATEST`, 40 GiB NVMe; host name
`mambatest`; a fake `mybig512`, USB, 12 GiB XFS; OVMF's Secure Boot build
with an empty store; 8 GiB of RAM), under `cmp-run.sh --reserve 8 12`
with `WEAR_TAG=openmamba:rehearse`, WORK_DIR in `/mnt/bko-ram/openmamba-wt`
and `DISK_DIR=/bkoscratch/openmamba-wt`. Three boots: the rescue (the
install and its teardown), `mamba` (the disk and the drive, the passphrase
typed at GRUB by console-boot.py on the serial console and at the
initramfs by `type-luks-passphrase.py` through QEMU's monitor once GRUB has
printed "Slot 0 opened"; the layout and every file above checked;
bs1-adopt twice), `mamba-nodrive` (the disk alone; `UNLOCK=attended`).

**Rehearsal 1 (2026-12-15, Chopin, from d2d5f675)** stopped 4 s into
`openmamba-bootstrap.sh`, before touching the disk, at its check of
kpmcore's strings: it took the 10 strings before `luks1` and the 2 after
and refused any of `--use-random --key-size --hash --pbkdf`, but kpmcore's
UTF-16 strings are pooled (each once, whichever functions use it), and
the 2 after `luks1` were `luksFormat` and `FS::luks2::create`'s
`--use-random`. The replayed luksFormat was already kpmcore's: a
disassembly of the image's `FS::luks::create` shows `-s 512 --batch-mode
--force-password --type luks1 luksFormat` and nothing of luks2's. The
check now pins the library's sha256 (`IMAGE_SUMS`) and compares its
strings from `--batch-mode` to `--pbkdf` with the sequence read from it
(`KPM_LUKS_STRINGS`); every other check before the erase was then run on
the image's own files (extracted from the ISO's squashfs on Clementi) and
passed. Its other FAILs (the initramfs's crypttab, the `/tmp` tmpfs, the
NVRAM entry) followed from the install not running.

**Rehearsal 2 (2026-12-15, Chopin, from 7350d5c3)** got through the
partitioning, LUKS1, unpackfs, the fstab module (crypttab `luks-<U>
UUID=<U> none luks`), luksbootkeyfile, dracutlukscfg and `dracut -f -H
--kver 6.18.67-1mamba-x86_64` (the key file, `etc/crypttab`, the systemd
and crypt modules all in the image), then stopped at the script's own
check of the initramfs's crypttab: it wanted the fstab module's line
verbatim (`UUID=<U>`), but dracut 113's crypt module, host-only,
overwrites install_items' copy with its rewrite, `luks-<U>
/dev/disk/by-uuid/<U> none luks` ("The initramfs's crypttab", above; the
file being there at all rules out the other outcomes, since with no line
matched the module removes it). The check now wants exactly that line
(`initrd_crypttab_text`), and so do the rehearsal's log check and its
installed-system check (`want_initrd_crypttab`); the unit tests model
70crypt's filter. The rest of the later checks were read against the
image's tools: GRUB 2.16's grub-install writes `cryptomount -u %s` into
the EFI image's load.cfg and grub-mkconfig_lib writes `cryptomount -u
$uuid` (the checks take the UUID with or without dashes); `update-grub` is
`grub-mkconfig > /boot/grub/grub.cfg` (after a copy to `grub.cfg.old`);
grubcfg's `which dracut`/`which plymouth` find both (`/usr/bin/which` is
in the image), and its `rd.luks.key=/crypto_keyfile.bin` needs a systemd
mkinitcpio hook (the script already stops on any mkinitcpio.conf). No other
check changed. The passphrase prompts stay two: the initramfs's crypttab
keeps `none`. Its other FAILs (the NVRAM entry, the log's initramfs line)
followed from the stop.

**Rehearsal 3 (2026-12-15, Chopin, from c9cdb7dd)** installed
(`BKO-OPENMAMBA-INSTALL-OK`, the bootstrap's own checks all passed, / 755
at the install's end among them), and `mamba` booted with both typed
prompts (root's SSH 57 s after power-on). 42 `ok` lines: the layout,
fstab, crypttab, the swap file, GRUB (`set lang=en_US` in grub.cfg, the
grub-btrfs submenu `openmamba snapshots`), the ESP, the initramfs, the
user, ufw, no leak, bs1-adopt twice. One FAILed: "openmamba-postinstall: /
755, snapper's config root (640) and snapshot 1, /.snapshots 750", one
check that ANDed five conditions. The facts settle which: `ls -la /` shows
`dr-xr-xr-x` (555); the snapper list (`1 │ single │ │ ... │ root │ │ after
installation │ important=yes`) and `/.snapshots` (`drwxr-x---+`, stat's
750: the group bits are the ACL's mask) were as expected. The cause was the
check's expectation, not the replay: openmamba-postinstall's `chmod 0755 /`
(main.py) is undone at every boot by systemd 262's
`/usr/lib/tmpfiles.d/root.conf` (`z / 555 - - -`, upstream systemd's file;
`systemd-tmpfiles-setup.service`), so a stock openmamba runs with / 555.
The check is now eight, one condition each: / 555 root:root at boot;
root.conf's `z / 555`; `configs/root` 640 root:root; its `SYNC_ACL="yes"`
and `ALLOW_GROUPS="sysadmin"`; `SNAPPER_CONFIGS="root"`; `/.snapshots` 750
root:root; `/.snapshots`' ACL exactly
`user::rwx,group::r-x,group:sysadmin:r-x,mask::r-x,other::---` (read by
the guest's python3 from the xattr: the image has no getfacl); snapshot 1's
whole row (type single, user root, no cleanup, the description,
`important=yes`; `│` or `|` between columns). The bootstrap keeps its
install-time 755 check. The `mamba-nodrive` boot, which the stop skipped,
was read against the tools: `bs1-verify --unlock` prints `UNLOCK=attended`
for GRUB cryptodisk (as on the other Calamares rehearsals), and its
`no_leak` is the same as `mamba`'s; nothing changed there.

### Rehearsal 4 (2026-12-15, Chopin, from 5d94bcb3): PASS

`cmp-run.sh --reserve 8 12`, WORK_DIR `/mnt/bko-ram/openmamba-wt`, rescue
test image `backotter-live-linux-dev.20261214.846a1f2-amd64.img`. 59 checks
ok, 0 FAIL: the install (`BKO-OPENMAMBA-INSTALL-OK`) and its teardown; the
`mamba` boot (both typed prompts, the layout, LUKS1, the subvolumes, the
swap file, GRUB, the ESP, the initramfs, the eight postinstall checks,
`/.snapshots`' ACL, ufw, no leak) and two bs1-adopt runs (family A,
attended); the `mamba-nodrive` boot, `bs1-verify --unlock` printing
`UNLOCK=attended`, and no leak in /etc, /root, /var/log or /boot. The pass
deleted the bulk; the logs of runs 1-4 are in Chopin
`/bkoscratch/openmamba-wt/` (`rehearsalN.log`, `runN-workdir/`,
`run4-logs/`; the failed runs' disk images were deleted after the pass).

### g3 run, first try (BackShot1, 2026-12-15): stopped before the erase

The bootstrap on g3's rescue stick (Ubuntu kernel 7.3.0-11-generic; the
internal disk SATA, `sda` on AHCI `0000:00:17.0`) stopped at the disk
driver check, before anything was written: "the kernel of ... has no sd,
the disk's own driver". The disk's scsi_device `0:0:0:0` is bound to
`sd` with no `driver/module` link (the stick has `sd_mod` built in) and
has modalias `scsi:t-0x00`; ed72f56b resolves that through the image
kernel's `modules.alias` and `modules.builtin.alias`. openmamba's 6.18.67
has `sd_mod` (and `scsi_mod`) built in, so `scsi:t-0x00*` isn't in
`modules.alias`, and the image ships `modules.builtin.alias.bin` but no
text `modules.builtin.alias`: no alias matched, and the fallback name `sd`
is no module. Fix: `alias_modules` also reads `modules.builtin.modinfo`
(the kernel build's `sd_mod.alias=scsi:t-0x00*` lines, which depmod's
builtin alias file is made from). On g3's sysfs and the image's own
files the disk's drivers are now `sd_mod ahci` (`ahci` by its PCI
driver's module link; ata1, host0 and target0:0:0 have no driver), both
in the image (`sd_mod` built in, `ahci.ko.xz`); after dracut -H only
`ahci` is looked for in the initramfs. An image without `sd_mod` still
stops on `sd`.

### g3 run, second try (2026-12-15): installed, first boot dark; on hold

With cd9202bc the bootstrap ran to `BKO-OPENMAMBA-INSTALL-OK` in 4 min
(19:54 to 19:58 UTC): disk drivers `ahci btrfs dm_crypt sd_mod`, all in the
initramfs or built in; NVRAM entry `openmamba` (`\EFI\openmamba\grubx64.efi`);
sda1 EFI 300 MiB, sda2 LUKS1 476.6 GiB. Log: Bigfoot
`~/backotter-work/openmamba-g3/bootstrap.log` (try 1's: `bootstrap-try1.log`).

The first boot, twice (20:00 and 21:21 local): GRUB's passphrase prompt shows
and takes the passphrase; then, as the kernel starts, the screen goes blank,
the keyboard's light goes out and Caps Lock stops answering. Typing the
passphrase blind at the second prompt brought nothing up: g3 never came onto
the network ("No route to host" at 21:25). Read from the stick between the
two boots (the volume opened read-only): the initramfs (`dracut -H`, 830
modules) has `xhci-pci`, `xhci-hcd`, `usbhid`, `hid-generic`, `hid` and
`i915`, and plymouth. g3's connectors read `disconnected`, EDID empty (as in
CentOS's "The screen"). Not told apart: a dark screen with a keyboard the
initramfs doesn't drive, or the kernel stopping early. Next, when taken up:
one boot with `quiet splash` replaced by `plymouth.enable=0 nomodeset` at
GRUB's menu (`e`), to see where it stops; then CentOS's `--keep-screen-on`
if it is only the screen.

**On hold (the user, 2026-12-15).** g3 released: no process of this branch
holds its lock; its internal disk holds this openmamba install (the
Obarun session's system on it was erased with the user's OK). g3 was left
at the dark first boot; it needs a power-off by hand.

## Unverified (each is checked against the ISO or the rehearsal)

Resolved by reading the ISO (2026-12-15):

1. Calamares 3.4.3, kpmcore 26.08.3; the Python modules are upstream's but
   one line of displaymanager (above). The C++ modules are not compared
   with openmamba's package (its source wasn't read); kpmcore's LUKS1
   create was disassembled from the image's library (above), whose sha256
   the script pins, and the rehearsal checks the layout.
2. The key file is `/crypto_keyfile.bin` (luksbootkeyfile), put in the
   initramfs by dracutlukscfg's `install_items`; crypttab says `none`
   (fstab module, above), and so does dracut -H's rewrite of it in the
   initramfs (by-uuid; dracut 113's 70crypt, read 2026-12-15 after
   rehearsal 2), so the key file opens nothing at boot.
3. grubcfg writes `GRUB_ENABLE_CRYPTODISK=y` (the root is LUKS); LUKS1 is
   always pbkdf2 (kpmcore passes no `--pbkdf`), which GRUB opens.
4. `/boot/initramfs-K.img`; the kernel package's `%posttrans` rebuilds it
   and runs `update-grub` (no kernel-install).
5. The ESP at `/boot/efi`, `/boot` on the root (the fstab above).
6. The swap file: 512 MiB in `@swap` at `/swap/swapfile` (the fstab
   module's create_swapfile).
8. SELinux is disabled in the image's `/etc/selinux/config`.
9. No XFS (availableFileSystemTypes btrfs, ext4, f2fs, nilfs2), LUKS1 only.

Still open:

7. (Rehearsal 3: `41_snapshots-btrfs` ran cleanly in the chroot, "Found 1
   snapshot(s)", and grub.cfg has `submenu 'openmamba snapshots'`.)
   grub-btrfs: `grub-btrfsd.service` is enabled (with openmamba's drop-in,
   `ConditionPathIsDirectory=/.snapshots` and a menu refresh at start);
   what its submenu names, and whether `41_snapshots-btrfs` runs cleanly in
   the installer's chroot, the rehearsal shows.
10. Whether pkexec passes the live session's `LANG` to Calamares (the
    launcher's `pkexec env ...` names only DISPLAY, XAUTHORITY and XDG
    variables). The script assumes it does (`en_US.UTF-8`); if not,
    grub-mkconfig's `00_header` writes no `set lang=en_US` line into
    `grub.cfg` (the rehearsal's facts show which one the script made;
    rehearsal 3's grub.cfg has `set lang=en_US`, as the script assumes).
11. Whether the typed second prompt is reliable in QEMU (Plymouth's prompt
    on the screen, keys through the monitor). Rehearsal 3's `mamba` boot
    took it once.

## Next

bko-holt's support is in (46179224, "What bko-holt has"). Next: the
HoltTest guest's build on Chopin and its HoltTest1 run `openmamba1`
("HoltTest guest", approved 2026-12-15), and the approval of its restore
comparison (the host-only dracut change); the
key file's keyslot re-added (judge: `keyslots_active` 2 again) in a new
HoltTest1 run, and its approval; and the BackShot1 row
`bs-openmamba` in `bs1-all/rows.json` (lane g3, attended, two prompts per
typed boot), which waits for this branch's merge.
