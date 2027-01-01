# MiniOS 6, native install: the specification

The user chose on 2026-12-28 to support MiniOS, native install first. The stick
style is refused with a clear message for now. Work is on `os/minios`.
The study behind this, with the reasons for and against, is
`docs/design/minios.md` (on `main`). This document replaces its steps, because
the real image showed some of its guesses to be wrong or incomplete.

Status: the code and its tests are written (`holt/src/minios.rs`,
`holt/src/load/minios.rs`, `holt/src/scenarios/minios.rs`). Two private guests
were built on 2026-12-28 with MiniOS's own installer
(`testvm/make-minios.sh`): `minios6` (V1, Secure Boot on) and `minios6-bios`
(V4). HoltTest1 restored both, with the code from before `origin/main` was
merged in on 2027-01-01. It must run again with the merged code (section 7). No
real machine has been tested.

## 1. What the image and the installer say

Sources: `minios-trixie-xfce-standard-amd64-6.0.5.iso` (SHA-256 checked, read
without running anything), and `minios-installer` 3.11.0 at `cd7d857`, which is
the version in the image. "Read" means seen in one of these. "Not checked" means
it needs a guest.

| Fact | How sure |
|---|---|
| `/usr/lib/os-release` is Debian 13's word for word: `ID=debian`, `VERSION_ID="13"` | Read |
| `/etc/minios-release` holds `NAME="MiniOS Linux"`, `VERSION="6.0.5"`, `EDITION="standard"` | Read |
| No package owns that file, and the installer doesn't remove it, so it stays after a native install | Read, and seen on both guests |
| `dracut-core` 106 and `minios-native-dracut` 3.11.0 are installed; `dracut` and `initramfs-tools` aren't | Read |
| `dracut --force --kver K` writes `/boot/initrd.img-K`: the name is dracut's own default there | Read |
| `lsinitrd` and `cpio` are there | Read |
| The image has no GRUB package at all. The installer downloads what it needs, if the user lets it | Read |
| `bootx64.efi` is a shim signed by Microsoft's 2011 key; `grubx64.efi` is Debian 13's signed GRUB 2.12, whose built-in directory is `/EFI/debian` | Read |
| Root is ext4, ext2 or btrfs without subvolumes (ext3 too, by hand); no LUKS and no LVM | Read |

### The boot variants the installer makes

| | Firmware, placement | Packages downloaded | How it boots |
|---|---|---|---|
| V1 | UEFI, new ESP | yes: `grub-common`, `efibootmgr` | `EFI/boot/` (shim, GRUB, 32-bit too). The same small `grub.cfg` in `EFI/boot`, `EFI/debian`, `EFI/ubuntu` and `EFI/minios`. No firmware entry: the fallback path starts it. `/boot/grub/grub.cfg` from `grub-mkconfig` |
| V2 | UEFI, new ESP | no | As V1, but there are no GRUB tools at all, and `/boot/grub/grub.cfg` is a fixed text of one entry, with `root=UUID=` |
| V3 | UEFI, an ESP that was there | yes: V1's, and `os-prober` | The loaders and `grub.cfg` in `EFI/minios/`; `EFI/debian/grub.cfg` only says `configfile ($root)/EFI/minios/grub.cfg`; a firmware entry "MiniOS" for `\EFI\minios\bootx64.efi` |
| V4 | BIOS, whole disk | yes: `grub-pc` | Ordinary Debian: `grub-install --target=i386-pc` |
| V5 | BIOS, whole disk | no | EXTLINUX in `/boot/extlinux`, its MBR code, no GRUB |
| V6 | BIOS, beside another system | yes: `grub-pc-bin`, `grub2-common` | The other system's GRUB, through an entry in its `custom.cfg`. MiniOS owns no boot code |
| V7 | BIOS, a disk partitioned by hand | yes: `grub-pc-bin`, `grub2-common`, `os-prober`, but not `grub-pc` | As V4: `grub-install --target=i386-pc`, so MiniOS's own GRUB |

The small `grub.cfg` is three lines: `search --no-floppy --fs-uuid --set=root
UUID`, `set prefix=($root)/boot/grub` (or `/grub` with a separate `/boot`), and
`configfile $prefix/grub.cfg`.

### What bko-holt would do wrong today

