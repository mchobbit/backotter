# One rule for what no backup has (built 2026-12-28, but for one list)

Decided by the user on 2026-12-28. Measured on the 118 recorded machines in
`holt/tests/corpus`. Earlier decisions stay (`testvm/list-decisions`).

**What is built.** The rule holds for every kind of device that bko-holt knows (section
1), ZFS pools included (`load/zfslost.rs`). The one list of section 2 (step 1) isn't
built. The places that find candidates are 26 functions, 835 lines in four files, and
they need seven pieces of the plan's own state. So "it reads only the layout" is wrong,
and moving them would be bigger and riskier than planned. Steps 2 to 5 are built on the
code as it was. The guard is a table of tests (`not_in_backup/every_kind.rs`), with a row
for each kind that says "refused", "stopped by another problem", "exempt: why" or "known
gap". It fails for a kind without a row, as far as it can see one:
- a type of content: each that is written as a word in a prober (`kind: "..."`) and ext's
  four;
- a device-mapper target: each that `report.rs` writes as a word;
- a list in the dump's `storage`: each that one sample dump or a recorded machine has, or
  that `report.rs` and the other systems' files give `storage` by a literal name.

A kind or list that is written in another way isn't seen. For a list, the row only says
what it is for: it proves nothing of a restore. And there is one place for each kind (a
partition of a data disk on an ordinary system), not each combination.

**Known gaps:**
- (also in the table) an unmounted RedoxFS, where the rescue system has `redoxfs-mkfs`;
- a boot environment of the stick's own pool that the stick couldn't mount, as the root has
  no `/run`, or has a `/run/bko-be` of its own: the dump lists it as a source all the same.
  Only the stick's list of what isn't in the backup says so, when it is made;
- an unmounted NTFS or exFAT in FreeBSD's GELI: only a note;
- a pool in a GELI that was resized after the dump, on a disk with no serial (or WWID) at
  all, as QEMU's virtio disks often are: nothing says that it is the dump's disk, and its
  size is another, so it isn't asked about.

## 1. The rule

A restore onto a disk that holds something **right now** which the dump lists and the
backup lacks is refused, until `--accept-empty` names it or `--leave-out-disk` leaves
its disk out. Onto a blank or other disk, a note. A volume group that `--leave-out-vg`
leaves out is no exception: its disk is wiped, so `--accept-empty` with the device that the
group is on is asked for too.

