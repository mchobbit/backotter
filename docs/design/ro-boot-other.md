# Booting the other images writes to no disk but the stick

Status: approved by the user 2026-12-06 ("Approve as drafted").  Built and
tested the same day for FreeBSD, Haiku and NetBSD (see "As built").

ro-boot.md gave the Linux image this guarantee and listed suspects for the
others from reading their builds.  This note measures them, then proposes the
smallest fix for each that writes.

## How it was measured

`testvm/realworld/ro-boot-zoo.py`, new, on Chopin through cmp-run.sh.

1. **One seeded "zoo" disk for every image.**  It is a 4 GiB GPT disk on
   NVMe (serial BKOZOO), plus a 256 MiB USB disk holding one BFS.
   - p1-p10 are the Linux zoo, unchanged from ro-boot-qemu.py.
   - p11 is FreeBSD UFS2 SU+J, dirty, with the GPT attributes bootme and
     bootonce.
   - p12 holds a FreeBSD ZFS pool that was exported, and p13 one still
     imported at the crash.
   - p14 is GELI with `-b`, attached at the crash, a dirty UFS inside.
   - p15 and p16 are a dirty gmirror.
   - p17 and p18 are a graid DDF RAID1, dirty.  Intel metadata on two
     partitions of one disk comes back degraded, since both have the same
     disk serial, so the seed uses DDF.
   - p19 and p20 are BFS volumes with dirty journals; p21 is a clean BFS.
   - p22 and p23 are a NetBSD RAIDframe RAID1 with autoconfig on and
     parity dirty.
   - p24 is an OpenBSD disklabel holding a softraid RAID1 and a CRYPTO
     volume with its keydisk, both online at the crash.

   Each OS's test stick seeds only its own partitions, on its own copy of
   the blank layout, and is then killed: a power cut.  The host merges the
   copies and checks each dirty state.  No seeder wrote outside its own
   partitions.  The seed is kept in Chopin's
   `~/backotter-work/ro-boot-zoo-wt/seed/` (117 MB zstd).
2. **Haiku's record.**  Haiku's own mount record has to exist before its
   boot, so first there is a prep boot of the Haiku stick.  It mounts p19,
   p21 and the USB BFS, and quits mount_server cleanly.  The stick then
   records them as "mounted at the last shutdown".
3. **The boots.**  Each image boots as boot-test.py boots it, in bios and
   uefi, with the zoo on qcow2 overlays.  Each boot reaches the shell, waits
   60 s and powers off.  Then the harness checks the sha256 of the whole
   disk, of each partition and of the GPT and gaps, and the writes held in
   the overlay.

The current Linux image (dev.20261201, before its fix) wrote p1, p2, p4-p9
as ro-boot.md measured.  This was the positive control.

## What wrote

Run 20261205-215122, the images of the dev.20261201 round.  bios and uefi
changed the same blocks on every platform.

