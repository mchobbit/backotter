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
