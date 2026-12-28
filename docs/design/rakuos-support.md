# RakuOS 45 in bko-holt: the support spec

2026-12-28. RakuOS 45 (`ID=rakuos`) joins bko-holt's supported Linux list on
branch `os/rakuos`, cut from `origin/main` (docs/os-branches.md). The facts and
their sources are in [rakuos.md](rakuos.md). That study advised waiting; the
user has since decided to go ahead.

**Status: built, and tried without a restore.** R1 to R4 are done: two real
installs run in QEMU, this branch's bko-holt dumps both, and it plans both, onto
a blank disk and in place. Nothing has been restored yet; that waits for the
user's go. Section 10 says what the installs showed.

**Decided by the user, 2026-12-28:**

- The branch and its base, and the download of
  `rakuos-kde-2026.12.23-amd64.iso`.
- The first version restores unencrypted installs, and LUKS2 installs opened
  with a passphrase.
- Work stops before the first restore test until the user says go.
- Choice 1: the user mounts the EFI partition before the dump.
- Choice 3: only the installer's automatic layout is restored in version 1.
- Choice 5: the test guest may download two small packages from RakuOS's
  servers, and one system image of several GB if the second deployment needs it.

Choices 2 and 4 in section 11 are still open. The text below assumes the
recommended answers; choice 2 is built that way, and the user is told so.

Paths are under `holt/src/` unless they start with another directory. M1 to M8
are messages, R1 to R8 pieces of work, A1 to A15 assumptions.

## 1. In short

RakuOS's installer leaves two things out of `/etc/fstab`: the root and the EFI
partition. bko-holt builds the restored tree from fstab, so it needs both.

| Gap | Answer |
|---|---|
| Root only on the kernel command line | Dump adds a `/` line to its own list, `storage.fstab`, from what is mounted at /sysroot. Every boot entry must agree with it |
| EFI partition never mounted | Dump stops until the user has mounted it at `/boot/efi`, as on Solus, and then adds a line for it |
| LUKS refused on ostree | A second exception beside openKylin's, with RakuOS's own checks |
| Boot loader in `EFI/fedora` | The exception Aurora has |

The added lines are marked `derived`. The system's `/etc/fstab` isn't touched,
and comes back as it was. Load then mounts everything as it does on Kinoite, so
it needs no new mount code.

**A backup of RakuOS, for the user:**

1. `mount -o ro,umask=0077 /dev/… /boot/efi` (dump prints the exact command).
2. `bko-holt dump`.
3. The backup, by dump's list of sources.
4. `umount /boot/efi`.

## 2. What is supported and what is refused

**Supported:** RakuOS 45, any edition (they share one `ID`; only KDE is
tested), as its own installer's automatic partitioning makes it on UEFI:

- one disk with an EFI partition, an ext4 `/boot` and a btrfs root, subvolume
  `@`;
- no encryption, or LUKS2 opened by a passphrase;
- any number of deployments, and the user's package layers, copied as files.

**Refused.** One function, `rakuos::refusals(&Value)`, reads the finished
layout. Dump and load both call it, so they say the same words. For M1, M2 and
M8 dump stops, because the user can fix that at once. For the others dump writes
the layout, warns with `warn_refused`, and load refuses the plan.

| | When | Text |
|---|---|---|
| M1 | Nothing is mounted at /boot/efi, and /boot's disk has one EFI partition | `RakuOS never mounts its EFI partition, which holds the boot loader, so a backup would lack it. Mount it and dump again: mount -o ro,umask=0077 DEVICE /boot/efi. Leave it mounted until the backup is done, then unmount it` |
| M2 | What is mounted at /boot/efi isn't RakuOS's EFI partition | `RakuOS: DEVICE, mounted at /boot/efi, isn't the EFI partition RakuOS starts from: WHY. Unmount it, mount the right one there, and dump again` |
| M3 | The layout isn't the one above | `RakuOS: only the layout of the installer's automatic partitioning is restored so far (an EFI partition, /boot, and a btrfs root in subvolume @), and here WHY` |
| M4 | A boot entry doesn't start this root | `RakuOS: the boot entry FILE WHY. The restored system starts from its boot entries, so bko-holt load refuses this layout; correct or remove that entry, then dump and back up again` |
| M5 | The root's container isn't opened by a passphrase alone | `RakuOS: the encrypted disk DEVICE WHY. Only a LUKS2 disk opened by a passphrase alone is restored`. For a container that isn't the root's: `RakuOS: the encrypted disk DEVICE isn't the root's, and no other is restored`. For a line of crypttab, see section 5 |
| M6 | An entry has another LUKS word | `RakuOS: the boot entry FILE has WORD, which isn't restored: only a passphrase is` |
| M7 | fs-verity is required | `RakuOS: FILE asks for fs-verity (WORD), which a backup doesn't keep, so the restored system wouldn't start`. For a setting that couldn't be read: `RakuOS: FILE couldn't be read, so whether it asks for fs-verity, which a backup doesn't keep, isn't known: if it does, the restored system wouldn't start` |
| M8 | The dump is made by a user who isn't root. It is then the only reason given: that user can't look into the EFI partition or read the disks, so the other checks would name a wrong reason (R4 saw M2 say that the right partition had no shim) | `RakuOS: only root can read the EFI partition and the disks, by which bko-holt tells whether this system can be restored: run bko-holt dump as root` |

