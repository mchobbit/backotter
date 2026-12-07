# rolog: read-only mounts of unmounted journaling filesystems

bko-holt mounts, read-only, filesystems the running system doesn't mount:
ABRoot's init LV and other root (`abroot.rs`), SteamOS's other slot
(`steamos.rs`), and it tells a backup to do the same through
`storage.backup_sources` mount hints (those two and Ubuntu Core's roles,
`snapcore.rs`). Two rules hold for every such mount
(restore-fidelity-first): **the source is never written**, and **stale
state is never read silently**.

## The problem (before 35776dc6)

`abroot::ro_options` gave:

| type | options | after an unclean unmount |
|---|---|---|
| xfs | `ro` | the kernel replays the log **into the source disk** (on a write-blocked device the mount fails) |
| ext3/ext4 | `ro,noload` | no write, but the journal's changes are left out: stale files, said nowhere |
| btrfs | `ro,rescue=nologreplay` | no write, but fsync'd changes in the log tree are left out: stale |

Found in the Tiny Hat work (tinyhat.md, "What the dirty-log fix did"),
which built `holt/src/xfslog.rs` for offline XFS.

## What it does now

`holt/src/rolog.rs`, for xfs, ext3, ext4 and btrfs (other types: plain
`ro`, unchanged):

1. **Ask the log, read-only.** XFS: `xfs_logprint -t` (`xfslog::state`).
   ext3/ext4: `dumpe2fs -h`: dirty when the features have `needs_recovery`
   or `orphan_present`, or the first orphan inode isn't 0 (a mount, even
   `ro`, runs orphan cleanup). btrfs: `btrfs inspect-internal dump-super`:
   dirty when `log_root` isn't 0. A filesystem the kernel already has
   (`/sys/fs/xfs/KNAME`, `/sys/fs/ext4/KNAME`,
   `/sys/fs/btrfs/FSID/devices/KNAME`) is mounted as it is: a second mount
   takes the kernel's own and replays nothing.
2. **Clean:** mounted with the options that replay nothing
   (`clean_options`): XFS `ro,norecovery,nouuid`, ext `ro,noload`, btrfs
   `ro,rescue=nologreplay`, each with `nodev,nosuid,noexec`. `nouuid`: an
   A/B system's two XFS roots may share a UUID.
3. **Dirty, or not known:** a throwaway device-mapper snapshot of the device
   (`xfslog::snapshot`: copy-on-write in a sparse file under
   `/run/bko-holt`, unlinked at once, its loop device detached at once),
   mounted `ro` so the kernel replays the log into the snapshot; set to go
   with the mount (`dmsetup remove --deferred`), removed at once if the
   mount fails.
