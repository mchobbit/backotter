# Soplos Linux: how bko-holt will support it

2027-01-01. **Steps 1 to 4 of section 9 are built: dump, load and their tests,
which run on made-up trees. No dump or load has run on a real Soplos.** The
2027.01 image was installed in QEMU in six layouts; section 8 says what that
settled. The study is
`docs/design/soplos.md`. The user decided to support all three boot loaders of
Soplos. This file says what the code does; where the first plan was different,
section 3 says so under "Changed while building".

## In short

- One row covers every edition: `("soplos", "*", "Soplos Linux")`.
- **GRUB** already nearly works. It needs its names in three places.
- **systemd-boot and Limine** read their kernels and images from a FAT partition.
  Today load remakes the image in `/boot` only, so the restored machine would
  start with the old one. load will renew those copies too.
- **Limine on BIOS** is new: dump will recognise it, and load will write its boot code.
- What we can't restore, dump refuses, so nobody learns it at restore time. Where
  the disk doesn't say for certain which loader starts Soplos, dump refuses too.
- **Size: about 830 lines of Rust without comments, empty lines and tests.** The
  estimate was 320. The repository's formatter spreads the code over more lines, and
  the review added the rules on boot entries.

Words: the **FAT** is the partition the boot loader reads; a **FAT image** is an
initramfs on it; **K** is a kernel version; **N** is the system's folder on the
FAT, normally the edition's codename (`tyron`, `tyson`, `boro`, `sway`); **T** is
the target, `/mnt/bko-target`.

## 1. What is supported

| Firmware | Loader | Plain | LUKS2 root | FAT |
|---|---|---|---|---|
| UEFI | GRUB | yes | yes, `/boot` outside it | ESP at `/boot/efi`; no kernels on it |
| UEFI | systemd-boot, also behind shim | yes | yes | ESP at `/boot/efi`, or a FAT `/boot` |
| UEFI | Limine | yes | yes | `FAT_DIR` of `install.conf`, normally `/boot/efi` |
| BIOS | GRUB | yes | yes, `/boot` outside it | none |
| BIOS | Limine | yes | yes | `/boot/limine` |

- BIOS machines may have a GPT or an MBR table.
- LUKS2 changes no boot file's name or place. Ordinary encrypted swap gets a
  random key at each start, and load handles that today (`load/layout.rs:1304`).
  A hibernation swap is a second LUKS2 container.
- Manual partitioning is covered: separate `/home`, `/usr`, `/var`, `/opt` or
  `/srv`, another file system than btrfs, and no separate `/boot`. With
  systemd-boot or Limine, `/boot` may then be inside the LUKS root: both loaders
  read only the FAT.
- Limine beside another system with a small ESP: the installer also makes a FAT at
  `/boot/limine` but doesn't use it. That is normal. Kernels that didn't fit on the
  ESP have no FAT image, and need none.
- Installs by the older Calamares (up to 2026.11) use GRUB. Those with `/boot`
  inside LUKS are refused (decision 4).

### What dump refuses

Each is a warning marked `restore_refused` (`sys.warn_refused`), so the dump is
still written. dump keeps the text in `boot.soplos.refused`, and load refuses with
the same text. The first case that applies is used. load also refuses a Soplos
layout without `boot.soplos`: `dump again with this bko-holt`.

| # | Case | Text (after "Soplos Linux: ") |
|---|---|---|
| 1 | The loader is none of the three | `its boot loader is NAME (UEFI or BIOS), and bko-holt load restores Soplos only with GRUB, systemd-boot or Limine: it refuses this layout` |
| 2 | The files and the last start don't agree on one loader | `it has the files of LOADERS, and it isn't certain which of them starts it (EVIDENCE): bko-holt load refuses this layout; start Soplos by its own boot entry, or remove the loader that isn't used, then dump and back up again` |
| 3 | GRUB, but no `grub-pc-bin` (BIOS) or `grub-efi-amd64-bin` (UEFI) | `a GRUB was found, but PACKAGE isn't installed, so load couldn't install GRUB again: it refuses this layout; if another system's menu started Soplos, start it by its own boot entry, then dump and back up again` |
| 4 | GRUB with `GRUB_ENABLE_CRYPTODISK=y` | `GRUB opens the encryption itself (GRUB_ENABLE_CRYPTODISK=y), which bko-holt load hasn't been tested with on Soplos: it refuses this layout` |
| 5 | Limine, but not as `limine-install` sets it up | `Limine is the boot loader, but REASON: bko-holt load refuses this layout; run "sudo limine-install", then dump and back up again` |
| 6 | Limine with file hashes (fact 9) | `Limine's files carry hashes (Kernel Installer's Secure Boot hardening), and the initramfs that load remakes would not match them: bko-holt load refuses this layout; turn the hardening off in Kernel Installer, then dump and back up again, and turn it on again after a restore` |
| 7 | systemd-boot or Limine, but the generator isn't dracut | `the initramfs generator is NAME ("not found" if there is none), and with LOADER bko-holt load remakes only dracut's: it refuses this layout` |
| 8 | dracut, but no kernel has both its modules and an image where the loader reads it | `no kernel in /lib/modules has an initramfs at PLACE: bko-holt load refuses this layout; run "sudo update-initramfs -u -k all" (Limine: then "sudo limine-update"), then dump and back up again` |

- **REASON** (row 5) is the first that applies: `install.conf` is missing, can't be
  read or is for the other firmware; `EFI_FILE` isn't `BOOTX64.EFI` (32-bit
  firmware); the FAT isn't mounted; a named file is missing; the package `limine`
  isn't installed; a GPT disk without a BIOS boot partition.
- **PLACE** (row 8): `/boot/initrd.img-K`, `FAT/N/initrd.img-K`, or `FAT/TOKEN/K/`,
  with the token's value written out.
- Row 3 is skipped when the package list couldn't be read (`boot.packages_error`).

Not refused, but said:

- **dump warns** when the FAT has less than 64 MiB free: a remade image can be
  larger than the old one. If it doesn't fit, the boot stage stops with a message.
  (64 MiB is our judgement.)
- **The plan notes** an image whose kernel has no modules: it stays as restored. "Has
  modules" means that `/lib/modules/K/kernel` is there. A removed kernel can leave
  `/lib/modules/K` behind with only an index or DKMS's modules.
- **The plan says**, for systemd-boot and Limine on UEFI, when Soplos may not start
  by itself: see "Which boot entry goes first" in section 3.
- **The plan notes** when every kernel's name ends in `-v2`, `-v3` or `-v4`: `the
  target's processor must have at least that level, or no kernel starts`.
