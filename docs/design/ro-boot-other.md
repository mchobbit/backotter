# Booting the other images writes to no disk but the stick

Status: approved by the user 2026-12-06 ("Approve as drafted").  Built and
tested the same day for FreeBSD, Haiku and NetBSD (see "As built").  OpenBSD,
first left as an exception, was then patched too, at the user's request, and
built and tested the same day ("OpenBSD").  The regression guard is built
too ("Regression guard").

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

**OpenBSD: first no fix, then the kernel patched.**  As drafted, OpenBSD
was a documented exception:

- softraid assembles volumes at boot in the kernel, with no knob.  The only
  off switch is disabling softraid0 (`config -e`), and that takes bioctl
  away.
- bko-holt's OpenBSD load needs bioctl: it makes CRYPTO volumes with
  `bioctl -c C` (holt/src/other/softraid.rs).
- What softraid writes is metadata only: a counter, the device names and the
  shutdown state, in one block per chunk.  No data, no rebuild, and the
  keydisk is untouched.

The user then asked for the same treatment as NetBSD's kernel: build.sh
makes `sr_attach`'s one call to `sr_boot_assembly` a no-op in the image's
`/bsd` ("OpenBSD" below).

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
  - A softraid patched in source to skip boot assembly: a kernel built
    from source, with every kernel erratum reapplied from source.  The
    binary patch does the same to the kernel the release and its errata
    give.
  - Two kernels, one without softraid and one rebooted into for restores:
    too much machinery for the same three blocks.

## Tests

1. Rebuild the FreeBSD, Haiku and NetBSD --test images from this tree in a
   private `BKO_IMG_DIR` on the farm.  No `images/` set changes.
2. Run ro-boot-zoo.py `--reuse-seed` on them, bios and uefi.  A Haiku prep
   boot comes first, as above.  Every range must be unchanged on FreeBSD,
   Haiku and NetBSD.  (OpenBSD, then the exception, got its own tests later:
   "OpenBSD" below.)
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
- **OpenBSD:** patched afterwards; see "OpenBSD" below.
- **Where the runs were:** on Chopin, under `~/backotter-work/ro-fix-*-wt/runs/`,
  deleted 2026-12-06 once the logs were copied to the session notes.

## OpenBSD (2026-12-06)

The user asked to plan this "for consistency's sake", as NetBSD's kernel
was patched, and approved it the same day ("Build it now").  It replaced
the exception above; built and tested the same day ("As built" at the end
of this section).

**Where it lands.**  The patch changes only the rescue image's `/bsd`.

- The build VM is a throwaway copy of openbsd8 and keeps its kernel.
- The test guests are untouched.
- A machine bko-holt restores gets its own kernel back from its backup;
  load never copies the stick's.
- The stick can't relink its kernel: rc's `reorder_kernel` and the relink
  kit are already gone from the image.  So the patched kernel is the one
  that boots, every time.

**What softraid does** (sys/dev/softraid.c, current source):

- `sr_attach` calls `sr_boot_assembly(sc)` once, and nothing else calls
  it.  That call is the boot-time assembly the zoo measured.
- `sr_disk_attach`, run for every disk that appears later, only tells
  volumes already assembled about their chunks.  It never assembles one.
  So without the boot call, a disk plugged in later isn't assembled either.
- `bioctl -c` (`sr_bio_ioctl`, create or assemble) doesn't go through
  `sr_boot_assembly`.  bko-holt's `bioctl -c C`, and assembling a
  machine's volume by hand, keep working.

**The change, in stick/openbsd/build.sh.**  It runs once the kernel is
final: the release's `bsd.mp`, or the one relinked for errata.

- It reads the symbol table with od, awk and dd, as on NetBSD.  The build
  dies unless there is exactly one `sr_attach` and
  exactly one `sr_boot_assembly`, both functions in `.text`.
- In `sr_attach`'s bytes it finds every 5-byte `call rel32` whose target
  is `sr_boot_assembly`.  It wants exactly one, and replaces it with the
  5-byte NOP `0f 1f 44 00 00`.