- **Any variant:** `dump` takes it as Debian 13 and says nothing. `load` refuses,
  as it knows no initramfs generator.
- **V1, V3:** `grub-install --target=x86_64-efi` isn't there. **Nor is
  `update-grub`**: it comes in `grub2-common`, and the installer adds only
  `grub-common`, which has `grub-mkconfig`. The study missed this.
- **V2:** neither tool is there.

## 2. What we support

- **MiniOS 6, amd64, native install, V1 to V4 and V7.**
- **Refused by `dump`, each with its own text:** the stick style; V5; V6; any
  major version but 6; a MiniOS without `/etc/minios-release`.

Why V5 and V6 are refused: `load` can't write EXTLINUX, and V6's boot code is
another system's. The user's rule is to refuse a rare setup and explain it, not
to guess. The text names the way out, every step of it: install `grub-pc`, run
`grub-install` on the disk, run `update-grub`, restart, dump again. The package
alone isn't enough: on a system that never had GRUB, its install script runs no
`grub-install` and makes no `grub.cfg`.

## 3. The design

The guiding rule: **on UEFI, MiniOS's loaders are files on the ESP. The restore
brings them back, and nothing runs `grub-install` over them.** AnduinOS works the
same way (`anduinos_signed_grub`).

### `dump`

1. **New module `holt/src/minios.rs`.** It reads `/etc/minios-release` and
   nothing else to tell that this is MiniOS. Where that file is there but
   `NAME` isn't `MiniOS Linux`, `dump` refuses it as it does another version: to
   take it as a plain Debian would be a guess.
2. **Refusals**, in `dump_with()`, beside Tiny Hat's:
   - **Stick style:** `/` is an overlay or aufs mount. "MiniOS started from its
     modules (a stick, or a live install on a disk) isn't supported: `/` is a
     merged view, not a file system on a disk. Use MiniOS's own session export,
     or copy the whole device while MiniOS isn't running. bko-holt supports
     MiniOS 6 installed in native (Classic) mode."
   - **Another major version**, or none that can be read.
   - **BIOS without GRUB of its own.** MiniOS has its own where all three hold:
     an MBR has GRUB's code, `grub2-common` is installed, and
     `/boot/grub/i386-pc/core.img`, which `grub-install` leaves, is there. The
     package `grub-pc` says nothing: V7 lacks it, and V5 with only that package
     added still starts by EXTLINUX. The text is V5's where
     `/boot/extlinux/extlinux.conf` is there, else V6's, which says that another
     system's loader starts it.
   - **A tree that isn't running:** where the last check fails and the tree has no
     `/proc/self/mountinfo`, or its `fstab` mounts `/boot/efi`, `dump` says that
     it can't tell how this MiniOS starts, and to use `bko-holt source open`.
   - **The same in a disk already opened with `source open`:** where `fstab`
     mounts `/boot/efi`, the disks don't show whether this MiniOS starts by UEFI
     or BIOS. With its ESP mounted, that happens only where some disk has BIOS
     boot code and the rescue system started by BIOS. The way out is to start
     the rescue system by UEFI, open the disk again and dump again: `dump` then
     takes the machine for UEFI. With its ESP not mounted, that wouldn't help,
     and the text says to connect the disk that has it.
   - **No `/etc/minios-release`, but `minios-native-dracut` is installed:** the
     text says to put the file back. Otherwise it would pass for a Debian 13 with
     dracut, and `load` would fail only after it had written the disk.

   V5 and V6 need the firmware mode and the package list, so they are checked
   after the report is built, with the other systems' refusals. Where the
   package list can't be read, `dump` says so and `load` refuses the dump.
3. **`os.minios`** in the dump: `{version, edition}`. It is written for MiniOS
   only, so no other dump changes. `load` tells MiniOS by it.
4. **`boot.initramfs.generator`** is `dracut` where `minios-native-dracut` is
   installed. That package goes on the list of recorded packages.
   `dracut-core` doesn't, as that would change other systems' dumps.
   With `initramfs-tools` in its place, the system is an ordinary Debian there,
   and nothing special is needed.
