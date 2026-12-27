# Filesystems mounted at backup time but not in fstab

Branch `fix/nonfstab-mounts`, from origin/main 19814742. The user asked for
the fix ("Yes, fix it", 2026-12-16). **The restore-output change is approved by the user, 2026-12-16** ("Approve,
rerun A100"), including the gpt-auto ESP case and the two-paths rule.

## The bug

Found on the A100 (BackShot1 run `neon-24.04-20261215-203231`, 2026-12-15;
docs/design/sparky.md on `fix/grub-own-dir`, "On the A100"). KDE neon had
Debian's root, p3, mounted by hand at `/mnt/debian`, not in fstab. The backup
covered it. load recreated p3 with its UUID but mounted only fstab's
filesystems. So p3's files went into neon's own `/mnt/debian` directory, p3
came back empty, and nothing said so. Debian's GRUB then found p3 empty and
stopped at `grub>`. The old bko-holt plans the same: the bug predates the
GRUB work.

## The fix

`holt/src/load/unlisted.rs`, called from `load/commands.rs`.

- **What gets mounted.** A backup source the running system had mounted, at
  a path no fstab line names, on a device the format stage makes a
  filesystem on, is mounted at that path under `/mnt/bko-target`. This
  happens read-write, parents first, together with the fstab mounts. The
  close stage's recursive umount takes it off.
- **The restored fstab is not changed.**
- **What is left alone:** the backup drive, network and memory filesystems,
  unmapped disks, ZFS, raw images, and systems whose own module builds the
  tree.
- **Options.** Only those that decide how files are stored or what the
  mount needs are kept:
  - FAT: the name and charset options, `uid=`, `gid=`, the masks,
    `allow_utime=`, `quiet` and `showexec`;
  - XFS: `nouuid` and `logdev=`;
  - f2fs: compression;
  - btrfs: `subvol=`, compression and `nodatacow` (dropped, with a note,
    where load forces zstd).
- **Notes in place of silence:** a bind mount of a directory, an unsafe
  path, a btrfs subvolume the dump doesn't list, and a device load writes
  but makes no filesystem on (NTFS, exFAT).
- **A filesystem mounted at two paths** is restored at the first (fstab's,
  else the first by path). The second path is left out with a `!PATH/**`
  glob, and a note says so. (Since 2026-12-25 also where something was mounted
  below the second, as with `mount --rbind / /mnt/r`: that is let through again.
  That is asked of every directory that a mount is on, at any place: whether the
  backup has it, as the second shows it, somewhere that the restore reads
  (`Landing::only_at`).  A directory that the dump saw to be empty needs none
  (`storage.only_seen_at`, holt-json.md).  Where that isn't sure, or an older dump
  can't tell, both go back, the second's into the filesystem below, and the note names
  the places in doubt.  What was in /tmp, /var/tmp, /run
  and the like under a tmpfs stays out all the same, and so does whatever only the
  second shows where nothing was mounted below that, as before: the note names those
  places.)
- **Files under a mount that the restore doesn't make** are not taken from where
  another view of the btrfs, as a mounted top level is, has them: a hard link from
  there to a file elsewhere would end the restore. Under a drive that the dump leaves
  out, a bind or a share, a backup made by bko-backup has them in their own place, and
  they come back from there; one made by hand may have what was mounted there instead.
  Under a second mount of a subvolume they don't come back. A WARNING says where the
  backup has them, and the command that puts them back after the restore
  (`under_notes`, since 2026-12-26). It comes only if another view shows the directory,
  and not if the dump saw it empty (`storage.only_seen_at`, which has that only if
  something was mounted twice). Nothing is said of a disk's own /run: every system has
  a memory filesystem there, which no dump lists. The dump warns itself of files under
  a second mount of a btrfs subvolume, with how many there are: it looks under the
  mount in a private, read-only clone of the one below (`ovlorigin::view_beneath`,
  Linux 5.12), for 5 seconds in all. It is silent where fstab has both that mount and
  another that shows the files, as the top level does: load mounts both, and the files
  come back by themselves. It warns where one of the two was mounted by hand, though
  load may put them back all the same if that is the one that shows them.
- **A btrfs subvolume's name** may have a space, a tab or a backslash, which the
  kernel writes as `\040`, `\011` and `\134`, or a comma (`\054` on newer kernels).
  The dump keeps the kernel's spelling in `subvol` and `super_options`, and
  `covered::bare` decodes it. Dumps from before 2026-12-25 took such a subvolume for
  a directory of another mount that shows it: `unlisted::as_read` finds where their
  backups have its files.  Their list of the subvolumes has any white space in a name
  as one space: `layout::names_of_the_mounts` takes the name from the mounts, by the
  subvolume's ID, or where only one can be meant; else load refuses the layout.  It
  refuses one with a newline in its name too (`dump` warns of it): a list of
  files to restore has one on each line, and `btrfs subvolume list` doesn't tell where
  such a name ends.  Both only for a subvolume at / or that a line of fstab mounts: one
  mounted by hand alone isn't mounted for the restore, and a note says where its files go.
- **btrfs subvolumes** mounted by hand join the shared-snapshot plan.
- **An unmounted fstab line of the same filesystem** is handled: the files are
  restored where the backup has them, and the filesystem isn't mounted at the
  line's place (`noauto` lines; since 2026-12-24 the others too:
  docs/design/layload.md).