| Not refused | How the code knows |
|---|---|
| In the backup | `backup_sources`, else the mounts (older dumps); a raw volume or raw partition, and a group or pool wholly in those (`in_raw_volumes`, `pool_in_raw_volumes`) |
| Left out on purpose | mounted on an ordinary system, yet no source (`not_backed_up`); bko-backup's `left_out` has its own question |
| Snapshots | LVM and btrfs: as today (`is_snapshot`). ZFS: the dump doesn't list them |
| A ZFS clone with nothing of its own | `origin` is set and `used` is at most 1 MiB: it is a snapshot in all but name. A note names it |
| Swap | content `swap`, `swaps`, crypttab's `swap`; for a ZFS volume also `storage.swaps` or a swap line of fstab or vfstab that names `/dev/zvol/[dsk/]NAME` (FreeBSD: also with `.eli`) |
| illumos' crash dump volume | illumos and the name `POOL/dump`. The dump has no `dumpadm` record, so the name is all there is |
| Known to be empty, or as good as | ZFS dataset: `objects` at most 2, its top directory and one of ZFS's own (FreeBSD's and MidnightBSD's dumps), with `referenced` at most 1 MiB: no note either, unless its snapshots hold more than 1 MiB. The dump doesn't list those, so that is worked out from `used`, less the dataset's own data, what is below it and what a `reservation` or `refreservation` keeps, and not for a pool's own dataset, whose `used` has ZFS's own data. It only makes a note, never a refusal. Else `referenced` at most 256 KiB (empty ones on the recorded machines have 24 to 196 KiB). A note names it, as it may hold a few small files: see 6. btrfs subvolume: `has_files` false. Never a ZFS volume: see 3 |
| Made again by the restore | ESPs left to the boot stage. Ubuntu's `rpool/keystore`, if the dump had it open: load makes the volume, its LUKS and its ext4 again, and `keystores()` writes the pool's new key into it (checked in the code) |
| A stale md member | `array_runs` |
| Nothing recognised on it, and no name for it | `content` null (BIOS boot, Microsoft reserved, a vendor's partition): not known to hold anything, so a note at most. With a name (`unrecognised`: BitLocker, ReiserFS) it is refused: section 4. Beside an own tree it is refused without a name too, as before |
| SteamOS | `steamos.rs`: its warning only |

**Outside the rule**, as they hold for blank targets too: `lv_unread`,
`raw_image_missing`, `fs_unrecognised`, `zfs_not_imported`, `disk_not_in_backup`,
`boot_area_missing`, and the btrfs seed question.

## 2. One list, one look (not built)

**The list:** `lost::all(layout) -> Vec<Lost>`, in a new `load/lost.rs`. It reads only
the layout, so it is the same whatever stages run. It goes once over all disks,
partitions, md arrays and their partitions, device-mapper devices, and the datasets and
volumes of imported pools. Each gets exactly one answer: `InBackup`, `Exempt(why)`,
`OtherRule(code)` or `Lost`. `Lost` is today's `Unbacked` (`dev`, `mount`, `lack`,
`why`, `copy`, `then`, `way`, `accepted`) and:
- `names`: all that `--accept-empty` takes for it (`names_of`);
- `holds`: a filesystem, a closed container, unknown content (apart.rs's `Holds`), an
  array's partitions, or a pool's datasets.

**The look:** `held_of`, for every `Lost`. It goes down to the partitions the thing is
on (`under`) and asks `as_dumped` whether a target has them now. As today: the source's
own, `undated` (perhaps an earlier restore's), `unread`, or not there; and only on
targets that this run wipes and didn't write itself (`wiped`).

| Goes | Why |
|---|---|
| `accepts_unbacked`, `accepts_beside` | become "is it in a `Lost`'s `names`?"; the pool and seed answers stay beside it |
| `on_a_tied_lv` (now `on_a_tied_disk`); the depth in `unmarked_within` | special cases that cause gaps: the first wants an LV, the second looks one layer down |
| `held_now` | becomes `held_of`'s arm for closed containers |
| the finding in `closed_problems`, `lost_md_partitions`, `lost_lv`, `unbacked`, `covered_notes`, `apart::all` | moves into the walk |

| Stays | Why |
|---|---|
| `as_dumped`, `same_container`, `may_hold_more` | the proof, one arm for each type |
| `apart::found` | unknown content has no UUID, so it is known by its place; `held_of` calls it already |
| `outside`, `other_disk_problems`, `kept_pools`, `left_out` | they ask about a disk before one is chosen |
| `stale_pool_problems` | its code and fields; the pool isn't the one restored |
| all texts, `as_one`, `or_leave_out` | tools and tests read them |

A closed container is one loss, and an open one counts by what is in it, so nothing is
refused twice.

## 3. ZFS

**Which pool.** Restoring destroys the pool and makes it again, so everything in it that
the backup lacks goes at once. A pool counts when a target that is wiped holds one of
its devices (`zfs_member` with the dump's pool GUID; a pool on LUKS, md or LVM by what
is under it). load gives the new pool the source's pool GUID (`zpool reguid -g`), but
can't keep the devices' GUIDs. So:
- only devices that hold the pool's data count: a cache, a spare or a log that is still
  there beside new data disks has none of it;
- one device with the dump's `vdev_guid`: it is the source's pool;
- none the same, or a dump without them: `undated`; so too in a LUKS container or md array
  that was made at another time, and in GELI, which has no ID (its size and cipher tell;
  on the dump's own disk, at the same place, the cipher alone, as `geli resize` changes the
  size. That is one with the same WWID, or the same serial and no other model: a virtio
  disk of bhyve has a serial and no model). Where disks have no identity, one alike on
  another source disk's target is asked about too, unless its metadata is that source
  disk's own and not the pool's.
  Refused too, as for LVM (user,
  2026-12-25): a restored server's new VM disks are in no backup either. (illumos can't
  set the pool GUID, so there an earlier restore's pool isn't found.)

**What is lost in it.** Each volume, and each dataset (another boot environment is one)
that is `mounted` "no" and no source, or that another mount hid, less the exemptions. Boot environments that the
backup reads (`zfs_be.rs`) are sources. A volume counts whole: one with only some of its
partitions in the backup is lost.

**Hidden on FreeBSD and illumos.** Their dumps don't record what covers what, but list the
mounts in the order that they were made. So a dataset is hidden if a later mount, of
something else, is at its place or above it (not a FreeBSD `unionfs`, which shows what is
under it). A `nullfs` hides too, but not one of the place itself; a jail's are below its dataset, so they
hide nothing. The dump's warning, the plan and the refusal use one test for this
(`other/freebsd.rs` `is_covered`), for partitions too. Not seen: a `lofs` mount on illumos, which the dump leaves out.

**Where it is on.** illumos names the whole disk, and the pool's label is on a slice: that
is looked at. If the dump doesn't say how to find a device of the pool, a pool that would
lose something is refused as `unread`, but not on a blank target, or on one that is known
to be another disk.

**One refusal for each pool**, whose text names everything given up, with sizes and
without a cut-off. `--accept-empty NAME` covers NAME and all below it, so `rpool`
answers for all, `rpool/data` for the VM disks, and `rpool/data/vm-100-disk-0` for one.
A device of the pool (`vda3`) also means all, as for `zfs_stale_pool`. What isn't
covered yet stays refused, by name. A name with a space can't be given: the name of what
it is in, the pool or a device answers for it. The problem's `names` has every device name
that does. If a device or an LV has the same name as a pool,
dataset or volume, the name answers for the device or LV alone; the pool's device does
for the pool.

**A volume that looks never written:** proxmox9's has `referenced` 57,344 bytes,
probably overhead. It stays refused, as approved: a VM's EFI settings or TPM state are
almost as small, so the number proves nothing. **Raw images:** only LVs are taken as
images today (`qubes::raw_volumes`), never ZFS volumes. If that comes, "in the backup"
covers it. **Snapshots of volumes** aren't in the dump, so the text says "with their
snapshots".

**Who made the layout.** The rescue stick and bko-backup both write `snapshot_root`. Only
the stick has pools under an `altroot` (`/mnt/bko-src`), and it makes no layout of a system
with ZFS without one. So one such pool makes the whole layout the stick's.
- **The stick** reads what the system mounts itself. All else is asked about, another boot
  environment's own datasets too. A pool that was imported there already, and so isn't
  under that root, isn't in its backup, mounted or not, but for what is one of the backup's
  sources (not its boot environments: the dump lists them as sources, but the stick mounts
  only those of the pools it opened). The problem has `beside` for such a pool, and the way
  is to export it first.
- **bko-backup** also reads an unmounted dataset with `canmount=on`, a path and its key. It
  makes no backup if it can't, unless that dataset is left out. Such a dataset has no entry
  in `backup_sources`, so it goes by these properties.
- **Its list** (`storage.left_out`) says what isn't in the backup, and that question covers
  each target that isn't blank (left_out.rs), so the pool's isn't asked for those too. The
  list is always written now, also when it is empty. An older bko-backup said nothing of a
  dataset of up to 1 MiB that it couldn't read: that is asked about here. Now its limit is
  256 KiB too.

bko-backup says of each such volume and unmounted dataset "not in the backup: a restore
makes it empty, and asks first if the disk isn't blank" (`coverage.rs`). No new check: it
would stop every Proxmox backup, and VM disks are for vzdump or Proxmox Backup Server
(proxmox.md, non-goals).

## 4. Texts and fields

The code stays `only_copy`, and all today's `why` values keep their meaning. Two of the
gaps get today's words (`own_tree`, `unmounted`), the md one `partitions`. A pool's
problem has `dev` (its first device), `type` `zfs`, `pool`, `guid`, `target`, `way`
(null with a volume), `undated` or `unread`, and two new things:
- `why`: `datasets`. An older bko-rescue or stick has words for a `why` it doesn't know
  ("none of its files, or not all of them"), which are true here. With `unmounted` it
  would say that the whole pool comes back empty.
- `datasets`: a list of `name`, `kind` (`volume`, `filesystem`), `bytes`, and `hidden`
  where another mount hid it. And `names`: the device names that answer for the pool. And
  `beside` (true) for a pool that the stick didn't open.

bko-rescue: one question for each pool, No the default, with the list after the warning
and the question, so that hundreds of names cut nothing off (it scrolls), and
`--accept-empty` with `dev`. bko-stick-restore says what each name that it was given
covers. It has no pager, so there the names come first, and the warning and what to do
last.

`load --only plan` reports the same `only_copy` problems, and fails by them, as it says
what a run would do.

**What only udev has a name for** (step 5; user, 2026-12-28, "Refuse those too"). No
probe of bko-holt knows BitLocker, ReiserFS, HFS+, APFS and the like, but udev has a name
for them. The dump now records it (`unrecognised.type`) on ordinary systems too, and
warns. In place, that is refused:

| It is on | Known on the target by |
|---|---|
| a partition | its PARTUUID (MBR: its start), if it holds something unknown still; an earlier restore leaves it blank |
| an open LUKS container, an md array, a partition of one | the container or member under it, as a filesystem there |
| a whole disk | it needs no target, so only another disk's restore erases it: by its WWID, or serial and model; with neither, one as big that holds something unknown (`undated`) |
| an LV | not lost: an LV with nothing recognised on it is in the backup byte for byte |

- Not refused: what was mounted or open (it is in the backup, or load refuses the layout
  for it anyway); a member of firmware RAID or multipath; a blank one, whose record in
  udev is an old one.
- What to do is "back it up another way", never "mount it". A dump made while a BitLocker
  partition is open (`cryptsetup open --type bitlk`) is refused as a whole, as load can't
  make what it is on. A mounted ReiserFS is in the backup, but load refuses that dump too
  until `--accept-empty`.
- The problem has `unrecognised`: true, so that bko-rescue and the stick don't say that it
  is made anew.
- An older dump has no such record, so nothing changes for it: a note says that the
  partition comes back empty.

**NTFS and exFAT** (`DECISION(only-copy-ntfs-exfat)`; user, 2026-12-28: refuse them
too). BackOtter recognises these but doesn't make them: a restore leaves their partition
or LUKS container empty. So one that nothing had mounted, and that no backup source has, is
refused in place on any system but SteamOS, as it was beside an own tree before: on a
partition, a whole disk, an md array or in open LUKS (`idle_left_empty` in unbacked.rs).
On an LV it is in the backup byte for byte. A partition of an md array is refused by its
array, as any type is.
- The dump warns of it, in the words for BitLocker.
- What to do is "back it up another way (or copy off what it holds)", never "mount it".
  The problem has `left_empty`: true, so that bko-rescue and the stick don't say that it is
  made anew.
- An older dump has the type already, so this works with old backups too. A second restore
  isn't refused: the place is blank then.
- The other systems' dumps say what was mounted too, but only Linux's, FreeBSD's and
  MidnightBSD's dumps warn. OpenBSD
  and NetBSD mount an MBR's partition by its letter in the disklabel: the dump lists it in
  both, and either one's mount counts. A FUSE mount on FreeBSD or OpenBSD (ntfs-3g) doesn't
  say of which device it is: with one there, only the note on OpenBSD. What NetBSD says of
  one isn't known.
- **FreeBSD and MidnightBSD** (the user, 2026-12-29) have this section's kinds, and UFS, FAT
  and GELI, from a rule of their own (`other/geom.rs` `lost` and `unknown`), which names what
  the dump doesn't know by its first bytes. ZFS is `load/zfslost.rs`' there as everywhere.
  It follows that another system's partition is refused there with a FUSE mount too, where
  OpenBSD has only the note. As the backup may have it then, the dump, the note and the
  refusal say that it may be the only copy, and why that isn't known (`why` is `fuse`, with
  `undated`).