5. **`boot.loader`:** with GRUB in `EFI/minios` or `EFI/BOOT`, it is GRUB through
   shim, whatever menu started MiniOS and whatever comes first in the boot
   order. Another system, on the same ESP or on another disk, may have
   systemd-boot, rEFInd or Limine. Only on MiniOS: told by
   `/etc/minios-release`, so also where `initramfs-tools` replaced
   `minios-native-dracut`.
   The exception: GRUB is only in `EFI/BOOT`, and the fallback loader there is a
   copy of another loader on the ESP. Nothing starts that GRUB then. The other
   loader is named, and `load` refuses it (section 6 has one case that this
   misses). A copy of shim is not another loader:
   shim is told by its own name (`shimx64.efi`) in any directory, or by
   `bootx64.efi` in `EFI/minios` only. Limine may be kept as
   `EFI/limine/BOOTX64.EFI`.
   All this looks at one ESP only, the one `load` uses: `/boot/efi`, else the
   first. What another disk's mounted ESP holds changes nothing.
   The name must be right in the dump, as `load` uses it for more than its own
   check: under GRUB, `--reformat` makes only ext4 of the file system with
   `/boot`, and under another name it would allow xfs.

### `load`

1. **Initramfs:** the existing dracut step. No new code.
2. **UEFI (V1, V2, V3):** an arm of its own in `loader_steps`
   (`load/commands/boot.rs`), before the generic GRUB one:
   - no `grub-install`; a note says that shim and GRUB are the restored ones;
   - `/boot/grub/grub.cfg` is remade with `grub-mkconfig -o`, if the dump has
     `grub-common` (V1, V3). `os-prober` is off for that, as for any system;
   - with no GRUB package (V2), the restored `grub.cfg` stays, and a note says
     so. It names the kernel by path and the root by UUID, and both are the
     same after a restore.
3. **A check before anything is written:** the ESP must hold MiniOS's GRUB, in
   `EFI/boot` or `EFI/minios`, and its small `grub.cfg` must name the file
   system that holds `/boot`. If not, that is a plan problem. We don't guess
   whose loader it is.
   The signed GRUB reads `EFI/debian/grub.cfg` first, so the check starts there:
   it is either the small file itself (V1, V2), or V3's one line that hands over
   to `EFI/minios/grub.cfg`. The dump already records the first
   (`debian_grub_stub`); for MiniOS only, it records the second too
   (`minios_grub_stub`).

   Where it hands over, GRUB must be in `EFI/minios`: one in `EFI/BOOT` may be
   the other system's. An ESP that wasn't mounted for the dump gets a text of its
   own, as nothing is broken then.

   With GRUB in `EFI/minios` (V3), `--removable` is a plan problem, as nothing is
   copied to the fallback path. `--no-nvram` gives a warning that the machine may
   not start until an entry is made, and names the file for it (`bootia32.efi` on
   32-bit firmware). The same warning comes where the dump's boot order has no
   entry for MiniOS.
4. **BIOS (V4, V7):** Debian's path. No new code, but a test.
5. **Boot entry:** made again only if the source had one (V3). `load` does this
   already; a test holds it. The dump may have none where the rescue system
   started by BIOS, or where the firmware lost it. `load` makes none then, and
   the warning above says so.

### Points settled by reading the code

- **No option changes a UUID.** `--new-uuids` is refused for every system.
  `--reformat` keeps the UUID, and under GRUB it makes only ext4 of the file
  system with `/boot`. V2's fixed `grub.cfg` names the root by UUID and the
  kernel by a path that a root without subvolumes keeps, so it stays right.
- **Nothing after the arm touches the loader.** The copy to the fallback path is
  inside the generic GRUB arm, which MiniOS doesn't reach. After the arm only the
  source's own boot entries are made again.
- **A disk that isn't running** is opened with `bko-holt source open`, and
  `dump` runs in it. A native MiniOS is an ordinary system there. Whether it
  starts by UEFI is told by its disks, and by how the rescue system started only
  where they say both or neither. A disk in stick style has no installed system
  for `source open` to find. `dump --disk` is for a few other systems, and
  MiniOS isn't one. `dump --sysroot` describes a tree by the tree's own `/proc`
  and `/sys`, and applies the same refusals. A tree without them reads as one
  that starts by BIOS, so a UEFI MiniOS mounted by hand is refused, and told to
  use `source open`.
- **GRUB that the user installed on UEFI** (`grub-efi-amd64`, in `EFI/debian`) in
  place of MiniOS's is refused by `load`: only the layout that MiniOS's installer
  makes is supported.

## 4. Tests