**M2's reasons**, checked in this order:

- it isn't vfat, or its partition isn't of the EFI type;
- it isn't on the disk that holds /boot;
- it has no `EFI/fedora/shim*.efi`;
- its `EFI/fedora/bootuuid.cfg` doesn't name /boot's file system. GRUB finds
  /boot by that UUID. So a Windows, USB or old EFI partition can't be taken for
  RakuOS's.

**M3's reasons:**

- it started by BIOS;
- /boot's disk has no EFI partition, or the dump has another one beside the one
  at /boot/efi (see below);
- the root isn't btrfs, isn't subvolume `@`, or is on LVM or several devices;
- fstab has its own `/` line (an older install made with Anaconda);
- fstab has no `/boot` line, or two;
- `/`, `/boot` or `/boot/efi` isn't a backup source, or its source isn't on the
  device its line names;
- there is any other backup source on a dumped disk, however it was mounted
  (fstab, a unit, the desktop, by hand);
- fstab has another line, except swap, for a device in the dump, `noauto` or
  not;
- LVM is on a disk of the dump, mounted or not.

For a data disk or a USB stick, the text adds what to do: `unmount PATH and
take its line out of fstab, or leave its disk out with --only-disk`. LVM or a
LUKS container on another disk than /boot's gets the second half of that.

**Another EFI partition.** Dump and load pass over one that no backup has, on
the ground that the boot stage fills it (`report.rs:2934`,
`load/unbacked.rs:2982`). On ostree it fills nothing, so it would come back
empty without a word. On /boot's disk that would also stop RakuOS's loader
updates: its `bootloader-update` writes to every EFI partition there and gives
up at one without an `EFI` directory. So RakuOS refuses. On another disk, the
text names `--only-disk` for the dump. Load's `--leave-out-disk` is no way out:
it works only for SteamOS and the systems whose backup is their own tree
(`Layout::leave_out_disks`), and stays so. Dump has warned by then. Other ostree
systems have the first gap too; that is separate work (section 12).

Load's existing refusals stay (`load/ostree.rs:368-464`), and so does dump's
refusal of bootc's composefs backend (`ostree.rs:47`). RakuOS 44 stays refused
by `check_supported`. `--new-uuids` and `--reformat` are refused already.

## 3. Gap 1: the root

**The rule.** Dump adds a `/` line when os-release says `ID=rakuos`, it is a
running ostree system (`ostree::detect`; not one opened by `bko-holt source
open`), fstab was read, and no fstab line is for `/`. The line says what is
mounted at /sysroot:

```json
{"spec": "UUID=…", "file": "/", "type": "btrfs", "options": "subvol=/@",
 "freq": 0, "passno": 0, "resolves_to": "vda3", "derived": "mounted at /sysroot"}
```

`backup_sources`, `physical_root` and load's mount stage then work as they are.
The line is always added. Whether its root is one we restore is M3's question.

**The boot entries must agree (M4).** The restored disk starts from
`boot.ostree.entries`, not from this boot, so `/proc/cmdline` isn't used. For
every entry with `ostree=`:

- `root=`, `rootflags=` and `ostree=` are each there exactly once;
- `root=` is `UUID=` with the line's UUID;
- `rootflags=` has `subvol=` with the line's subvolume. `@` and `/@` are the
  same (`bare`).

At least one such entry must lead to the booted deployment. That also catches a
/boot that is empty or couldn't be read. An entry that is there but couldn't be
read is refused by its name (`boot.rakuos.unread_entries`). `cmdline_json`
(`boot.rs:1146`) already splits kernel words; its splitter is used here too.

The entries also have `boot=UUID=`, with /boot's UUID. And
`/boot/grub2/custom.cfg` has a rescue entry and a "previous package layers"
entry for each deployment, with the same `root=` and `boot=` UUIDs. Load keeps
both UUIDs, so these words still match after a restore. M4 doesn't check them.

**Alternatives not taken:** calling the mount at /sysroot `/` in
`backup_sources` alone, or a separate field such as `boot.ostree.root`. Load's
mount stage and about ten other places read `storage.fstab`, so both need more
code there.

