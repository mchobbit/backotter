# One rule for what no backup has (design, 2026-12-28; not built)

Decided by the user on 2026-12-28. Measured on the 118 recorded machines in
`holt/tests/corpus`. Earlier decisions stay (`testvm/list-decisions`).

**Is the general rule simpler than today's code? The rule is; the code is only partly.**
One list replaces six places that find candidates, and a second copy in
`accepts_unbacked`. The texts and the look at the target stay: each case needs its own
words and proof. Expect more lines, not fewer. The gain is that a device kind nobody
thought of fails a test. The smaller alternative: only steps 2 and 3, on today's code.
It closes the same known gaps, without that guard. Take it if step 1 turns out bigger
than planned.

## 1. The rule

A restore onto a disk that holds something **right now** which the dump lists and the
backup lacks is refused, until `--accept-empty` names it or `--leave-out-disk` leaves
its disk out. Onto a blank or other disk, a note.

| Not refused | How the code knows |
|---|---|
| In the backup | `backup_sources`, else the mounts (older dumps); a raw volume or raw partition, and a group or pool wholly in those (`in_raw_volumes`, `pool_in_raw_volumes`) |
| Left out on purpose | mounted on an ordinary system, yet no source (`not_backed_up`); bko-backup's `left_out` has its own question |
| Snapshots | LVM and btrfs: as today (`is_snapshot`). ZFS: the dump doesn't list them |
| A ZFS clone with nothing of its own | `origin` is set and `used` is at most 1 MiB: it is a snapshot in all but name |
| Swap | content `swap`, `swaps`, crypttab's `swap`; for a ZFS volume also a swap line of fstab or vfstab that names `/dev/zvol/[dsk/]NAME` |
| illumos' crash dump volume | illumos and the name `POOL/dump`. The dump has no `dumpadm` record, so the name is all there is |
| Known to be empty | ZFS dataset: `referenced` at most 1 MiB (today's limit; empty ones here have 96 to 196 KiB). btrfs subvolume: `has_files` false. Never a ZFS volume: see 3 |
| Made again by the restore | ESPs left to the boot stage. Ubuntu's `rpool/keystore`, if the dump had it open: load makes the volume, its LUKS and its ext4 again, and `keystores()` writes the pool's new key into it (checked in the code) |
| A stale md member | `array_runs` |
| Nothing recognised on it | `content` null (BIOS boot, FreeBSD's swap): not known to hold anything. Beside an own tree `unrecognised` says more, and it is refused, as today. See the question in 6 |
| SteamOS | `steamos.rs`: its warning only |

**Outside the rule**, as they hold for blank targets too: `lv_unread`,
`raw_image_missing`, `fs_unrecognised`, `zfs_not_imported`, `disk_not_in_backup`,
`boot_area_missing`, and the btrfs seed question.

## 2. One list, one look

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
| `on_a_tied_lv`; the depth in `unmarked_within` | special cases that cause gaps: the first wants an LV, the second looks one layer down |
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
- one device with the dump's `vdev_guid`: it is the source's pool;
- none the same, or a dump without them: `undated`. Refused too, as for LVM (user,
  2026-12-25): a restored server's new VM disks are in no backup either. (illumos can't
  set the pool GUID, so there an earlier restore's pool isn't found.)

**What is lost in it.** Each volume, and each dataset (another boot environment is one)
that is `mounted` "no" and no source, less the exemptions. Boot environments that the
backup reads (`zfs_be.rs`) are sources. A volume counts whole: one with only some of its
partitions in the backup is lost.

**One refusal for each pool**, whose text names everything given up, with sizes and
without a cut-off. `--accept-empty NAME` covers NAME and all below it, so `rpool`
answers for all, `rpool/data` for the VM disks, and `rpool/data/vm-100-disk-0` for one.
A device of the pool (`vda3`) also means all, as for `zfs_stale_pool`. What isn't
covered yet stays refused, by name.

**A volume that looks never written:** proxmox9's has `referenced` 57,344 bytes,
probably overhead. It stays refused, as approved: a VM's EFI settings or TPM state are
almost as small, so the number proves nothing. **Raw images:** only LVs are taken as
images today (`qubes::raw_volumes`), never ZFS volumes. If that comes, "in the backup"
covers it. **Snapshots of volumes** aren't in the dump, so the text says "with their
snapshots".

**bko-backup** already says of each such volume and unmounted dataset "not in the
backup: a restore makes it empty" (`coverage.rs`). Add "a restore onto this disk asks
first". No new check: it would stop every Proxmox backup, and VM disks are for vzdump or
Proxmox Backup Server (proxmox.md, non-goals).

## 4. Texts and fields

The code stays `only_copy`, and all today's `why` values keep their meaning. Two of the
gaps get today's words (`own_tree`, `unmounted`), the md one `partitions`. A pool's
problem has `dev` (its first device), `type` `zfs`, `pool`, `guid`, `target`, `undated`
or `unread`, and two new things:
- `why`: `datasets`. An older bko-rescue or stick has words for a `why` it doesn't know
  ("none of its files, or not all of them"), which are true here. With `unmounted` it
  would say that the whole pool comes back empty.
- `datasets`: a list of `name`, `kind` (`volume`, `filesystem`), `bytes`.

New bko-rescue and stick: one question for each pool, No the default, with the list (it
scrolls), and `--accept-empty` with `dev`.

**Older dumps:** without `backup_sources` the mounts decide; without what was mounted
(Sculpt's too), nothing is refused, as today; without `vdev_guid`, `undated`.

## 5. Steps, each with green tests

1. `lost.rs` with today's answers only, compared with today's candidates on all recorded
   machines and the `not_in_backup` scenarios. Then the old finding and `accepts_*` go.
   No plan changes.
2. The layouts that get only a note: a mounted plain or md partition on a tied data disk
   (KDE Linux, Tiny Hat, Ubuntu Core); an unmounted partition of an array on an LV; an
   unmounted volume in LUKS on md on an LV.
3. ZFS: the pool's refusal, `as_dumped`'s `zfs_member` arm, `--accept-empty`.
4. bko-rescue, the stick, bko-backup's sentence, holt-json.md, layload.md, and a
   `DECISION(only-copy-rule)` comment.

Tests:
- **The table:** plain, LUKS, md, md partition, LV, LUKS on LV, md on LV, LUKS on md on
  LV, ZFS dataset, ZFS volume; each mounted, unmounted and hidden; each on an ordinary
  system, KDE Linux and SteamOS. Each row says "refused", "exempt: why" or "in the
  backup". A kind without a row fails.
- **Recorded machines:** the list before and after. New: proxmox9, proxmox9-mirror and
  omnios58 only.
- **Ways through,** for each new refusal: accepted by each name; disk left out; blank
  target; other disk; earlier restore's; unreadable; later stages only. The commands of
  an accepted plan are the same as today's.

## 6. Risks and questions

- A wrong "in the backup" loses data silently; a wrong "lost" only asks. So a kind of
  content that the walk doesn't know is `Lost`.
- freebsd14's old boot environment (8 KiB of its own, 551 MiB shared) would be refused
  without the clone exemption, which is this design's addition.
- A dataset with under 1 MiB of files (keys, say) isn't refused, nor noted today.
- A volume and an LV can have the same name (`data/vm`, group and pool both `data`).
  Then that name answers for neither; the pool's device does.
- Scripts that restore a Proxmox server in place will stop until they accept it.

**Question for the user.** On an ordinary system, a partition whose content bko-holt
doesn't recognise (BitLocker, ReiserFS) is erased in place without a refusal: only
beside an own tree does the dump record that something is on it. Should the rule cover
it? Suggested: not in this change. It needs a new record in the dump, and no recorded
machine has such a partition.