- **Scenario `holt/src/scenarios/minios.rs`:** V1, V2, V3, V4 and V7, each from
  dump to plan, with the real os-release and the real file names. Each plan is checked
  for what it must run and must not run.
- **Started from another menu** (rEFInd, systemd-boot, Limine): V1, V2 and V3,
  and V3 with `initramfs-tools`. With the menu on another disk, the plan is the
  same as without it, also when that disk's ESP is mounted and its fallback
  loader is a copy of the menu. With the menu on the same ESP, its boot entry is
  made again too.
- **Another loader in shim's place in `EFI/BOOT`** (V1), also Limine kept as
  `EFI/limine/BOOTX64.EFI`: refused by `load`.
- **V3 on a shared ESP:** another system's GRUB in `EFI/BOOT`; no boot entry;
  32-bit firmware.
- **Refusals:** stick style with overlay and with aufs; V5, also with `grub-pc`
  added and nothing else done; V6; a tree that isn't running; a disk opened by
  `source open` beside one with BIOS boot code; version 5; no
  `/etc/minios-release`; an ESP whose small `grub.cfg` names another file system.
- **No change elsewhere:** a real Debian 13 is still accepted, and every stored
  dump gives the plan it gave before.
- **Guests:** V1 with Secure Boot on, and V4 (section 7).

## 5. Size

About 200 lines of code beside the tests. If it grows past 400, stop and look for
a simpler rule.

## 6. Open points

- V2, V3 and V7 have been tested only on made-up systems, not on guests.
- **A loader that hides:** on V1, a copy of rEFInd (or another loader) in
  shim's place in `EFI/BOOT`, with no firmware entry and no `LoaderInfo` that
  names it. `dump` then names GRUB, and `load` accepts it. The ESP comes back as
  it was, so the machine should start as the source did.
- **A rare refusal of a healthy V1 or V2:** the user keeps a second copy of
  `EFI/BOOT` on the ESP under another name, and starts MiniOS from another
  disk's boot menu. `dump` then names that menu, and `load` refuses. Started from
  its own disk, the same system is accepted.
- The stick style, later: the user may add it.
- A general refusal where `/` isn't on a disk. It would protect other live
  systems too, but it touches every Linux dump. It isn't part of this branch.

## 7. HoltTest1 on the guests

**This run is from before the merge of `origin/main` (`a8fcfbe93`, 2027-01-01).**
The merge changed much of `bko-holt`, `load`'s boot stage included, and
`judge.py`. No MiniOS guest has been restored with the merged code yet: only the
unit tests and the scenarios cover it.

Run `minios3` on Copland, 2026-12-28, with `bko-holt` built from `5451f31eb` and
`judge.py` at `688454930`. **Both guests PASS**, with 22 checks each:

- every stage of `load`, and the refusals of three unsafe targets;
- the files agree but for what the boot stage writes: 0 differences;
- the restored disk starts by itself, in the same state as the source
  (`running`). The restored `minios6` starts with Secure Boot on (seen in run
  `minios2`, from the same `bko-holt`);
- the two dumps agree: 0 differences.

Runs `minios1` and `minios2` had said FAIL for one missing file,
`/var/lib/dracut/console-setup-dir/etc/console-setup/null`. That file is
dracut's, not the user's. dracut's `console-setup` module deletes and remakes
`/var/lib/dracut/console-setup-dir` each time it runs, and `load` runs dracut.
The source's run was during the install, before the first start had made
`/etc/console-setup/cached_UTF-8_del.kmap.gz`, so `setupcon` wrote the empty file
`null`. In the restore the cache is there, and dracut copies the keyboard map
from it instead. The cache itself came back unchanged.

The user approved a rule for it on 2026-12-28: `judge.py` accepts this one file
as missing, at this exact path. As with any change to `judge.py`, every HoltTest2
cell becomes due once the farm uses it.

**The user approved this restore output on 2026-12-28** (run `minios3`, both
guests). Still to do before this branch goes into `main`:

- HoltTest1 of `minios6` and `minios6-bios` again, with `bko-holt` built from the
  merged code. If the restore output differs from run `minios3`, the user
  decides on it;
- a BackShot1 run on a real machine, only after the user says so;
- the row in `docs/design/bs1-all.md`.

## 8. BackShot1