**Compression.** The installer mounts btrfs with `zstd:1`, and nothing records
that afterwards. Load handles it already: `btrfs_forces_zstd`
(`load/commands.rs`) sees `compress_zstd` in the superblock and no `compress`
option in fstab, and writes through `compress-force=zstd`. No content or
metadata differs. The derived line must not invent a `compress` option, or this
rule would stop working.

## 4. Gap 2: the EFI partition

This is the most serious gap. Today dump and load both say nothing, and a
restore in place would erase the only copy of the boot loader and report
success.

**Alternatives**

| | For | Against |
|---|---|---|
| **A. The user mounts it, then dumps** (chosen, choice 1) | The dump proves that the partition can be read and is the right one. An ordinary mount from there on. Solus works this way (`report.rs:1907`, `refusal`) | A step before every backup |
| B. Dump lists it, and the backup mounts it (as openKylin's `/backup`) | Dump itself needs no step | A backup made by hand needs the same step, only later, where forgetting it goes unnoticed. More code and guards |
| C. Rebuild it from the image's `/usr/lib/efi` | No step | Not a copy: the partition can be newer or older than the image and hold other files |
| D. A raw image of the partition | Exact | Load has no writer for it on Linux |

**The rule.** When a vfat is mounted at `/boot/efi` and no fstab line is for
that path, dump adds:

```json
{"spec": "UUID=ABCD-1234", "file": "/boot/efi", "type": "vfat",
 "options": "umask=0077", "freq": 0, "passno": 0, "resolves_to": "vda1",
 "derived": "mounted at /boot/efi"}
```

Load needs this line: on ostree it mounts only what fstab names
(`load/unlisted.rs`, header). `umask=0077` changes nothing on the disk, since
FAT stores no owner or mode. A `/boot/efi` line that the user added to fstab is
fine too. Dump also records, in a new `boot.rakuos`, the UUID that
`bootuuid.cfg` names, the setting section 6 describes, and any boot entry that
couldn't be read.

The installer makes the directory `/boot/efi` on the boot partition, so it is
there to mount on.

**M1's command must keep `ro`.** RakuOS's own loader update can run while the
partition is mounted for a backup. It asks for a writable mount of its own. With
ours read-only, that mount succeeds but is read-only too. The update's write
then fails, and it is tried again at the next start. (R1 tried the mount; the
failing write and the new try are from the update's source.) With ours writable,
the update could change the boot loader while the backup reads it.

**Guards against a backup made without it**

1. *Before anything is erased* (choice 2): with `--repo`, load lists
   `/boot/efi/EFI/fedora` in the snapshot, as it lists `/.bko-holt` for raw
   images (`load/rawlist.rs`), and refuses if no shim is there. This catches a
   dump used again for a later backup, after the partition was unmounted.
   Without `--repo`, or where `rawlist.rs` can't ask for the password, a note
   says that it wasn't looked for. If the source is gone and this is the only
   backup, its files can still be restored, and the text says how: load without
   `--repo` as far as `--through mount`, the snapshot restored by hand, an `EFI`
   directory from another backup of this system, then `--only boot`.
2. *After the restore:* `check_script` (`load/ostree.rs:46`), which the boot
   stage runs already, also fails on RakuOS when the restored `EFI/fedora` has
   no shim. It says to copy the `EFI` directory from another backup onto DEVICE
   and to run the boot stage again.

**A known difference.** The directory `/boot/efi` is visible on RakuOS, because
nothing is mounted on it. A backup taken with the partition mounted doesn't see
it, and load makes it with `mkdir -p`. So its modification time is the
restore's. Its owner and mode should match (root, 0755). This is so on every
system with a `/boot/efi`, but only here can it be seen. The user is asked to
accept it with the comparison (R7).

## 5. Gap 3: LUKS with a passphrase

**What the installer makes:** a LUKS2 container with cryptsetup's defaults, and
`rd.luks.name=UUID=root rd.luks.options=UUID=discard` in every boot entry. There
is no crypttab at all, in the deployment's `/etc` or the physical root's. The image's own generic initramfs opens the container by those
words, so it doesn't need to be made again.

**Why it can work:** load makes the container again with the same UUID, cipher,
key size and persistent flags, so the words still match. With no crypttab line,
load already asks for a passphrase (`load/commands.rs:6333-6400`). The new
container has a new key inside and one passphrase; `lost_keyslot_notes` says so
if the source had more.

**A TPM install has the same kernel words**, and no crypttab either: the
installer tries to write one into the physical root's `/etc`, which doesn't
exist, and only warns. The one sure sign is the token in the LUKS2 header. The
installer makes one TPM key, bound to PCR 7. A user can add one later with
RakuOS's `reenroll-tpm2`, so the header is read at every dump
(`probe/luks.rs:198`).

`reenroll-tpm2` also sets the header's `allow-discards` flag, and removing the
TPM's key leaves that flag. It does no harm: load gives the new container the
same flag (`cryptsetup open --persistent --allow-discards`, seen in R4's plan).

**The change** in `ostree_problems` (`load/ostree.rs:421`):

- openKylin: as now.
- RakuOS: the crypttab checks, shared with openKylin (`crypttab_problems`), M5
  and M6. All of them are in `refusals`, so dump warns of them too. A crypttab
  line is refused if it has a key file (`/dev/urandom` is one) or a token
  option, or names its device by a path. To each, RakuOS's text adds `Take its
  line out of /etc/crypttab, then dump and back up again`. The token check in
  `ostree_luks_problems`, its check for cryptsetup-initramfs and its note about
  initramfs-tools stay openKylin's; RakuOS gets its own note.
- Every other ostree system: still refused. Only the words change (section 7).

**M5's reasons.** The layout must have at most one container, the root's, and:

- it is LUKS version 2 (a LUKS1 header can hide a key that dump can't see);
- its `tokens` list was read and is empty. A header that couldn't be read
  (`json_error`, no list) is refused, and `--accept-luks-defaults` doesn't lift
  that;
- it has no recorded key file (`content.key_files`): the ostree boot stage adds
  no key slot for one.

For a `systemd-tpm2` token the text adds: `Check that a passphrase opens it
(cryptsetup open --test-passphrase --disable-external-tokens DEVICE), remove the
TPM's key (systemd-cryptenroll --wipe-slot=tpm2 DEVICE), then dump and back up
again`. Without `--disable-external-tokens` the TPM opens the disk by itself, and
the check passes with no passphrase asked for (seen in R4). The second command
removes every TPM key. For another token the text only names its type. `--keep-luks-header` doesn't change M5.

**M6 lists the good words, not the bad ones.** With a container, every entry
with `ostree=` has `rd.luks.name=UUID=root` with that UUID. Beside it, only
`rd.luks.options=UUID=discard` and `rd.luks.options=discard` are accepted. The
second is on every RakuOS install, encrypted or not, so it is no sign of
encryption. Any other word that begins with `rd.luks.` or `luks.` is refused.

## 6. Gap 4, and small things

- **`EFI/fedora`.** `installers_efi_dir` (`load/commands.rs:1344`) takes every
  supported `ID` for an installer's directory. RakuOS has none of its own, so
  `*id != "aurora"` becomes `!matches!(*id, "aurora" | "rakuos")`. Without
  this, the new row would change plans of *other* systems with a user-made
  `EFI/rakuos`.
- **fs-verity.** Dump reads only the older setting, `[ex-fsverity]`. ostree and
  bootc now use `[ex-integrity] fsverity`. On RakuOS dump records it in
  `boot.rakuos`, and M7 refuses any value but `no` and `maybe`. M7 also covers
  composefs `verity` and `signed`, in `prepare-root.conf` or as a boot entry's
  `ostree.prepare-root.composefs=`, and the older setting, so that dump says
  them too. A config that couldn't be read is refused, as an unread LUKS header
  is. RakuOS's image asks for none of these today.
- **Secure Boot.** RakuOS's key is in the computer's firmware, not on the disk.
  When the source had Secure Boot on, load adds a note, as for Solus: `RakuOS:
  on another computer with Secure Boot on, RakuOS's key must be enrolled again
  before it starts`.
- **Package layers.** Plain files, symlinks and hard links under
  `/var/lib/rakuos/layers`, so no code. They need a test of their own: without
  them the system still starts, only without the user's packages.

## 7. What changes for other systems

| System | Change |
|---|---|
| Any supported system that isn't RakuOS | None in dumps. No golden plan may change |
| Fedora's atomic desktops, Bazzite, Aurora with LUKS | Still refused. The text's start stays, and it adds "or RakuOS, whose passphrase installs are restored" |
| Fedora CoreOS, and Fedora, Bazzite or Aurora installed by `bootc install` | None: still refused, with the same text |
| openKylin | None |

The derived lines reach RakuOS only. They would suit any `bootc install`, but
opening them would accept systems that nobody has looked at. One function holds
the condition.

## 8. The pieces

RakuOS's own code goes in a new file, `rakuos.rs`: `derive` (the two lines),
`read` (`boot.rakuos`), and `refusals`. Line counts are estimates: code +
tests.

| | What | Files | Lines | Done when |
|---|---|---|---|---|
| **R1** | The test guest's builder, and the facts | new `testvm/make-rakuos.sh`, `testvm/rakuos/install.sh`; `testvm/test2/classes.json` | 450 | Both guests start; every row of section 10 has an answer in this file |
| **R2** | Dump: the row, the derived lines, M1 to M7 | `rakuos.rs`, `osrel.rs`, `report.rs`, `lib.rs`, `holt/README.md`; `mondo/tests/matrix.tsv` and `mondo/src/layout/refuse.rs` (refused, as Bazzite) | 280 + 350 | Each reason in section 2 has a test; `ID=fedora` with the same files gets no line; no other scenario's dump changes |
| **R3** | Load: `refusals`, LUKS, the two guards, `EFI/fedora`, notes | `load/ostree.rs`, `load/rawlist.rs`, `load/commands.rs` | 220 + 300 | `check_script` run on real directories with and without the shim; a snapshot listing with and without it, for restic and rustic; openKylin's tests unchanged; every golden plan byte-identical |
| **R4** | Real dumps, then scenarios from them | new `scenarios/rakuos.rs`; `scenarios.rs` | 450 | The branch's bko-holt dumps both guests and plans each onto a blank disk. The scenarios assert device, UUID and subvolume written by hand from R1's `lsblk`, `blkid` and `findmnt` |
| **R5** | Adversarial review of R2 to R4, and fixes | | | The full suite, once; no open finding |
| **R6** | The harness | `testvm/vm-mount`, `testvm/holttest1d/ht1.sh`, `testvm/test2/tests/test_rakuos_*.py`, in `# t2-only: rakuos` blocks | 180 + 130 | Section 9; `t2 self-test` is green |
| **Stop** | **Ask the user before any restore test** | | | The user says go |
| **R7** | HoltTest on both guests | this file | | fsmeta and judge PASS, and the user approves the comparison |
| **Stop** | **Ask which laptop, its disk's serial, and leave to erase it** | | | The user confirms all three |
| **R8** | BackShot1: harness and laptop | `testvm/realworld/backshot1/bs1-common`, `bs1-backup`, `bs1-ostree`; `docs/design/bs1-all.md`, `rows.json` | 150 + 80 | PASS on that laptop; row and memory note written |

R2 and R3 can start from RakuOS's source while the ISO downloads. R4 can't.

**R2 to R4's tests include:** `@` and `/@`; an entry with another root, with
none, and with `root=` twice; no entries at all; no EFI partition, two on one
disk, one on a second disk (and the same with `--only-disk`, which dumps, and
`--leave-out-disk`, which load refuses); each reason of M2; ext4 root;
Anaconda's fstab, through dump and plan; a `/var/home` line; a data disk mounted
by hand; a TPM token, two tokens, an unread header, LUKS1; each refused LUKS
word.

## 9. Installing and testing in QEMU

**The install.** RakuOS's installer has a command that takes a JSON recipe and
asks nothing: `/usr/libexec/rakuos/rakuos-bootc-installer RECIPE`. The image
comes from the ISO, so no network should be needed.

1. Check the ISO: 6,775,093,248 bytes and the published MD5 (rakuos.md). Record
   our own SHA-256 in the builder. An MD5 from the download site shows only that
   the copy is whole, not who made it.
2. Boot the ISO by UEFI, Secure Boot off. Give the live system a one-time unit
   by systemd credentials, as `testvm/make-steamos.sh` does; the unit runs
   `install.sh` from a small extra disk. If the live system ignores
   credentials, use `guest-exec` of the QEMU guest agent, then `-kernel` with
   the ISO's own kernel and words.
3. The recipe: btrfs with subvolumes, GRUB, hostname, one user, encryption
   `none` or `luks-passphrase`, and the image and digest from the ISO's
   `install-payload.json`. Name the file system: the command's own default is
   XFS.
4. Before the first boot, add to the installed system: an SSH key, a serial
   console, and a mask on `rakuos-updater.timer`, so that an update can't change
   the guest during a test.
5. Keep the firmware variables. They hold the "RakuOS" entry.
6. Start it, install one small package with `rum`, then another, so that the
   layers have an older generation. Both come from RakuOS's servers (choice 5).
   Wait until `/var/lib/rakuos/layers-boot-check` is gone before switching off:
   with that file in the copy, the initramfs could go back to the older layers,
   which would look like a fault of the restore.
7. Make a second deployment: ht1.sh needs exactly two. `ostree admin deploy` of
   the same commit, with one extra kernel word, is enough: the package layers
   follow. No `bootc switch` is needed.
8. Before each dump or copy, wait until RakuOS's jobs that write /boot or the
   EFI partition have finished, and record it: `rakuos-os-entries` (2 minutes
   after the start), `rakuos-kernel-select-sync`, `rakuos-rescue-entries`,
   `rakuos-bootloader-update`. They aren't masked, so the guest stays a normal
   RakuOS.

**The guests:** `rakuos45-luks`, then `rakuos45`. Typed passphrases go first.
They are private: ht1.sh reads them by `HT_GUEST_DIR`, `HT_HOLT` and
`HT_NO_T2_ROW=1`, as in lmde.md. Nothing is registered or published.

- They are built on Cinqcent, because the ISO is there. Tests run where
  `testvm/pick-host` says, with a copy of the guest's disk (10 to 14 GiB), from
  `~/backotter-work/rakuos-wt`, under `cmp-run.sh --reserve`, with a `WEAR_TAG`.
- Room, estimated: 15 to 20 GiB of RAM disk a test, or `HT_RAM=0` on disk.

**Checks that need no restore (R1 to R6)**

- The first dump of each guest stops with M1. The command it prints is run as
  printed, and the next dump works. Its sources are exactly `/`, `/boot` and
  `/boot/efi`.
- Plan each dump onto a blank disk. Nothing is written.
- Add a token to a copy of the LUKS guest (`systemd-cryptenroll` with a software
  TPM), twice. Dump and load give M5. The command M5 prints removes both, and
  the passphrase still opens the disk.

**What the harness needs (R6)**

- **vm-mount** finds the root without a `/` line, but doesn't mount the EFI
  partition. It gets a block like Solus's (`testvm/vm-mount:1951`), at
  `/boot/efi`.
- **ht1.sh**:
  - mounts the EFI partition in the guest by M1's command before each dump, as
    `solus_mount_boot` does;
  - remounts /boot writable, in a private mount namespace, for the rollback
    test: RakuOS mounts /boot read-only;
  - records the package layers on the source and the restored disk, for both
    deployments, and requires them equal: the overlay on `/usr` with its lower
    directories, the layers' generations, `rpm -qa`, and one layered program
    run.

**HoltTest (R7, after the user's go).** Compare the disks with fsmeta and judge
*before* the restored disk first starts, since RakuOS rewrites some files in
/boot at start. Then start both deployments. Expected differences: the time of
the directory `/boot/efi` (section 4), and for LUKS the header (new key, one
passphrase). Nothing else.

**BackShot1 (R8).** bs1-common mounts the EFI partition before the dump, as
`mount_cbm_esp` does for Solus. `bs1-ostree` expects rpm-ostree and getenforce,
which RakuOS lacks.

## 10. Assumptions to check on the real install

RakuOS's source already answers some of these; they are marked "source says"
and only need confirming. "If not" says what the answer would change.

| | Assumed | How to check | If not |
|---|---|---|---|
| A1 | fstab has one line, for `/boot`, by UUID, type `auto`, `ro` (source says) | `cat /etc/fstab` | Sections 3 and 4 |
| A2 | `root=UUID=`, `rootflags=subvol=/@` (or `@`) and `ostree=` once in every entry, alike. Also after a second deployment, and after `kernel-select` | `/boot/loader/entries/*.conf` | M4 |
| A3 | `/boot/efi` is an empty directory on /boot, root's, 0755 (source says), and M1's command works as printed | `ls -la /boot/efi`; run it | M1, and the known difference in section 4 |
| A4 | Nothing mounts the EFI partition, and no automount waits for it at `/efi` or `/boot` | `findmnt -A`; `systemctl list-units --all '*.automount'` | Section 4 |
| A5 | `EFI/fedora` has a shim, and `bootuuid.cfg` names /boot's file system UUID | `ls`, `cat`, `blkid` | M2's last two reasons |
| A6 | A passphrase install: LUKS2, one key slot, an empty token list, no crypttab, mapper name `root`, only the words M6 accepts | `cryptsetup luksDump`; `ls /etc/crypttab`; `lsblk`; the entries | Section 5 |
| A7 | Dump lists no source for the layers, `/usr`, `/nix` or `/snap`: they are overlays, or directories of the root mounted again. No erofs warning | Dump with a package installed; read `backup_sources` and the warnings | `erofs_view` (`report.rs`) needs a rule, or M3 would refuse every install |
| A8 | The initramfs is generic (source says), and systemd opens the disk by `rd.luks.name=` | `lsinitrd`; `journalctl -b -u 'systemd-cryptsetup@*'` | LUKS might need more than the same UUID |
| A9 | No fs-verity: neither setting in the repository's config, none on objects or layer files | `/sysroot/ostree/repo/config`; `fsverity measure` on samples | M7 would refuse every install: **stop** |
| A10 | The root's superblock has `compress_zstd` | The dump's btrfs features | The restore writes uncompressed: check that it fits |
| A11 | A TPM install has a `systemd-tpm2` token, probably two (source says), and `--wipe-slot=tpm2` removes both | An install or enrolment with a software TPM; `luksDump` | M5 would miss it: **stop** |
| A12 | os-release is the study's text, with no `OSTREE_VERSION` | `cat /etc/os-release` | The row and its test |
| A13 | The live system reads systemd credentials | The first install | The other ways in step 2 |
| A14 | The passphrase prompt reaches the serial console | The first start of the LUKS guest | `plymouth.enable=0`, or typing through QEMU's monitor |
| A15 | The dump records `@home` and `@snapshots`, which are never mounted, with `has_files: false`. So a restore in place needs no `--accept-empty` | The dump's `storage.btrfs`; an in-place plan | The text tells the user why it asks |

### What the install showed (R1, 2026-12-28)

`testvm/make-rakuos.sh` built `rakuos45-luks` and `rakuos45` on Cinqcent from
the ISO, with RakuOS's own installer. Each has two deployments and two packages
installed by `rum`. The evidence is each guest's `facts.txt`, from the `facts`
step; both guests gave the same answers. For A11 there was also one throwaway
install with the installer's `tpm2-luks-passphrase` and a software TPM.

**A9 and A11 hold, so nothing here stops the work.**

| | Answer | Found |
|---|---|---|
| A1 | Confirmed | `UUID=… /boot auto ro 0 0` is the only line, in both deployments' fstab |
| A2 | Confirmed | Both entries have `root=UUID=`, `rootflags=subvol=/@` and `ostree=` once each, and alike. `kernel-select set ac` swaps the kernel files and leaves the entries as they were (not started again afterwards). They also have `boot=UUID=` (/boot's), which the spec didn't name |
| A3 | Confirmed | Empty, root's, 0755. `mount -o ro,umask=0077 /dev/vda1 /boot/efi` works as printed. RakuOS's updater then gets a read-only mount too and can't write (its mount command was tried, not a real update) |
| A4 | Confirmed | The partition isn't mounted, no automount waits for it, and there is no `/efi`. Two of RakuOS's jobs mount it for a moment, each in its own mount namespace, so a dump doesn't see it: `os-entries` mounts each EFI partition read-only, 2 minutes after the start, to look for other systems; `bootloader-update` mounts it writable when there is a newer loader |
| A5 | Confirmed | `shim.efi`, `shimx64.efi` and `shimia32.efi`; `bootuuid.cfg` has the UUID that `blkid` gives for /boot |
| A6 | Confirmed | LUKS2, one key slot (argon2id), no token, no flags, no crypttab in either `/etc`, mapper `root`. The words are `rd.luks.name=UUID=root`, `rd.luks.options=UUID=discard` and `rd.luks.options=discard` |
| A7 | Confirmed (R4) | The sources are exactly `/` (from /sysroot, `/@`), `/boot` and `/boot/efi`. None is for `/usr`, `/nix`, `/snap` or the layers, and there is no erofs warning, or any other. The mounts: `/usr` and four `/run/rakuos/gens/.*` are overlays; `/nix` and `/var/lib/rakuos/layers` are directories of the root mounted again; nothing is on `/snap` |
| A8 | Confirmed | dracut was run with `--no-hostonly` and holds no crypttab. The journal shows `systemd-cryptsetup@root` opening the disk by its UUID |
| A9 | Confirmed | Neither setting is in the repository's config, and `prepare-root.conf` has `[composefs] enabled = yes`. No file has fs-verity: 0 of 221,188 objects, 2 deployment images and 223 layer files (`lsattr`; it does show `V` on a test file that has it). R4 looked at the layers' own images too, `layers/.NAME.N/usr.cfs`: 0 of 8 |
| A10 | Confirmed | `COMPRESS_ZSTD` is in the superblock (`btrfs inspect-internal dump-super`), and in both dumps' features (R4). The plans mount the new root with `compress-force=zstd` |
| A11 | Holds for what was tested: **one** token, not two | Tested: one install with `tpm2-luks-passphrase`, and tokens added by hand and by `reenroll-tpm2`, all with a software TPM. The install wrote one `systemd-tpm2` token (PCR 7) in key slot 1, beside the passphrase in slot 0; a second one for the same PCRs was refused. `--wipe-slot=tpm2` removed it, and also two tokens put there by hand; the passphrase still opened the disk. `reenroll-tpm2` replaces the token and sets `allow-discards`, which stays after the wipe. **Not tested:** the installer's other TPM type, `tpm2-luks`, and a real TPM chip. M5 looks for any token, so it should refuse those too |
| A12 | Confirmed | `ID=rakuos`, `VERSION_ID=45`, `VARIANT_ID=kde`, no `OSTREE_VERSION` |
| A13 | Confirmed | systemd 263 ran the unit from the SMBIOS credentials |
| A14 | Confirmed | `Please enter passphrase for disk root:` comes on the serial console, with Plymouth on, and the typed passphrase opens the disk |
| A15 | Confirmed (R4) | Both dumps record `@home` and `@snapshots` with `has_files: false`, and no warning says that they are mounted nowhere. Both in-place plans pass without `--accept-empty`; a note says that the two are made empty |

**Also seen, for the pieces that follow:**

- The EFI partition has the GPT attribute `LegacyBIOSBootable`, and the btrfs has
  `BLOCK_GROUP_TREE`. The comparison in R7 should cover both.
- `/boot/grub2/custom.cfg` holds a rescue entry and a "previous package layers"
  entry for each deployment, with the same UUIDs as the boot entries.
- A new deployment made by `ostree admin deploy` takes the package layers along,
  so no `bootc switch` was needed. Its own layer history starts empty.
- OVMF can't start the ISO as a CD-ROM (shim fails to read GRUB); as a USB stick
  it starts.

### What the dumps and plans showed (R4, 2026-12-28)

Copies of both guests, on throwaway overlays, with this branch's bko-holt.
Nothing was restored, and no target disk was written to.

- **Dump.** The first one stops with M1. Its command, run as printed, mounts the
  partition, and the next dump passes with no warning.
- **Plans.** Four, without `--commit`, from a rescue system: each guest onto a
  blank disk and in place. None is refused. Devices, UUIDs, PARTUUIDs, labels,
  the attribute `LegacyBIOSBootable`, `block-group-tree` and the subvolumes match
  the guests' `lsblk`, `blkid` and `findmnt`. Planned inside the running guest,
  the LUKS one is refused, because its `/dev/mapper/root` is in use there.
- **A TPM key** (software TPM, on the LUKS guest). Dump warns with M5, and load
  refuses with it. M5's first command asks for the passphrase and fails on a
  wrong one. Its second removes the token, and the next dump passes.
- **A user who isn't root** was told that the right EFI partition was the wrong
  one. M8 is the answer.

The scenarios in `scenarios/rakuos.rs` are built from these two systems.

## 11. Choices for the user

1. **Who mounts the EFI partition?** *Recommended:* the user, before the dump;
   dump stops and prints the command until it is mounted. The other way: dump
   lists the partition and the backup must mount it. That is more code, and a
   backup made by hand can still miss it.
2. **Should load look for the boot loader in the backup before it erases the
   disk?** *Recommended: yes*, about 100 lines and tests, RakuOS only. Without
   it, a backup that lacks the loader is found out only after the disk is
   written. The user's files would be back, but the disk wouldn't start, and in
   place the old loader would be gone.
3. **Restore only what automatic partitioning makes?** *Recommended: yes, in
   version 1.* This refuses, with a clear message:
   - an ext4 or XFS root (to accept it: a third test guest);
   - an extra file system, such as a separate `/var/home` or a data disk that
     isn't left out (openKylin's code for mount points that the physical root
     lacks could serve; it needs a test);
   - RakuOS installed with Anaconda before 2026-06-14 (its layout is probably
     Bazzite's, so it might work as it is; nobody could test it from today's
     ISO).
4. **What counts as the rehearsal?** The gate asks for a QEMU rehearsal of the
   bootstrap, and then a laptop run. *Recommended:* R1's install from the real
   ISO counts, and on the laptop the user installs from the ISO by hand, as for
   Mageia. The cost: each later laptop round needs a person at the installer. A
   script that installs from the rescue stick would first have to rebuild the
   live ISO's image store, which nobody has tried.
5. **May the test guest download from RakuOS's servers?** Two small packages by
   `rum`, and, only if step 7 needs it, one `bootc switch` of several GB. Only
   the ISO was approved so far. *Recommended: yes to both*, asked once, before
   R1.

**An approval that comes later, not now (R7).** The user looks at the comparison
of what the restore writes: the files of the EFI partition, btrfs files
compressed with zstd by load's present rule, the time of the directory
`/boot/efi`, and a new LUKS header with one passphrase.

## 12. Not in version 1

Besides what section 2 refuses: a switched-off RakuOS backed up from the rescue
stick (`source open`), and bko-backup, which refuses every ostree system. Its
setup dumps before it says so (`backup/src/setup/mod.rs`, `steps`), so on RakuOS
it first stops with M1, and refuses only once the EFI partition is mounted. Later
work: the derived lines for other `bootc install` systems.

**Separate work, on `main`, for the user to decide:**

- On every ostree system, an EFI partition that no backup has (Windows's on a
  second disk, say) comes back empty without a word. Bazzite, Kinoite and
  Aurora mount their own, so only a second one is affected.
- Dump reads only ostree's older fs-verity setting on the other ostree systems.