- It reads the kernel back: no such call left, and `cmp` with the
  unpatched kernel shows those 5 bytes alone.
- A release that inlines the call, renames either function or changes
  their shape stops the build with a message.  It never silently ships an
  unpatched kernel.
- `refresh` refuses a parent whose `/bsd` still makes the call.
- README: softraid assembles nothing at boot; `bioctl -c` does it on
  request.

**Tests.**

1. Rebuild the OpenBSD image with img-one.sh in a private `BKO_IMG_DIR`.
   boot-test must pass in bios and uefi.
2. ro-boot-zoo.py `--reuse-seed --only openbsd`, bios and uefi:
   - every range unchanged;
   - no `not shutdown properly` or `roaming` lines;
   - `bioctl softraid0` lists no volume.
3. By hand on the new image, on a throwaway overlay:
   - `bioctl -c 1` assembles the zoo's RAID1;
   - `bioctl -c C -k` assembles its CRYPTO volume with the keydisk.
4. bko-holt's CRYPTO restore from the new image: Test2's
   `openbsd8-crypt+img` cell.  This proves load's `bioctl -c C` still
   works.

The boot test gets no runtime check of its own: the stick has no tool that
reads the running kernel's code.  The zoo run proves the patch, and the
regression guard below keeps it.

**As built.**  As planned, with these details:

- The ELF must be an uncompressed little-endian amd64 ELF64 with one symbol
  table.  Both functions must have a size, lie inside an executable
  `.text` and share the high half of their address.
- The patch runs in `info`, on the final kernel before it becomes `bsd`.
  Its line goes to `kernel-patch.txt`, and `assemble` prints it into the
  build log and checks again that `bsd` makes no call before installing
  it as `/bsd`.
- The call was `e8 20 2c 00 00`, so `cmp` shows 3 bytes changed, all inside
  the 5.
- On Chopin's Linux tools the patch found the one call objdump shows.  A
  gzip'd, stripped, renamed or already-patched kernel each stops the build
  with a message.
- checks.sh is unchanged.  `refresh`'s new refusal was not exercised.

Proof, on Chopin.  Built by img-one.sh into a private `BKO_IMG_DIR`
(dev.20261206, run 20261206-015143), with the kernel relinked for 31 errata.
No `images/` set was touched.

| Test | Result |
|---|---|
| Build log | `sr_attach's call to sr_boot_assembly at offset 15847835, e8 20 2c 00 00 -> 0f 1f 44 00 00 (cmp: 3 bytes, all in it)`; the test image's the same at 15187579 |
| boot-test, bios and uefi | 24 ok each |
| Zoo run 20261206-020000, `--reuse-seed` | every range unchanged in both modes; no `not shutdown properly` or `roaming` line; `bioctl softraid0` lists no volume |
| By hand, on a throwaway overlay | `bioctl -c 1` attached the RAID1 as sd3, and `bioctl -c C -k` the CRYPTO volume as sd4.  The `roaming` lines came only then, on request |
| CRYPTO restore from the new image | PASS: `HT_VARIANT=img ht1.sh openbsd8-crypt` (run rofixobsd), as O6's proof ran it.  Test2 has no `openbsd8-crypt+img` cell: openbsd8-crypt is a GuestTest2 guest only.  The restored volume attached with load's passphrase, the dumps agree, and the disk boots by itself |

The runs were on Chopin under `~/backotter-work/ro-fix-openbsd-wt/` (deleted
2026-12-06, logs kept with the session notes) and
`/bkoscratch/holttest1d/rofixobsd/`.

## Regression guard (built 2026-12-06)

The user approved it ("Build the guard").  As proposed, with these changes.

**The seed is a disk set in the image store**, not a rebuild input listed in
`img-inputs.tsv` (that file lists stick/ files only).

- `ro-boot-zoo` holds `zoo.qcow2` and `usbzoo.qcow2`, converted from the
  measured seed (`qemu-img compare` equal).  It was published on Chopin
  with `vm-store publish --from DIR --diskset --no-relink` and pushed to
  Bigfoot.