- **Systems that changed (no golden plan changed):**
  - The gpt-auto ESP case (`scenarios::espcopies`): an ESP at `/efi` with
    no fstab line is now mounted for the restore. Before, it came back
    empty and its files went into the root's `/efi`. `espdir.rs` had
    marked that case as needing the user's approval.

Commits: a077652e (the fix), 80ac13aa (first review's 8 findings), 0f1ec0ec
(second review's 4 findings), 9c647283 (the test guest and its check). The
full holt suite passed after each: 1924 passed, then 1829 lib tests passed,
with 0 failed.

## The comparison (cinqcent, 2026-12-16)

The guest is `ubuntu24-unlisted`, from `testvm/make-unlisted-mount.sh`:
`ubuntu24-uefi` plus an ext4 partition (25 entries: modes, owners, ACLs,
xattrs, links, a sparse file) mounted at `/mnt/data`, and a FAT32 one (6
entries) mounted at `/media/data` with `fmask=0133,dmask=0022`. Each is
mounted by a systemd `.mount` unit, and neither is in fstab as the running
system sees it. HoltTest1 backs up offline through `vm-mount`, which reads
only fstab. So the on-disk fstab names both, and a boot service hides those
lines from the running system (and so from the dump). The dump sees them as
the A100's was. The check is `testvm/holttest1d/check-unlisted-mount.sh`.

OLD is bko-holt from 19814742, NEW from 0f1ec0ec. HoltTest1 ran with
`HT_RAM=0 HT_CLEAN=0`.

| | OLD | NEW |
|---|---|---|
| load stages, boot, health | PASS | PASS |
| fsmeta/judge fs | **FAIL: 35 differences** (all 31 files of both filesystems missing, roots' times) | **0 differences** (302 from the boot stage, as always) |
| dump judge | 0 of 679 | 0 of 679 |
| check-unlisted-mount | **FAIL (4)**: each filesystem empty, its files in the root's directory | **PASS (8)**: every file on its own filesystem, the root's directories empty |
| HoltTest1 RESULT | FAIL (1) | PASS |

Records: `cinqcent:/bkoscratch/holttest1d/nfm-{old,new}/ubuntu24-unlisted/`
(report.txt, logs/fsjudge.txt, logs/judge.txt; disks kept),
`cinqcent:/bkoscratch/nfm-wt/check-{old,new}.txt`.

## Open

- NTFS, exFAT, raw images and `esp_image` ESPs mounted by hand: their files
  still go into the filesystem below, now with a note. Leaving them out of
  the restore would be a further restore-output change.
- BackShot1's verify compares the trees as the restored system's own mounts
  show them, and nothing mounts a by-hand mount after a restore. So a by-hand
  mount's files show as "missing" until it is mounted as on the source (see
  the A100 rerun below). Verify could mount, read-only, what the baseline had
  mounted on the internal disk.
- On merge: add the two test scripts to classes.json `unmapped_ignore` (as
  55c44d23 did for make-foreign-fallback.sh). Optionally add `load/unlisted.rs`
  to `holt.plan_visible`.

## On the A100: BackShot1 rerun (2026-12-16)

At the user's request ("Approve, rerun A100"), the same neon backup
(`neon-24.04-20261215-203231`, Debian's p3 mounted by hand at `/mnt/debian`,
Debian's entry first) was restored again. This used bko-holt 55fd003004e6,
built from this branch, which already has the GRUB directory fix (main had
merged `fix/grub-own-dir`).

- **Plan.** It formats p3 with its UUID, then
  `mount -t ext4 -o defaults /dev/nvme0n1p3 /mnt/bko-target/mnt/debian`,
  with the note. GRUB goes into `EFI/neon`, and Debian's entry stays first.
- **Restore.** phase2 PASS. p3 holds `/boot/grub/grub.cfg` again, and neon's
  own `/mnt/debian` is empty.
- **Boot.** The machine came up by itself through Debian's entry
  (`BootCurrent` 002D): Debian's GRUB, then p3's `grub.cfg`, then neon. The
  run before this fix stopped at `grub>` here.
- **verify.** The first verify FAILED on 4 "missing" files: p3's `boot`,
  `boot/grub`, `boot/grub/grub.cfg` and `lost+found` under `mnt/debian`. On
  the restored system nothing mounts p3, as nothing did on the source until
  it was mounted by hand. After the same by-hand mount (`mount -o ro
  /dev/nvme0n1p3 /mnt/debian`), verify PASSED with 0 unexpected differences
  (238k files compared).

Records: `bigfoot:~/backotter-work/nfm-a100/` (plan, phase2, after-restore,
verify, verify2, restored-boot).