- **The plan notes**, with Secure Boot on, GRUB on UEFI and no
  `grub-efi-amd64-signed`: `the new GRUB is unsigned: turn Secure Boot off for the
  first start, and sign the boot files on Kernel Installer's Secure Boot page
  before turning it on again`.

## 2. Facts the design rests on

**Seen** means read in code, never on an installed machine. **Inferred** means
concluded from it. system.rs is in soplos-linux-installer `95c06396`; the
`limine-*` scripts and common.sh are in limine-soplos 1.0.1.

| # | Fact | Source | Certainty |
|---|---|---|---|
| 1 | `ID=soplos`, `VERSION_ID` is year.month, `VERSION_CODENAME` is the edition | soplos-release 1.0.1-5 | seen |
| 2 | Installer 3.x puts GRUB in `EFI/<codename>` with `--force-extra-removable`, and never in `EFI/debian`. For Calamares this is unknown | system.rs:606-614 | seen |
| 3 | A later GRUB package upgrade, and Welcome's repair tool, run `grub-install` without an id, so `EFI/soplos` appears beside `EFI/tyron`. Both are Soplos's own | grub2 2.14-5, postinst.in:503-523 | inferred |
| 4 | With systemd-boot or Limine, the installer removes GRUB and shim. If that fails, it only logs a warning | system.rs:523-544 | seen |
| 5 | With GRUB, the installer adds no GRUB package on either firmware: both use the image's set. `grub-pc` and `grub-efi-amd64` conflict, so one firmware always lacks its main package. The two `-bin` packages can both be there | system.rs:574-621; grub2 `control` | seen; that the image has both `-bin`: inferred |
| 6 | The installer runs `update-initramfs`, then `kernel-install add K vmlinuz`. A new systemd-boot entry so names `/tyron/K/initrd`, a separate dracut run. An unused `initrd.img-K` may lie beside it. A later `update-initramfs -u` makes the entry name `initrd.img-K`, a copy of `/boot`'s | system.rs:553-562; dracut `50-dracut.install`; Debian's `55-initrd.install` and post-update hook | seen; the result: inferred |
| 7 | Kernel Installer's anti-cheat setup installs shim. Debian's systemd-boot then puts shim in `EFI/soplos/shimx64.efi` and in `EFI/BOOT`, with no `grubx64.efi` beside it | systemd 263-1, systemd-boot.postinst | seen |
| 8 | `limine-update` copies `/boot/initrd.img-K` to `FAT/N/initrd.img-K`, only while there is space. It also mounts **every** ESP on the machine and adds what it finds to the menu. In a restore it would list the rescue stick | limine-update | seen |
| 9 | Kernel Installer can add a hash to each path in `limine.conf`. Limine then refuses changed files. Marker: `/etc/soplos-kernel-installer/limine-enrolled` | common.sh:13-17 | seen |
| 10 | Limine on UEFI is `EFI/N/BOOTX64.EFI` with `limine.conf` beside it. Its path doesn't contain "limine", so only `LoaderInfo` or the files tell | limine-install; `boot.rs:1639`, `:1674` | seen |
| 11 | BIOS Limine: `limine bios-install DISK NUMBER` on GPT, where NUMBER is the BIOS boot partition; no number on MBR. `limine-bios.sys` is always renewed with it, so the two probably must match | limine-install, `bios_install` | seen; the reason: inferred |
| 12 | `install.conf` keeps the BIOS disk's name (`DISK=/dev/sda`), and a `limine` upgrade writes boot code to that name. It can be out of date | limine-install, `--refresh` | seen |
| 13 | dracut is host-only and strict, so an image made for the old hardware may not start the new | soplos-release, `soplos.conf` | seen; the effect: inferred |
| 14 | Outside "minimal" mode, the installer replaces the image's kernel with one for this processor's level (v1 to v4) | installer, helper/kernel.rs | seen |
| 15 | dump takes the loader from the booted file or `LoaderInfo`; in a source the stick opened, from NVRAM's first entry. That can be another system's GRUB, whose menu started Soplos | `boot.rs:1601-1728`, `:1833` | seen |
| 16 | On BIOS with Limine, dump finds "unknown", or "grub" if `grub-pc` was left behind. load has no arm for BIOS Limine | `boot.rs:1756-1820`; `commands.rs:15003` | seen |