4. **No snapshot can take the replay:** not mounted, not read. That is: no
   `dmsetup`, `losetup` or `blockdev`, or no dm-snapshot; a btrfs over more
   than one device, or whose device count isn't known (dump-super gave
   nothing); an ext3/ext4 whose journal is on another device, or for which
   that isn't known (no `dumpe2fs` answer). A snapshot of the one device
   would let the replay write the other. dump says why in the section's
   `warnings` (`boot.abroot`, `boot.steamos`) with the code **`fs_log`**
   at the same index of `warning_codes` (both always present; the same
   text also goes to the dump's top-level warnings), and the item's `read`
   is false.

**Hidden helper `bko-holt ro-mount [-t TYPE] DEVICE DIR`** (not in the
usage; holt/README.md): a backup's mount, the same way, decided when it
mounts. TYPE: `blkid -p`'s unless given. Exit 0 mounted, 1 refused or
failed, 2 bad arguments or not Linux. `bko-holt xfs-mount` stays, for
Tiny Hat.

**Mount hints.** For these types `mount` keeps `device`, `fstype` and the
clean `options`, and gains `command: ["bko-holt", "ro-mount", DEVICE,
PATH]`: the log may be clean at the dump and dirty at the backup. The
command's last word is the mount point; a backup that mounts elsewhere puts
its own there. BackShot1's `mount_hints` (`testvm/realworld/backshot1/
bs1-common`) runs it as `$BIN/bko-holt ro-mount DEVICE $RO_MOUNTS$PATH`, and
stops on a command it can't run (not `bko-holt ...`).

## Tests

- **Unit** (`rolog.rs`): dumpe2fs and dump-super parsing, options by type,
  the kernel-has-it check, clean (no snapshot), dirty ext4/btrfs/xfs
  through a snapshot (order: create, loop detached, mount, deferred
  remove; the source never mounted; the COW file gone), a failed mount
  removes the snapshot, each no-snapshot refusal, the helper and its
  arguments. abroot.rs: hint commands, two `fs_log` refusals.
- **Scenarios:** `vanilla_dirty_future_root_replayed` (btrfs log tree),
  `vanilla_dirty_xfs_future_root` (never `-o ro` on the source),
  `vanilla_dirty_without_dm_is_not_read` (two `fs_log`),
  `steamos_other_slot_not_cleanly_unmounted` (rootfs-B replayed, var-B with
  an external journal refused); `vanilla_guest`, `steamos_fresh_install`
  and Ubuntu Core assert the hint commands. `test_bs1_abroot.py`
  `test_mount_hints_command`.
- **Golden plans:** unchanged.
- **Real kernel** (chopin, 7.2.12, crash images copied while mounted after
  a write and fsync): for xfs (`<DIRTY>`), ext4 (`needs_recovery`) and
  btrfs (`log_root` non-zero), the old options missed the new file (image
  unchanged); plain `ro` found it but changed the image's SHA-256;
  `ro-mount` found it with the SHA-256 unchanged and left no dm, loop or
  COW file after the umount. Clean images took the no-snapshot path. The
  btrfs origin mounted read-write afterwards with no fsid confusion.

## Not covered

- No guest round trip (Vanilla OS, SteamOS, Ubuntu Core) or hardware run.
- SteamOS's equal-fsid slots: a snapshot of one btrfs slot while the twin
  is mounted relies on the kernel's temp-fsid handling (as the old
  clean-path mount did); not tried.
- The external-journal, multi-device and unknown refusals: unit tests only.
- An XFS with an external log device: the mount fails (said), as before.

## Round-trip plan (approved 2026-12-07, every recommendation; waits for the user's go)

Goal: prove on real guests what the unit tests and crash images can't: a
live dump of a guest whose inactive root was **not** cleanly unmounted
reads its current state and leaves the source unwritten; the backup's
`ro-mount` hint does the same; the restore holds the last change; and
SteamOS's equal-fsid slots don't confuse the kernel at dump time.

What the existing harnesses exercise:

- **HoltTest1 (`ht1.sh`)** dumps the source **live** (`/root/bko-holt dump`,
  ht1.sh:2424), so it runs dump's own mounts (`rolog::with_ro_mount`), but
  backs up offline through `vm-mount`, which never reads the hints.
- **BackShot1 in QEMU (`bs1-qemu.py`)** runs the real `bs1-backup`, whose
  `mount_hints` runs the hint's `bko-holt ro-mount`. It is the only harness
  that exercises the hint command.
- **steamos3** has no HoltTest1 or Test2 entry yet (SteamOS P3/P4, scheduled
  Sun 2026-12-13 02:00). Load refuses equal fsids on the two rootfs (plan
  problem), so the equal-fsid case is **dump-only by design**: there is no
  restore to round-trip.
- **Ubuntu Core** mounts every role in run mode, so dump makes none of its
  own mounts there. Its hints matter only offline (`dump --disk` in the
  rescuer).

### Steps

| # | What | Where | Est. |
|---|---|---|---|
| R1 | **Dirty maker** `testvm/rolog/make-dirty GUEST TARGET...` (High subagent). Works on a `--keep` overlay, never the cached base. Boots the guest and mounts each TARGET read-write (vanilla3: the future root and `init`; steamos3: rootfs and var of the other slot, with the rootfs top level's `ro` property cleared for the write and set back after; uc24: `ubuntu-data`). Writes a marker `/bko-rolog-MARKER` holding a random token, then fsyncs it: an fsync, not a sync, so btrfs keeps it in the log tree and ext4 in the journal. Then `echo b > /proc/sysrq-trigger` (a reset with no unmount). Checks from the host on a read-only nbd attach that each target is dirty: `log_root` ≠ 0, `needs_recovery`, or `<DIRTY>`. Records each target's sha256. Unit-tested argument checks; one dry run per guest. | pick-host (vanilla3 needs a `holt_disk_mode` host: chopin or cinqcent) | 0.4 d |
| R2 | **vanilla3, HoltTest1 with a dirty future root (btrfs) and init LV (ext4).** `ht1.sh` on the R1 overlay. Extra checks (`HT_ROLOG=1`), on the source after its live dump: `boot.abroot.roots[*].read` and `init.read` are true, `warning_codes` is empty, both targets' sha256 are unchanged, and the logs are still dirty (dump wrote nothing). After the restore, the restored future root has the marker token, read in the guest after GRUB's other entry boots it (ht1 already boots both roots). Judge PASS as usual. | chopin or cinqcent, RAM reservation per ram-sizes.tsv | 0.5 d |
| R3 | **vanilla3, refusal on a real system.** On the same dirty overlay, a live dump with `dmsetup` hidden by a PATH shim. Expect two `fs_log` warnings, `read` false for both, nothing mounted, the sha256 unchanged, and the dump's exit status as for any warning. Five minutes; folded into R2's run as an extra dump before the real one. | same | 0.1 d |
| R4 | **vanilla3, BackShot1 rehearsal** (`bs1-qemu.py`) on a fresh dirty overlay, with a current `make-img.sh --test` image carrying this bko-holt. `bs1-backup`'s `mount_hints` runs `bko-holt ro-mount` for `/boot/init` and `/part-future`. Checks: its log says "replayed into a throwaway snapshot"; no dm, loop or COW file is left after `drop_tree`; the sha256 is unchanged; the restore and verify PASS; the marker is in the restored future root. | pick-host | 0.6 d |
| R5 | **steamos3, other slot not cleanly unmounted, dump only.** R1 on rootfs-B and var-B with A booted (or the reverse, whichever is the other slot), then a live dump. Expect `boot.steamos` to read the other slot, no `fs_log`, the sha256 unchanged, and the logs still dirty. The other slot's round trip folds into **SteamOS P4** (its HoltTest1 round trip) as a second source variant, `steamos3+dirty-other`, run after P4's plain cell passes: the marker must be in the restored other slot when that slot is booted (`holo-reboot --reboot-other`). | pick-host | 0.3 d (+0.3 d in P4) |
| R6 | **steamos3, equal fsids, dump only.** On an overlay, set rootfs-B's fsid to rootfs-A's offline (`btrfstune -M A_FSID` on B, which keeps B's metadata), then boot A. GRUB's `search --fs-uuid` may now find two devices, so first confirm that `/` is rootfs-A, and boot A by its PARTUUID if not. Three dumps: (a) B clean, the direct `rescue=nologreplay` mount while A is mounted; (b) B dirty (R1), the snapshot path; (c) A's own `/sys/fs/btrfs` listing before and after, `btrfs filesystem show`, then a write and fsync to A and a clean reboot. Expect the kernel to give B, or B's snapshot, a temporary fsid (single device; kernel 6.7 or later: 3.8.14's neptune 6.16 qualifies), B to be read, no fsid confusion on A, and B's sha256 unchanged. Then `load --plan` on the dump must give the "equal fsids" plan problem, which confirms that no restore is possible. | pick-host | 0.4 d |
| R7 | **uc24, offline.** R1 on `ubuntu-data` (ext4), reset, then in the rescuer: `dump --disk`, after which each hint's `bko-holt ro-mount` must show the marker, leave the sha256 unchanged and leave no dm left over. uc24-fde gets the same check after its LUKS open (the hint's device is the mapper). | pick-host | 0.3 d |
| R8 | **Regression:** HoltTest2 `vanilla3`, `uc24` and `uc24-fde` plain cells via `t2`, all PASS, and the golden plans unchanged. | t2 | 0.3 d |
| R9 | Record "What the round trip found" here and in memory; fix any bug found (a fixer per bug, then retest only what it touched); commit and push on your word. | n/a | 0.2 d |

Total about 3.1 d of agent time (R1 first; R2+R3, R4, R6, R7 then
independent; R5's P4 part waits for P4).

### Decisions for the user

1. **SteamOS round trip:** fold the dirty other slot into P4 (recommended:
   P4 builds steamos3's HoltTest1 cell anyway), or build a separate harness
   now.
2. **When:** start now, before the Sunday 2026-12-13 tasks (recommended: R1-R4
   and R6-R8 don't touch SteamOS P3/P4's files), or after them.
3. **R4 (BackShot1 rehearsal):** include it (recommended: it is the only
   test of the hint command), or skip it.
4. **Effort:** the harness code (R1, the ht1 checks) by High subagents, the
   runs at Medium, as usual.