`testvm/realworld/minios-bootstrap.sh SERIAL ISO KEYS_DIR HOSTNAME` installs
MiniOS 6.0.5 in native mode on a test laptop, from the rescue stick. It is
written, and **its QEMU rehearsal has not run yet** (2026-12-28).

**How it installs.** It runs MiniOS's own `minios-deploy`, unchanged, with the
command line of the test guest `minios6` (V1). The installer must believe that it
runs in a MiniOS live session, so the script makes the session's tree in memory:
the ISO's six modules under a writable layer, and
`/run/initramfs/memory/{data,bundles,changes}`. The installer refuses a medium on
a loop device, so the script puts a read-only device-mapper device over the
ISO's loop device. The installer copies the modules, not the tree that runs, so
none of this reaches the disk.

**What can fail comes before the erase.** The script checks the ISO's SHA-256,
the disk, and the installer's own plan. It then runs the installer's dry run
(`minios-deploy install … --dry-run`), which makes the installer's other checks
and writes nothing: the medium, its own overlay of the modules, and the kernel.
A dry run skips the check of the package servers, so the script calls that
function itself. It also downloads the packages with the installer's own
function. An apt hook in the live tree then gives them to the installer, which
asks for them only after the erase. If the installer still falls back to V2, the
script fails.

One risk stays: the installer asks the package servers again after the erase. If
the network fails just then, the disk is erased and nothing is installed. Run
the script again.

**What differs from a person's install:**

- the disk is taken apart and wiped first;
- the live system never started, and the running kernel is the rescue's;
- for BackShot1 only: root's SSH key, a file in `sshd_config.d` that lets root in
  by key, the fixed host key, and a random password for `tester`, kept in
  `/root/tester-password`.

**BackShot1's own scripts.** Two changes were needed, both in `bs1-manifest` and
only for a baseline with `/etc/minios-release`:

- the rule that `judge.py` got for dracut's empty file `null` (section 7);
- the loaders on the ESP (`EFI/boot`, `debian`, `minios` and `ubuntu`) must come
  back byte for byte. For other systems, changes on the ESP are expected.

We read the other scripts: they already handle a system with dracut, without
`update-grub`, without LUKS, and with its loader only at `EFI/boot`. `bko-holt`
must be built from this branch until it is merged.

**A false alarm that can happen:** `bs1-verify` may say `changed: etc/hosts`
after a good restore. MiniOS's script for NetworkManager, `90-minios-network`,
tests at each network event whether `minios.dev`, `github.com` and a few related
sites answer. If one answers only at another address, the script puts a block of
addresses at the top of `/etc/hosts`, and takes it out at the next event. That
needs a network fault, so it is rare, and we made no rule for it. If the only
difference is the time, or the lines between `# BEGIN MINIOS NETWORK OVERRIDES`
and `# END MINIOS NETWORK OVERRIDES`, the restore was right.

**Tried on Copland on 2026-12-28, without a disk:** the part before the erase
(but for the disk's checks and the installer's plan). The live tree starts, the
installer's functions accept the medium, and 30 packages are downloaded. With no
network, the installer's function then takes all 30 from the hook. The checks
that the dry run makes of the medium, the overlay and the kernel pass too, called
one by one. The dry run itself needs a disk, so the rehearsal is its first test.

**The rehearsal,** on Copland, under a reservation, with a copy of this branch in
`~/backotter-work/minios-wt`:

```
cd /mnt/bko-ram && WEAR_TAG=minios:rehearse DISK_DIR=/bkoscratch/minios-wt \
  ~/backotter-work/cmp-run.sh --reserve 6 12 ~/backotter-work/minios-wt/testvm/realworld/minios-bootstrap-qemu.sh \
  ~/backotter-work/images/linux/test/backotter-live-linux-dev.20261228.a155ae9-amd64.img \
  ~/backotter-work/minios-wt/iso/minios-trixie-xfce-standard-amd64-6.0.5.iso /mnt/bko-ram/minios-wt
```

It must print `PASS`. Its three boots: the stick (three runs that must refuse,
then the install); the installed disk with Secure Boot on, with `bs1-adopt` twice;
the stick again. It doesn't rehearse the backup and the restore.

**Still to do:** the rehearsal; then, only after the user says so, the run on a
laptop; then its row in `docs/design/bs1-all.md` and
`backshot1/bs1-all/rows.json`.
