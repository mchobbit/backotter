# ZFS vdev devid and phys_path after a restore (fix/zfs-vdev-devid)

Branch `fix/zfs-vdev-devid`, cut from origin/main 18636929, 2026-12-21.

## What was seen

HoltTest1 debian14 (LUKS2, ZFS pool `tank` on `/dev/mapper/vda5_crypt`):
the restored pool's labels, `zpool status -j` and zpool.cache had no
`devid` (`dm-uuid-CRYPT-LUKS2-<luks uuid>-vda5_crypt` in the source) and
no `phys_path` (`/dev/disk/by-uuid/<pool guid>`) on its vdev.  The judge
said DIFF on `storage.zfs.pools_from_labels.0.top_level_vdevs.0.{devid,phys_path}`
and on `storage.zfs.tools.imported_pools.0.vdevs...{devid,phys_path}`
(run chopin:/bkoscratch/holttest1d/ckl1-new/debian14).  An earlier run,
before F6 (cinqcent:/bkoscratch/holttest1d/deb14a/debian14), had both.

## Cause (inferred from OpenZFS's sources and the two runs)

On Linux, libzutil writes a leaf vdev's `devid` and `phys_path`
(`update_vdev_config_dev_strs`, from udev's properties: `DM_UUID`, the
by-uuid link, `ID_PATH`, ...) only at `zpool create` and at an import
that scans labels (`fix_paths`).  An import from a cache file keeps the
cache's config as it is.

bko-holt's assemble ran `zpool create` (cachefile=none) right after
`cryptsetup open`, before udev had seen the new mapping, so the create
found no udev properties; then `zpool reguid` (the source's GUID, which
the by-uuid link must name and which can't exist before), and the boot
stage's `zpool set cachefile=TARGET/etc/zfs/zpool.cache`, and close's
export.  The pool was never imported by a scan.  Before F6 (f7a617a0,
pools made under the source's hostid) the restored system's first boot
imported it by a scan, which wrote them; since F6 it imports it from the
cache, so they are never written.

## Fix

In assemble, on Linux (the rescue's family is Linux, or none), for a pool
whose source records a `devid` or `phys_path` (a non-empty string,
anywhere in its labels' vdev tree or in `zpool status -j`'s:
`records_dev_strs`), after `zpool reguid` and the unmount of its own
dataset:

1. `zpool export` (in the settled loop close uses), then `udevadm trigger
   --action=change` on the pool's devices and `udevadm settle`, so udev has
   their ids and the by-uuid link of the new GUID.  Only the export fails
   this step (busy after the loop's tries: the pool stays imported); the
   trigger and the settle after it are warnings (udevadm missing, or its
   queue busy past settle's timeout), so an exported pool always goes on
   to the import, at worst without the by-uuid phys_path;
2. the import open uses (`Builder::pool_import`, shared): `zpool import -f
   -N -o cachefile=none -R TARGET -d DEV... GUID` (`-t GUID HERE` for a
   pool under another name), under the source's hostid (F6's wrapper),
   skipped when the pool is imported already.  `-N` mounts nothing; the
   devices are the ones the create named, so the vdev paths stay as made;
   all of a mirror's or raidz's devices, and its log, cache and spare
   devices, are named;
3. where the pool's own dataset is an encryption root, its key loaded
   again from the file it was made with (open's `zfs load-key -L`), before
   the datasets below it are made.

Then the plan goes on as before: the boot stage's `zpool set cachefile`
writes the config of this import, devid and phys_path included.  Each
pool is decided on its own.  A pool whose source vdevs have none (a
virtio partition with no serial and no path, say) is planned as before;
FreeBSD, illumos and the other systems too.  The open stage (`--only
open`) is unchanged (its import already is a scan), and status finds the
pool imported, as before.

A run stopped (or failed) between the export and the import leaves the
pool exported.  What can come next copes with that (read from status.rs,
exec and close's closers; no test stops a run there):

- Go on after a reboot runs open, never assemble
  (`resume_stages_opening`), and open's import is this one.
- Go on in the same session: status reads assemble as partly done
  (`missing: pool HERE`), so it starts at assemble (or partition, after a
  close: `closed_after_a_stop_in_making`), and assemble's `zpool create
  -f` makes the pool again over the exported one's labels.
- bko-rescue's Start again runs `--only close` first, whose export finds
  the pool not imported, says `HERE: not imported, nothing to export` and
  ends 0 (`settled_unless_gone`), and then partition and the rest.

No golden plan changed: no Linux dump in the corpus records them (only
the illumos guests', whose load doesn't run this).  Unit tests:
`zfs_records_dev_strs_decides_from_the_dump`,
`zfs_pool_with_source_devids_is_imported_again_by_a_scan`,
`a_rescan_is_two_steps_more`, `a_rescan_is_of_one_pool`,
`a_rescan_loads_the_roots_key`,
`zfs_rescan_export_step_fails_only_on_the_export` (the step's script run
with fake udevadm and zpool), `a_renamed_pools_rescan_is_by_its_name_here`
(`-t GUID HERE`, the key under HERE, both before
`zfs set mountpoint=/NAME`), `a_rescan_without_a_guid_is_by_name`,
`a_rescan_without_a_hostid_is_plain` (no F6 wrapper),
`zfs_rescan_names_spare_and_cache_devices` and `only_linux_makes_a_rescan`
(FreeBSD, and omnios58, whose dump has devid: no export or import in
assemble).  A file
vdev is refused at plan time (`leaf`), so it never reaches the rescan.

## Result (2026-12-21)

HoltTest1 debian14 on chopin, run zvd1, bko-holt 05f48bce (4ed9969e):
RESULT PASS, judge 0 differences. The labels' and `zpool status`'s
vdev `devid` (dm-uuid-CRYPT-LUKS2-...-vda5_crypt) and `phys_path`
(/dev/disk/by-uuid/<pool guid>) match the source again; the restored
zpool.cache differs only in the vdev guid, ignored as before. The same
guest failed with 4 differences on main a108bd06 (run ckl1-old). The
assemble stage ran the export/udev step and the scan import under F6's
hostid. No corpus golden plan changed (their vdevs record no devid or
phys_path).

## Approval

**Approved by the user, 2026-12-21.**