- `stick/ro-boot-zoo.pin` names its version (`i9250496601aab0c0`) and the
  raw seeds' sha256.  The pin and the new `stick/zoo_guard.py` are tests
  inputs: the guard forces no rebuild.  ro-boot-zoo.py's docstring says how
  to publish a new seed and change the pin.
- **vm-store gained a manifest `kind`, `diskset`** (image-store.md §1.5).
  Without it, relink-caches would have linked the zoo into every cache
  host's `vms/`, and the guest audit would have booted it.  `link` refuses a
  disk set, relink never sends one, and `status --farm` leaves it out.
  ensure, fetch, push, verify and gc treat it as any version.

**boot-modes.sh attaches it, through boot-test.py `--zoo`.**

- boot-modes.sh runs `vm-store ensure ro-boot-zoo@VID` once.  No unpacking:
  each mode's overlays (qcow2, 4 KiB clusters, writethrough, in TMPDIR) are
  backed by the store's read-only objects.
- The disks: NVMe serial BKOZOO, and a removable usb-storage stick
  BKOUSBZOO (on a controller of its own in the cdrom modes).  That is every
  mode img-one.sh runs, on every platform.
- Once QEMU has exited, each overlay's depth-0 extents are mapped to the
  zoo's GPT partitions.  A write fails the mode with a line like
  `ro-boot-zoo: FAIL p17 (zoo-fb-graid-a) 2 blocks (...)`; else
  `ro-boot-zoo: ok`.
- boot-test.py powers the guest off after its checks and gives QEMU 60 s to
  end.  It kills QEMU at once only after a failed boot, a timeout or a stop.
  A write the guest still held in its own cache at a kill is not seen.
- A failed ensure, or a folder that isn't the pin's version, fails every
  mode with a line saying why.  `--no-zoo` is for runs by hand;
  img-one.sh is unchanged.
- **A bug the guard found in boot-test.py:** with the zoo attached, SeaBIOS
  booted the NVMe disk's protective MBR ahead of the CD, which had no
  bootindex.  The cdrom modes now attach the CD as `ide-cd` with
  `bootindex=1`.
- amd64 only: on an arm64 host boot-modes.txt says the zoo wasn't attached.

**Haiku's prep boot** is not in the round: `ro-boot-mount-server` checks the
switches, and the zoo boot catches the rest.

Proof, on the farm, every mode img-one.sh runs:

| Images | Result |
|---|---|
| From HEAD 0d677229 (Linux, FreeBSD, Haiku built privately; NetBSD and OpenBSD from the fix runs; DragonFly and illumos from dev.20261201) | every mode `ro-boot-zoo: ok`, overlays about 44 KiB |
| dev.20261201 Linux | FAIL p1, p2, p4–p9 (bios, uefi, uefi-secureboot, both 2-stick modes, cdrom, cdrom-uefi) |
| dev.20261201 FreeBSD | FAIL p17 2 blocks, p18 8194 blocks |
| dev.20261201 NetBSD | FAIL p22, p23, 1 block each at +0x4000 |
| dev.20261201 OpenBSD | FAIL p24, 24 blocks |

- **Linux cdrom on the new image:** rc 1, with or without the zoo (its zoo
  verdict is ok).  casper says "Unable to find a medium containing a live
  file system".  The cause is a7051321 (GRUB's `live-media=` names the
  stick's PARTUUID, which a CD doesn't have), not the guard.  Fixed:
  ro-boot.md, "Two sticks", "CD boots".
- **Cost:** 0–3 s a mode (e.g. FreeBSD bios 46 s against 44 s), and 44 KiB
  of overlays per clean mode, up to 133 MiB when an old Linux image writes.
- **Tests:** testvm/store's unit tests (202 run, OK); img_inputs.py's lint;
  test2's `test_img*` (8 failures, the same before this change).
- The runs were on the farm hosts under `~/backotter-work/ro-guard-wt/`,
  deleted 2026-12-06 once the logs were copied to the session notes.