| Image | Saw | Changed | Why (console) |
|---|---|---|---|
| FreeBSD | all 24 | p17, p18: the DDF metadata, and 32 MiB rewritten on p18 | `GEOM_RAID: DDF: Subdisk zooraid:1-nda0s18 state changed from STALE to RESYNC` ... `rebuild completed`. graid tastes at boot (`kern.geom.raid.enable: 1`) and rebuilds a dirty array. |
| Haiku | all 24 + USB | p19: journal replayed, 522 blocks; p21 and the USB BFS: a transaction each, 11 blocks | mount_server mounted the recorded volumes read-write (`initialMountRestore = true`), then `bfs: replay block run ...`.  Without a record nothing changed (run 213758). |
| NetBSD | all 24 | p22, p23: each component label (16 KiB in), mod_counter 21→36, clean 0→1 | `raid0: RAID Level 1`, `Components: /dev/dk21 /dev/dk22`: the kernel's RAID_AUTOCONFIG.  The parity check found the copies equal and wrote no data. |
| OpenBSD | 11 (p24's label) | p24: 3 metadata blocks (ondisk 1→3 on both RAID1 chunks and the CRYPTO chunk; keydisk unchanged) | `softraid0: sd2 was not shutdown properly`, `volume sd3 is roaming, it used to be sd2, updating metadata` |
| DragonFly | all 24 | nothing | |
| illumos | 7 | nothing | |

What the suspects in ro-boot.md came to:

- **FreeBSD `rc.d/gptboot`:** it left p11's bootme and bootonce alone.
- **FreeBSD GELI, gmirror and ZFS:** untouched.  geom_eli and geom_mirror
  are modules the stick doesn't load, so GELI's `-b` asked for no
  passphrase.  No pool was imported.
- **Haiku's record:** it is written only when mount_server quits cleanly.
  The stick's own power-off (`shutdown -q`) left it empty, so today a stick
  records volumes only on some shutdown paths, or after Tracker's Mount
  settings are saved.
- **Haiku hot plug, not measured:** mount_server also has
  `autoMountAll = true`, which mounts any volume that appears after boot
  read-write: a USB disk plugged in, or one that enumerates late.
- **illumos:** it sees at most 7 slices of a GPT disk, so its result covers
  p1-p7, all Linux volumes.  Nothing on the image runs `zpool import`, and
  it has no zpool.cache.  It got no further seeding, as the brief asked
  only for what's cheap.
- **DragonFly:** nothing of its own (HAMMER2, dm) was seeded.

## The fixes

**FreeBSD: graid doesn't taste at boot.**  Add one line to the image's
`/boot/loader.conf`, release and --test alike: `kern.geom.raid.enable="0"`.
graid then starts no volume and writes no metadata.  The class stays in the
kernel, and `sysctl kern.geom.raid.enable=1` followed by a retaste brings
graid volumes back for a user who wants one.  bko-holt doesn't use graid.
`checks.sh` gains `ro-boot-graid`, checking that the sysctl is 0.

**Haiku: mount_server mounts nothing by itself.**  The image ships
`home/config/settings/mount_server` with all five switches off:
`initialMountRestore`, `initialMountAll`, `initialMountAllBFS`,
`autoMountAll` and `autoMountAllBFS`.  A record then mounts nothing, and
neither does a disk plugged in later.

- The file is a flattened BMessage.  build.sh makes it in the build VM with
  Haiku's own code, not by hand: mount_server's own settings message, or a
  few lines of C++ if `hey` can't send that message.
- build.sh reads it back with `message` and dies unless all five are false.
- `checks.sh` gains `ro-boot-mount-server`, which checks the same on the
  booted stick.

Tracker's Mount menu still mounts on request.  A user who turns automount
on in Tracker's Mount settings gets what they asked for, and the stick
keeps it: the README will say so.

**NetBSD: no RAIDframe autoconfiguration.**  GENERIC sets the kernel
variable `raidautoconfig` to 1.

- build.sh sets it to 0 in the image's kernel: it finds the symbol in the
  ELF, checks that it is the 4-byte 1 in .data, writes 0 and reads it back.
  The build dies on any surprise, such as a new release renaming it.
- rc.conf adds `raidframeparity=NO`.
- `checks.sh` gains `ro-boot-raidframe`: no autoconfigured raid device at
  boot.

`raidctl -c` still configures a set by hand, and bko-holt doesn't use
RAIDframe.  This also ends a risk not measured here: a machine's
`-A root` set becoming the stick's root.

**OpenBSD: no fix.  This is a documented exception.**

- softraid assembles volumes at boot in the kernel, with no knob.  The only
  off switch is disabling softraid0 (`config -e`), and that takes bioctl
  away.
- bko-holt's OpenBSD load needs bioctl: it makes CRYPTO volumes with
  `bioctl -c C` (holt/src/other/softraid.rs).
- What softraid writes is metadata only: a counter, the device names and the
  shutdown state, in one block per chunk.  No data, no rebuild, and the
  keydisk is untouched.
- The README and ro-boot.md will say so.

**DragonFly and illumos: nothing to do.**

### Not chosen

- **FreeBSD:**
  - A kernel without GEOM_RAID: the image runs GENERIC as freebsd-update
    ships it, and a custom kernel would have to be rebuilt for every
    patch.
  - The per-format tunables (`kern.geom.raid.ddf.enable` and the rest): one
    line per format, and a new format would slip through.
- **Haiku:**
  - Disabling mount_server (a launch_daemon override): it would also take
    away Tracker's Mount menu.
  - Deleting the record in the boot job: the job races mount_server's start,
    and mount_server writes the record again when it quits.
  - A read-only stick, so that Haiku puts its RAM overlay over the boot
    volume as it does on a CD: no record would survive a boot, but
    `autoMountAll` would still mount a plugged-in disk.  It also changes
    every setting and log the stick keeps today.
- **NetBSD:**
  - A kernel built without RAID_AUTOCONFIG: the image is built from the
    released sets, and this would add a NetBSD source tree and a kernel
    build to every round.
  - `raidframeparity=NO` alone: the kernel writes the labels during
    autoconfiguration, before rc runs.
- **OpenBSD:**
  - A kernel with softraid0 disabled: no bioctl, so no CRYPTO restores.
  - A softraid patched to skip boot assembly: a kernel built from source,
    with every kernel erratum reapplied from source, for a write of three
    metadata blocks.
  - Two kernels, one without softraid and one rebooted into for restores:
    too much machinery for the same three blocks.

## Tests

1. Rebuild the FreeBSD, Haiku and NetBSD --test images from this tree in a
   private `BKO_IMG_DIR` on the farm.  No `images/` set changes.
2. Run ro-boot-zoo.py `--reuse-seed` on them, bios and uefi.  A Haiku prep
   boot comes first, as above.  Every range must be unchanged on FreeBSD,
   Haiku and NetBSD.  OpenBSD stays as measured, run again only to confirm
   the exception.
3. A new Haiku case: hot-plug the USB BFS at the shell (QMP `device_add`),
   wait 60 s, check it was not mounted and holds no writes.  It runs on the
   old image too, to show what it fixes.
4. boot-test.py on each rebuilt image, both modes, with the new checks.

## As built (2026-12-06)

FreeBSD, Haiku and NetBSD are fixed as proposed above, with these
details.  The shipped images change at the next image round.

- **FreeBSD:**
  - build.sh dies if `loader.conf` lacks the line.
  - `refresh` refuses a parent built without it.  img-one.sh's base digest
    already sends such a parent to a full build.
  - The `ro-boot-graid` check reads the sysctl.
- **Haiku:**
  - The build VM has no compiler, and `hey` didn't set the switches.  The
    file mount_server writes itself always carries an info record of each
    mounted volume.  So build.sh makes the file with Haiku's own
    `BMessage`, from libbe through Python's ctypes.  It reads the file back
    with `message` and wants exactly the five switches, false.
  - `refresh` refuses a parent without the file.
  - The `ro-boot-mount-server` check allows the info records and
    `ejectWhenUnmounting`, which mount_server adds at a clean shutdown.
  - ro-boot-zoo.py gained the hot-plug case: QMP `drive_add`, then
    `device_add usb-storage`.  `--hotplug-only` runs it alone.
- **NetBSD:**
  - Neither the base sets nor the build VM have nm or readelf, so build.sh
    reads the kernel's ELF with od, awk and dd.  The build stops unless
    there is one symbol table and exactly one `raidautoconfig`, a 4-byte
    object in `.data` holding 1.  build.sh then writes 0 and reads it back.
  - The build log says `raidautoconfig 1 -> 0 at offset 25647468`, and
    `cmp` with the stock kernel shows that one byte.
  - `refresh` refuses a parent whose kernel still holds 1.
  - The `ro-boot-raidframe` check reads the live kernel with crash(8) and
    wants no raidN in `hw.disknames`.

Proof, on Chopin.  Each image was built by img-one.sh into a private
`BKO_IMG_DIR` (dev.20261206); no `images/` set was touched.  Each zoo run
reused the stored seed.

| Image | boot-test, bios and uefi | Zoo run | Result |
|---|---|---|---|
| FreeBSD | 25 ok each, `kern.geom.raid.enable: 0` | 20261206-012102 | every range unchanged, no GEOM_RAID line on the console |
| Haiku | 22 ok each | zoo-new-20261206-012612 | every range unchanged, although the prep boot's record named p19, p21 and the USB BFS.  The hot-plugged USB disk was seen and not mounted |
| NetBSD | 23 ok each | 20261206-012132 | every range unchanged, raid0 not configured |

- **Haiku hot plug on the old image** (run hotplug-old-20261206-012008):
  it mounted the USB BFS and wrote 4 blocks.  `autoMountAll` was a real
  path too.
- **NetBSD:** `raidctl -c` by hand still configures the zoo's set on the
  new image.  The labels' Mod Counter went from 21 to 27: the write the user
  asked for.
- **OpenBSD:** still the exception above.
- **Where the runs are:** on Chopin, under `~/backotter-work/ro-fix-*-wt/runs/`.

## Regression guard (proposed, for every image round)

- **The seed as a rebuild input.**  `seed.raw.zst` and `usbzoo.raw.zst` are
  listed with their sha256 in `img-inputs.tsv` and stored with the other
  rebuild inputs on Bigfoot.  They are made again only when the zoo's layout
  changes, by `ro-boot-zoo.py --seed-only`.
- **boot-modes.sh attaches the zoo.**  It unpacks the seed once per round
  into the RAM copy, read-only.  boot-test.py then attaches it to every
  mode of every platform, through qcow2 overlays.  After the power-off, a
  mode fails when its overlays hold any write (`qemu-img map`, depth 0),
  naming the partition.  The overlay catches every write, including bytes
  rewritten unchanged, so the round needs no full sha256.
- **OpenBSD's exception** is an allow-list: p24's three metadata blocks
  and nothing else.  A new write anywhere still fails.
- **Haiku's prep boot** costs a boot each round.  So the round checks
  `ro-boot-mount-server` instead, and the zoo boot catches the rest.
- **Cost:** about a minute per round to unpack the seed, and a 4 GiB
  sparse disk shared by every guest.  The overlays stay a few MB.