## 3. The design

Four choices, and why:

1. **load doesn't run the distribution's own refresh.** `update-initramfs` would
   lose what load keeps from the old image (modules, resume, crypttab lines).
   `limine-update` would put the rescue stick in the menu (fact 8).
2. **A copy stays a copy.** dump records whether a FAT image equals
   `/boot/initrd.img-K` byte for byte. If so, load copies the remade image over
   it. If not (fact 6), load remakes it in place from itself, as it does for
   Gentoo's `bls` layout today.
3. **systemd-boot isn't installed again.** Its files come back with the ESP.
   `bootctl install` would replace a signed binary, or shim (fact 7).
4. **One place decides.** dump works everything out from the finished report and
   records facts, paths and a refusal. load follows the record.

### New file `holt/src/boot/soplos.rs` (dump)

One entry point, `pub(crate) fn settle(sys: &Sys, out: &mut Value)`. `report.rs`
calls it once the report is built, before load's warnings are collected. So it can
use the mounts, disks, boot code, ESP lists and packages that the report holds. It
returns at once unless `os.id` is `soplos`.

**Which loader.** First, whose files are there:

- **Limine**, if `install.conf` is for this firmware and passes row 5's checks. On
  BIOS, the disk that holds the FAT must also have boot code of kind `unknown` in
  its MBR. That disk is found by the FAT's mount, never by `DISK=` (fact 12).
- **systemd-boot** (UEFI): `EFI/systemd/systemd-bootx64.efi` and its package.
- **GRUB**: on UEFI, `grubx64.efi` in `EFI/<codename>` or `EFI/soplos`; on BIOS,
  a disk whose MBR has GRUB 2's code.
- Two cases count only so that dump refuses (row 2) and doesn't guess:
  - UEFI: a GRUB in **another edition's** folder, beside systemd-boot or Limine. It can
    be this Soplos's from before a change of edition, or a second Soplos's. Only a
    start of the other loader itself settles it. With no other loader there, today's
    answer stays: GRUB.
  - BIOS: a Limine that **fails** row 5's checks, when its package or `install.conf` is
    there and some disk's MBR has code of kind `unknown`. A GRUB on another disk then
    isn't taken for Soplos's loader. With no GRUB anywhere, row 5 is used.

Then what the last start says (UEFI only). The started file is the one that
today's code uses. If it is the fallback, or there is none, the file that the
fallback is a copy of (`same_as`) is used instead.

- A file in another system's folder says nothing: its menu started Soplos.
- Otherwise `LoaderInfo` says it. Without that, the file does: `EFI/N/BOOTX64.EFI`
  is Limine, `systemd-bootx64.efi` is systemd-boot, and `grubx64.efi` is GRUB. shim
  is GRUB if `grubx64.efi` is beside it, else systemd-boot (fact 7).

| Files of | The start says | Result |
|---|---|---|
| one or more | one of them | that one |
| exactly one | nothing | that one |
| none | anything | today's answer (Limine, too, if `LoaderInfo` or `install.conf` says so: then row 5) |
| otherwise | | row 2 |

On BIOS, a "grub" that rests only on an installed package counts as "unknown".
Then row 5 is used if the `limine` package is installed, else row 1. `settle`
changes `boot.loader` (`name`, `package`, `via_shim`, a line of `evidence`) only
where the result differs from today's answer.

**What it records**, as `boot.soplos`:

```json
{"refused": null,
 "images": [{"version": "K", "path": "/boot/initrd.img-K", "fat": false, "modules": true, "copy_of": null},
            {"version": "K", "path": "/boot/limine/tyron/initrd.img-K", "fat": true, "modules": true,
             "copy_of": "/boot/initrd.img-K"}],
 "limine": {"fat": "/boot/limine", "name": "tyron", "conf": "/boot/limine/limine.conf",
            "disk": "sda", "bios_part": 1, "conf_disk": "/dev/sda"}}
```

- `images` has every `/boot/initrd.img-K` first, then every FAT image. A FAT image
  is listed even when `/boot` has none for that K, or K has no modules.
- systemd-boot's come from `gentoo_bls::bls_json` (unchanged). Kept are the entries
  under the entry token, else under the machine ID, on the ESP and on a FAT `/boot`:
  systemd-boot reads both. Snapshots' entries have another form, and aren't listed.