- **Mounted, it is as before:** the backup has its files, and a note says that its
  partition is left empty. A restore in place isn't refused, puts nothing of it back, and
  mounts nothing there: what the backup has of it is to be restored by hand. On a system
  whose backup is its own tree the files aren't in the backup, and it is refused.

**Older dumps:** without `backup_sources` the mounts decide; without what was mounted
(Sculpt's too), nothing is refused, as today; without `vdev_guid`, `undated`. So too what is
in a LUKS container or md array whose `format_id` or creation time the dump lacks: before,
it had a note alone.

## 5. Steps, each with green tests

1. **Not built.** `lost.rs` with today's answers only, compared with today's candidates on all recorded
   machines and the `not_in_backup` scenarios. Then the old finding and `accepts_*` go.
   No plan changes.
2. The layouts that get only a note: a mounted plain or md partition on a tied data disk
   (KDE Linux, Tiny Hat, Ubuntu Core); an unmounted partition of an array on an LV; an
   unmounted volume in LUKS on md on an LV.
3. ZFS: the pool's refusal, `as_dumped`'s `zfs_member` arm, `--accept-empty`.
4. bko-rescue, the stick, bko-backup's sentence, holt-json.md, layload.md, and a
   `DECISION(only-copy-rule)` comment.
5. What only udev has a name for (section 4), with `DECISION(only-copy-unknown-type)`.

Tests:
- **The table** (built smaller, see the top; this one needs step 1's list): plain, LUKS, md, md partition, LV, LUKS on LV, md on LV, LUKS on md on
  LV, ZFS dataset, ZFS volume; each mounted, unmounted and hidden; each on an ordinary
  system, KDE Linux and SteamOS. Each row says "refused", "exempt: why" or "in the
  backup". A kind without a row fails.
- **Recorded machines** (`not_in_backup/zfs_sets.rs`): the list before and after. New: proxmox9, proxmox9-mirror and
  omnios58 only.
- **Ways through,** for each new refusal: accepted by each name; disk left out; blank
  target; other disk; earlier restore's; unreadable; later stages only. The commands of
  an accepted plan are the same as today's.

## 6. Risks and questions

- A wrong "in the backup" loses data silently; a wrong "lost" only asks. So a kind of
  content that the walk doesn't know is `Lost`.
- freebsd14's old boot environment (8 KiB of its own, 551 MiB shared) would be refused
  without the clone exemption, which is this design's addition.
- **A dataset under the limit may hold files.** An empty one has 24 to 196 KiB, so up to
  some 230 KiB of files (SSH keys, a password store) can be in one that isn't refused.
  A note names it, on every plan. On an unusual pool (large sectors, a wide raidz) an
  empty one may have more than 256 KiB: then the restore asks needlessly.
  FreeBSD's and MidnightBSD's dumps say how many files an unmounted dataset holds
  (`objects`, from `zfs userspace`, where the pool counts them and the key is loaded), so
  there an empty one is known.
  *Proposal, not built, for the others:* the dump records whether an unmounted dataset holds files.
  `zdb -d POOL/SET` prints how many objects a dataset has, without mounting it and, it
  seems, without its key; an empty one has a few that are always there. That number has
  to be measured on each platform first, as `zdb` isn't made for scripts. The other way
  is a read-only mount at a private place, which needs the key. With either, "empty" is
  known, and the limit goes.
- In a closed LUKS container on md on an LV nothing is refused: the restore doesn't
  clear it.
- Scripts that restore a Proxmox server in place will stop until they accept it.