- Limine's are the files `FAT/N/initrd.img-*`, not those in folders below.
- `install.conf` values are used only if made of letters, digits and `/._-`, or
  `''`. The FAT must be a safe absolute path, and N a single name.
- Hashes (row 6): the marker exists, or a line of `limine.conf` ends in `#` and 64
  or more hexadecimal digits.

### New file `holt/src/load/soplos.rs`

- `soplos_refused`: `boot.soplos.refused`, or the text for a missing record.
- `soplos_notes`: the two notes on processor level and signing. `soplos_images`: one loop over
  `images`. If `copy_of` was remade: `cp`, then `touch -r`, as `elilo_cmds` does.
  Else, with modules: `dracut_one` on that path, with `DRACUT_ONE_IMAGE_KEEP_MODE`
  in `/boot` and `DRACUT_ONE_IMAGE` on the FAT (and their `_TAB` forms). Else a
  note. Each path must pass `safe_target_subpath` and each K must be one name.
- `soplos_loader`, for systemd-boot and Limine:
  - UEFI: a note that the loader and its menu came back with the ESP, and that only
    the boot entries are made.
  - `--removable`: systemd-boot uses `store_removable`. For Limine, one step copies
    `EFI/N/BOOTX64.EFI` **and** `limine.conf` to `EFI/BOOT`, unless a loader is
    there already.
  - BIOS Limine: `LIMINE_BIOS` (below) on the target of `disk`, with `bios_part`.
    Then a note: `/etc/limine-soplos/install.conf still names the source's disk
    (DISK), and a later upgrade of limine writes boot code to that name: on the
    restored system, run "sudo limine-install" once if its disk has another name`.
    The restored file isn't changed, as with debconf's `install_devices`. Marker:
    `DECISION(limine-bios-disk-name)`, "Default, not asked."

```sh
# LIMINE_BIOS: sh -c SCRIPT sh FAT DISK [NUMBER], in the chroot
b=$(limine --print-datadir)/limine-bios.sys; s=$1/limine-bios.sys
[ -f "$b" ] && [ -f "$s" ] || { echo "limine-bios.sys is missing: $b or $s" >&2; exit 1; }
cmp -s "$b" "$s" || cp "$b" "$s" || exit
limine bios-install "$2" ${3:+"$3"}
```

**Which boot entry goes first** (`soplos_start`, systemd-boot and Limine on UEFI). Dump
accepts a Soplos that another system's menu started, so the source's first boot
entry can be that system's. load treats this as it does with GRUB:

| The first boot entry that starts anything | What load does |
|---|---|
| Soplos's own | nothing more |
| another system's, whose menu is known not to be in the backup | makes Soplos's own entry first: the source's, or a new one for its loader (or for shim, where shim starts systemd-boot: see below). This is the user's decision `own-boot-entry-first`. With `--no-nvram`: says which command makes it |
| another system's, whose menu may not be in the backup | a WARNING; the order stays the source's |
| one that load doesn't know (Arch's GRUB in `EFI/GRUB`), and a file system is made empty that may have had its menu | a WARNING, with the command that makes Soplos's own entry first |
| another one, and no entry for Soplos's loader is made | a note, with the command that makes one |
| none, and nothing at the fallback path that is known to start Soplos | a WARNING, with the command. This covers `--no-nvram` too |

It uses `put_own_first`, `loader_of` and `own_entry`, which GRUB has. They now know the
names of these two loaders' files, and that load doesn't write them: an entry for a
file that isn't on the ESP starts nothing. For these two loaders:

- **Only the loader's own file counts as Soplos's**: Limine's `BOOTX64.EFI` with a
  `limine.conf` beside it, `systemd-bootx64.efi`, or shim where the entry's argument
  names `systemd-bootx64.efi`. Of the fallback, what it is a copy of counts; a Limine
  there needs its own `limine.conf`, and a shim there needs `fbx64.efi`. An entry for
  shim without the argument starts nothing, or an old GRUB beside it. An old GRUB in the same folder, from before a change of
  loader, is one that load doesn't know: it would end at GRUB's prompt.
- **A new entry for shim** has the argument that Debian's `systemd-boot.postinst`
  gives it: `--unicode '\EFI\systemd\systemd-bootx64.efi \0'`. Without that, shim looks
  for a `grubx64.efi` beside it and fails. An entry of the source's keeps its own.
- **With `--no-nvram`** the machine may have other NVRAM, so load never says "put the
  source's entry first": it gives the command that makes one. Where nothing at the
  fallback path is known to start Soplos either, that is the WARNING in the last row.
- **With two ESPs, the one with the loader is used for everything**: the entry, the
  fallback and `--removable`'s copy (`soplos_esp`). The same loader left on the other
  ESP doesn't count: load remakes no images there. Where Limine's FAT isn't an ESP,
  nothing on it counts, and load warns.

### Changed while building

- The rules on boot entries above, the two row 2 cases and the test for `kernel/` come
  from the review.
- `rewrite.rs`, with `--reformat`, checks only the images in `boot.soplos.images`. An
  image that no entry names stays as restored, and would fail that check.
- The code that finds the last start's file is now a function (`started_file` in
  `boot.rs`), which `settle` uses too. What it does is unchanged.
- Kept older images (`initrd.img-K.old`) aren't remade.
- Some tests of section 6 have other names or were joined; the table there is right.

### Small changes in shared files

| File and place | Change |
|---|---|
| `osrel.rs`, `SUPPORTED`, after the Kali row | the row, and a comment of about 5 lines |
| `boot.rs`; `load/mod.rs` | the two module lines |
| `report.rs`, just after `warn_unknown_disks` | `crate::boot::soplos::settle(sys, &mut out);` |
| `commands.rs:27`, `DEBIAN_GRUB_IDS` | `"soplos"`, length 12: `update-grub` is run |
| `commands.rs`, `own_efi_dirs` and `esp_bootloader_id`, before the os-release ID | the codename; in the second, only if the ESP has that folder. Where the ESP has no folder with GRUB, Soplos gets its codename instead of `debian` |
| `commands.rs`, `others_vendor_dir`, the parents list | `Some("soplos") => &["soplos"]`: a GRUB in Soplos's own folder then wins over an entry that names `EFI/debian`. If only `EFI/debian` has a GRUB, it is still used. Another edition's folder is another system's too, but only where this edition's own has a GRUB or shim: without one, it can be this Soplos's from before a change of edition |
| `commands.rs`, `grub_esp` | for systemd-boot and Limine on Soplos, the ESP with that loader |
| `commands.rs`, `boot_stage`, start of the initramfs chain | `if let Some(why) = &refused { self.problems.push(..) }`, so nothing else there adds a second problem |
| the same chain, before `no_initramfs_generator` | `else if` Soplos with dracut: `soplos_images`. Another generator, possible only with GRUB, takes the general step |
| `commands.rs`, the loader match, first arms | `_ if refused.is_some() => {}`, then `("systemd-boot" \| "limine", _) if soplos => ..soplos_loader..` |
| `rewrite.rs`, the `limine.conf` list (`:1398`), `--reformat` only | also `boot.soplos.limine.conf` |
| `rewrite.rs`, `initramfs_images`, `--reformat` only | on Soplos, the images in `boot.soplos.images` |
| `commands.rs`, `loader_of`, `own_entry` and `put_own_first` | systemd-boot's and Limine's files on Soplos ("Which boot entry goes first") |
| `holt/README.md` | the label in the "Linux:" list; `boot.soplos` after `boot.gentoo` |
| `mondo/tests/matrix.tsv`; counts in `mondo-testing.md` | a row for `soplos`, `*`, or mondo's own test fails |

No change is needed in `redact/`: a dump's own `os.id` and codename stay readable
already (`redact/collect.rs:58`). `VENDOR_EFI_DIRS` doesn't get the codenames.

## 4. Commands in order

Every case starts with dracut on each `/boot/initrd.img-K`, in the chroot. With a
crypttab it is the `_TAB` script; LUKS2 changes nothing else.

| Case | Then (boot entries: today's `efi_entries`, `commands.rs:18555`) |
|---|---|
| GRUB, UEFI | `grub-install --target=x86_64-efi --efi-directory=/boot/efi --bootloader-id=tyron --no-nvram`; `cp` over the fallback only if it was a copy of GRUB; os-prober off, `update-grub`, os-prober back; boot entries |
| GRUB, BIOS | `grub-install --target=i386-pc DISK`; os-prober off, `update-grub`, os-prober back |
| systemd-boot | each FAT image: dracut in place, or `cp` and `touch -r`; boot entries |
| Limine | each FAT image: normally `cp` and `touch -r`; then boot entries (UEFI) or `LIMINE_BIOS` (BIOS) |

## 5. What changes in what a restore writes

**On Soplos**, compared with adding only the row:

- `/boot/initrd.img-K` keeps the mode and owner that it had.
- The FAT images in use are renewed. Kernels, menus, entries, snapshots' images and
  the unused image of fact 6 stay as restored.
- BIOS Limine: boot code in the MBR and in the BIOS boot partition. On the FAT,
  `limine-bios.sys` changes only if it differs from the package's.
- The systemd-boot binary, and shim, stay the source's.
- Boot entries (UEFI): the source's, in their order. Soplos's own is put first, or made,
  only where another system's would stop with nothing to start.

**The user must approve this restore output**, with the fsmeta/judge comparison.

**On every other system: no dump changes.** One plan can change, as with every new
row: a system started through `EFI/soplos` now sees that as another system's folder
and puts GRUB in its own (`installers_efi_dir` reads `SUPPORTED`). Proof:

1. The corpus plans (`golden_plans`) pass **without** being blessed. No corpus dump
   names an `EFI/soplos` (checked by search).
2. A test dumps a CachyOS and a Debian tree that also hold
   `/etc/limine-soplos/install.conf`: no `boot.soplos`, and the same loader.
3. Every new branch tests `os.id`; the reviewer checks each one.

## 6. Tests, from a fake tree to a dump and a plan (`holt/src/scenarios/soplos.rs`)

| Test | What it proves |
|---|---|
| `soplos_dumps`, `sd_boot_images_of_this_system`, `limine_images_and_a_small_esp` | what dump records: the loader, the images and Limine's setup; the space warning |
| `uefi_grub_plain`, `uefi_grub_luks2_random_swap` | named image, `--bootloader-id=tyron`, `update-grub`, no FAT copy; with LUKS2 the `_TAB` script, and the swap left to crypttab |
| `uefi_grub_folders` | started through Debian's `EFI/debian`: GRUB goes to `EFI/tyron`; only `EFI/debian` there: it stays; `EFI/tyron` and `EFI/soplos` with no entry: `tyron`; codename `tyson` with an entry for `EFI/tyron`: `tyron`; started from another edition's GRUB beside its own: `tyron`; only the fallback: the codename |
| `bios_grub` | with `grub-efi-amd64` and `grub-pc-bin`, not `grub-pc`: accepted, `i386-pc` |
| `sdboot_initrd_made_in_place`, `sdboot_initrd_img_copied_luks2` | an entry naming `initrd`: dracut on that path; one naming `initrd.img-K`, equal: `cp` and `touch -r` after dracut; never `bootctl` |
| `sdboot_on_a_fat_boot`, `sdboot_other_entries_kept_and_token` | `/boot`'s entries; another token's and a snapshot's aren't touched; no token file: the machine ID |
| `sd_boot_behind_shim_offline`, `sdboot_behind_shim` | shim and no `LoaderInfo`: systemd-boot; nothing of it is written |
| `limine_uefi_luks2_boot_inside` | `/boot` inside the root; one copy per kernel; the entry `\EFI\tyron\BOOTX64.EFI`; nothing runs `limine` |
| `limine_uefi_small_esp` | two kernels, one FAT image, an unused `/boot/limine`: one copy |
| `limine_uefi_removable` | binary and `limine.conf` both copied |
| `limine_bios_gpt_and_mbr` | recognised with `grub-pc` still installed; `LIMINE_BIOS` after the copies, on the **target's** disk, with the right number (none on MBR), also when `DISK=` is out of date; the disk-name note |
| `which_loader` | a table: started from Debian's menu, with and without a leftover GRUB package; an old `install.conf` with GRUB or systemd-boot in use; two loaders and no proof (row 2); GRUB on a second BIOS disk, beside a good and a broken Limine (row 2); another edition's GRUB beside systemd-boot (row 2) |
| `own_entry_first_beside_debian`, `nothing_starts_it_is_said` | "Which boot entry goes first": both loaders and shim (with its argument), with and without an own entry, `--no-nvram`; a fallback without `limine.conf`, or a copy of an old GRUB |
| `old_grub_beside_limine_not_put_first`, `unknown_loader_first_is_a_warning`, `two_esps_the_loaders_own` | the rest of that section: an old GRUB in Limine's folder; Arch's GRUB first in the order; a second ESP at `/boot/efi` |
| `shim_entry_without_its_argument`, `limine_on_another_esp_not_put_first`, `loader_on_no_plain_esp_is_a_warning` | an entry for shim that doesn't name systemd-boot, with and without an old GRUB beside shim; an old Limine on the second ESP; a FAT that is no ESP, and an ESP on no partition |
| `each_refusal_at_dump`, `each_refusal_at_load` | every row of section 1: `restore_refused` has the text, it is load's only problem, and no loader command is planned |
| `image_without_boot_copy_or_modules`, `not_soplos_no_field` | dracut in place, or a note, also where a removed kernel left its directory; section 5, proof 2 |
| `soplos_not_refused_for_these`, `soplos_level_and_signing_notes` | GRUB with another generator, and an unread package list; the two notes of section 1 |

Unit tests, in the files they test:

- `install_conf_plain_values_only`: good file, quoted value, `..`, missing, IA32.
- `limine_removable_script`: both files copied, unless a loader is there.
- `limine_bios_script`: run by a real `sh` with a fake `limine`: equal, unequal
  and missing files, with and without a number, a failing `limine`.
- `rewrite_edits_the_named_limine_conf`: `--reformat` edits `EFI/tyron/limine.conf`.
- `osrel.rs`: `supported("soplos", "2027.01")`, one line in the existing test; and
  `ID_LIKE=debian` alone doesn't take the row. No test lists all of `SUPPORTED`.

## 7. Scripts to write

**All need the 2027.01 image to be finished and run.** We ask the user later.

- **`testvm/realworld/soplos-bootstrap.sh SERIAL ISO KEYS_DIR HOSTNAME LOADER
  PLAIN|LUKS`** installs on one disk, chosen by serial number. It unpacks the
  image's `filesystem.squashfs` under a temporary overlay and, in a chroot:
  1. checks the image's SHA-256 and the installer's version;
  2. writes the edition to `/etc/soplos-edition` (else the codename is empty);
  3. writes the plan (JSON) from the disk's real size: mode `minimal`, which keeps
     the image's v1 kernel; for LUKS2 both `disk.encrypt` and the root's
     `encrypt`; `sameRootPassword: true`;
  4. runs `soplos-linux-installer --helper --dry-run < plan`, compares, then runs
     it without `--dry-run`; the last line must say `"success":true`;
  5. adds sshd, the test keys and a serial console: our only changes.
- **`soplos-bootstrap-qemu.sh`**, beside it: the rehearsal, with a restart.
- **`testvm/make-soplos.sh LOADER FIRMWARE PLAIN|LUKS`**: a private guest.
- **`testvm/test2/tests/test_soplos_bootstrap.py`**: arguments, the arithmetic of
  the five layouts, refusal of a wrong disk, no secret in a log.
- Lines in `testvm/janitor-rules.tsv`, `rows.json` (`bs-soplos`) and
  `policy.unmapped_ignore` of `testvm/test2/classes.json`.

Six guests are enough, since LUKS2 changes no boot file: GRUB on UEFI (plain and
LUKS2), GRUB on BIOS (plain), systemd-boot on UEFI (LUKS2), Limine on UEFI (LUKS2)
and Limine on BIOS (plain). At least one restore per loader goes **from a virtio
disk to an NVMe disk** (ht1.sh's `HT_TARGET_BUS=nvme`): only a renewed host-only
image should start there.

## 8. Assumptions to settle on a real install

| # | Assumption | If it is false |
|---|---|---|
| 1 | The image and its installer are as in the source we read | correct this file first |
| 2 | The image has both `grub-pc-bin` and `grub-efi-amd64-bin` | row 3 refuses one firmware's GRUB: find what `grub-install` uses there |
| 3 | A fresh systemd-boot install names `initrd` or `initrd.img-K` under `/tyron/K/` | row 8 refuses it; add the third form |
| 4 | `lsinitrd` reads Soplos's images | dracut still makes them, but without the source's extra modules; use the `bsdtar` reader that OpenMandriva has |
| 5 | dracut in the chroot makes an image that starts on another disk type | find the missing module, and add it by name for Soplos only |
| 6 | Limine's MBR code is "unknown" to `bootcode.rs` | if it is taken for another loader, teach `bootcode.rs` its bytes |
| 7 | `limine bios-install` works in the rescue's chroot on GPT and MBR | GPT fails: refuse BIOS Limine until fixed. Only MBR fails: refuse MBR |
| 8 | The systemd-boot and Limine boot entries exist in the source's NVRAM | the fallback starts it; `--removable` covers the rest |
| 9 | If GRUB is Debian's signed one, it finds its menu: that build may read `EFI/debian/grub.cfg` | it then has that file, which comes back too; if load must renew it, add that step |
| 10 | 64 MiB is enough room to remake one image on the FAT, also in place | raise the number, or make the image in `/var/tmp` and copy it |
| 11 | One typed passphrase opens root and hibernation swap | nothing to change: load asks for each, and the user types the same one twice |
| 12 | The anti-cheat setup adds no other loader file that `settle` mistakes (we haven't read its script) | teach `settle` that file, or refuse it by name |

An install by Calamares can't be settled with the 2027.01 image (decision 4).

### Seen on 2027-01-01

`soplos-bootstrap-qemu.sh` installed `soplos-linux-tyron-2027.01.iso` with its own
installer, and each disk then started twice by itself: GRUB on UEFI (plain and LUKS2),
GRUB on BIOS (plain), systemd-boot on UEFI (LUKS2), Limine on UEFI (LUKS2) and
Limine on BIOS (plain, GPT).

| # | Result |
|---|---|
| 1 | Holds. Installer 3.0.1-6, with the commands that the script expects |
| 2 | Holds: `grub-pc-bin` and `grub-efi-amd64-bin` 2.14-5. On both firmwares `grub-pc` is installed and `grub-efi-amd64` is removed (`rc`) |
| 3 | Holds: the entry names `/tyron/K/initrd`. `initrd.img-K` lies beside it, unused, and equals `/boot`'s; `initrd` doesn't |
| 6 | Holds by reading: the MBR starts `eb 3c 90 "LIMINE"` and has none of the words that `identify` looks for |
| 7 | In part: the installer's own `limine-install` worked on GPT, in a chroot on the rescue stick. MBR wasn't tried |
| 8 | Holds. `Linux Boot Manager` names `\EFI\systemd\systemd-bootx64.efi`; `Soplos Linux Tyron (Limine)` names `\EFI\tyron\BOOTX64.EFI`. Each comes first. systemd 262 also makes `Fallback Linux Boot Manager` for `\EFI\systemd\systemd-boot-fallbackx64.efi`, a file that isn't there |
| 9 | Holds. GRUB is the signed one, behind shim. With no `EFI/debian` on the ESP it finds its menu: `grub-install` writes `EFI/tyron/grub.cfg` |
| 11 | Not seen: no layout has a hibernation swap |

Also new: `/etc/os-release` is an **absolute** link to `/usr/lib/os-release`. With LUKS2,
crypttab names the random-key swap by `PARTUUID`. Limine on UEFI is also in
`EFI/BOOT`, with its own copy of `limine.conf`. Two units of VirtualBox's Guest
Additions fail on any other machine: the image has them without the kernel's headers.

The six private guests were built that day by `make-soplos.sh`, on Copland. Some were
also started on an NVMe disk, every write thrown away:

- As installed, none starts there: GRUB (plain), systemd-boot and Limine (both LUKS2)
  were tried on UEFI, and dracut never finds the root disk. So the installer's images
  are host-only, and a restore to NVMe tests row 5.
- With `nvme` added to the image, GRUB's two UEFI guests start. bko-holt's dumps on
  both disk types then have no difference, by `judge.py` with `cmp-bus.py`.
- With LUKS2 the swap has a random key, so its UUID is new at each start. `judge.py`
  now says so and doesn't compare it.

### How to run step 7 on the six guests

The guests are on Chopin, in `/bkoscratch/soplos-wt/guests` (the originals are on
Copland, in the same folder). The small hosts' RAM disks are too small for these runs.
First on the Mac, when `os/soplos` has the merged code:

```
cd ~/git/backotter-os-soplos && rsync -a --delete --exclude target holt testvm stick m@chopin.local:backotter-work/soplos-wt/
```

Then on Chopin, as `m`. This builds the branch's bko-holt:

```
cd ~/backotter-work; W=/bkoscratch/soplos-wt; S=$HOME/backotter-work/soplos-wt
mkdir -p /mnt/bko-ram/soplos-build $W/tools
WEAR_TAG=soplos:build ./cmp-run.sh --reserve 3 4 env TMPDIR=/mnt/bko-ram/soplos-build HOLT_SRC=$S/holt HOLT_OUT=$W/tools HOLT_LOGS=$W/holt-logs $S/testvm/holttest1d/build-holt.sh linux
rm -rf /mnt/bko-ram/soplos-build
```

And this runs the tests, one after the other: six from virtio to virtio (`sop1`),
then one for each loader from virtio to NVMe (`sop1n`):

```
ht() {  # RUN GUEST [HT_TARGET_BUS=nvme]
    local r=$1 g=$2; shift 2
    env WEAR_TAG=ht1:$r:$g HT_PORT=2694 HT_NO_T2_ROW=1 HT_GUEST_DIR=$W/guests/$g HT_HOLT=$W/tools/bko-holt "$@" \
        ./cmp-run.sh --reserve 16 4 sudo -E $S/testvm/holttest1d/ht1.sh $g $r >$W/$r-$g.log 2>&1
    echo "$r $g: exit $?"
}
ht sop1 soplos-grub-uefi-plain
ht sop1 soplos-grub-uefi-luks
ht sop1 soplos-grub-bios-plain
ht sop1 soplos-systemd-boot-uefi-luks
ht sop1 soplos-limine-uefi-luks
ht sop1 soplos-limine-bios-plain
ht sop1n soplos-grub-uefi-luks HT_TARGET_BUS=nvme
ht sop1n soplos-systemd-boot-uefi-luks HT_TARGET_BUS=nvme
ht sop1n soplos-limine-uefi-luks HT_TARGET_BUS=nvme
```

- **Passphrases:** nothing to type. ht1.sh reads `console-passphrase` in the guest's
  folder, types it at each start and gives it to load as a key file.
- **Results:** `/bkoscratch/holttest1d/RUN/GUEST/`. `report.txt` ends with `RESULT:`;
  `logs/fsjudge.txt` and `logs/fsmeta-compare.txt` compare the files, `logs/judge.txt`
  the two dumps. The user approves these.
- **BIOS guests** have no NVMe run: SeaBIOS can't read such a disk here. Each loader
  has a UEFI guest.

## 9. Steps

### Can be done now, without an image (1 to 4 are done)

1. Merge `origin/main`. Write `boot/soplos.rs`, the row and the lists: dump then
   recognises all five cases and refuses the rest.
2. Write `load/soplos.rs` and its calls: plans for all five.
3. Tests of section 6, then bko-holt's whole suite and mondo's, by
   `testvm/holt-warm` on a build host.
4. Adversarial review of every `holt/src` change; fixes.
5. Scripts of section 7 with their unit tests, marked "not rehearsed". The branch
   then **stays unmerged**: it isn't tested.

### Needs the 2027.01 image

6. Ask for the image. Rehearse in QEMU, settle section 8, and correct this file.
7. The six guests (built): HoltTest, the fsmeta/judge comparison and the user's
   approval. The commands are at the end of section 8.
8. BackShot1 on a testbed the user names; then the `bs1-all` row and a memory note.

## 10. Decisions for the user

1. **If one loader fails its test and the others pass, may the branch merge with
   that loader refused by name?** Yes (user, 2026-12-28). Dump says so in time.
2. **Limine with Secure Boot hashes: refuse, or restore it with the old image?**
   Recommended: refuse. The old image might start only on similar hardware.
3. **Later, when the image exists:** which testbed, and which loader for
   BackShot1? Recommended: Limine on UEFI with LUKS2. systemd-boot and BIOS Limine
   are then tested in guests only.
4. **Older encrypted installs, by Calamares, with `/boot` inside LUKS: refuse, or
   test and support them?** Recommended: refuse for now (row 4). load restores that
   layout on other systems, so it would probably work, but testing it on Soplos
   needs a second image, 2026.11.
