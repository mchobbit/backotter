# Linux rescue image: less RAM

Status: spec, approved by the user 2026-12-06 with both recommendations (Q1, Q2). S1-S4 built 2026-12-06; a --test image on Chopin passed all 15 boot modes, including the 3 toram and 3 low-memory modes (RAM copy 849 MiB). S5 (image round, ImgTest2All, A100) is open. R5 (a RAM copy of the config partition) added 2026-12-07 at the user's request; S6 (R5) built and tested 2026-12-07 ("What S6 built" below): a --test image on Chopin with this key-access and bko-holt passed all 18 Linux boot modes, including the 3 new toram-repo modes (bios-toram-repo, uefi-toram-repo, uefi-secureboot-toram-repo: config copied to RAM at boot, read with the stick pulled, rustic-bko restore from a second disk with no stick). Leftovers L2-L6 built and tested 2026-12-09 ("What L3, L4 and L2 built"; an image with them booted all 18 Linux modes, nothing on hardware yet). L1 done 2026-12-09: the stick in the A100 was MemTest86 (whether it was the Gigastone is unknown); wiped at the user's request, then flashed with round-20261207a's Linux image (sha256 1e3972dc..., read back equal). Image round round-20261209 (Linux rebuilt in round-20261209c from main f5c03109, which contains L2-L6; bko-holt f5c03109 promoted farm-wide) run by another session: uefi-toram and uefi-toram-repo PASS in the round's Linux boot check, ImgTest2 img:linux PASS 2026-12-09T15:50Z, published. Open: L9 (no QEMU whole-machine restore without the stick); L2-L6 not yet tried on hardware. A100 hardware check PASS 2026-12-07: round-20261207a's Linux image (3bf42c7) on a Gigastone stick booted run from RAM (toram, /cdrom tmpfs), R5's config copy complete, zram the only swap; the stick was pulled and mybig512 plugged in, `bko-holt stick` reported ram_copy, and BackShot1 restored Alpine 3.24 from mybig512 with no stick (bs1-restore: "stick: unplugged (run from RAM)"), verify PASS (9,427 files, 0 unexpected). S5 and S6 are done; ImgTest2All PASS on all 7 boots and the Linux panel 11/11 (illumos owes oi2610+img, a harness error).

S5 (2026-12-07): bko-holt 8c288a63 (3bf42c7) promoted to the 7 amd64 hosts; image round round-20261207a built all 7 platforms (Linux `backotter-live-linux-dev.20261207.3bf42c7-amd64.img`, sha256 1e3972dc..., its 6 round boot modes PASS). The HoltTest2 cells gating img:linux passed (debian13-zfs, guix15-lvm, guix15-zfs: t2h-20261207T1203-0fb0). ImgTest2All (run t2i-20261207T1213-384e, stopped, resumable): freebsd, netbsd, openbsd, dragonfly, illumos and haiku PASS; img:linux not run yet, its job on cinqcent never got room in cmp-run.sh's line (two waiters left by ended runs ahead of it and another session's reservations), and the panel not run. The round's Linux test image passed the 9 toram, toram-lowmem and toram-repo (R5d) modes on Chopin, 0 FAIL (RAM copy 848 MiB). Open: img:linux and the panel (`t2 resume t2i-20261207T1213-384e`), the A100 hardware check (BackShot1 from the new image, then a toram boot with the stick pulled).

## Goal

The Ubuntu-based Linux rescue image should be able to run entirely from RAM, so the stick
can be pulled after boot. It should also compress the memory it uses while it runs.

## Decided: minimum RAM 3.5 GiB

The official minimum RAM for a BackOtter restore with the Linux rescue image is
**3.5 GiB** installed (user, 2026-12-15; first set at 3 GiB the same day). In practice that
means a 4 GiB PC: very few PCs have 3 GiB, and 3.5 GiB leaves room for a very large backup
(about 3 M files, estimated 3.5 GiB toram) on the smallest supported PC. Measured
2026-12-15 with bko-holt beb46402: a 1.1-million-file machine (Bazzite, 59 GiB) restores
from RAM (toram) with the stock /run in 3 GiB with 626 MiB to spare ("Restore memory
(measured 2026-12-14/15)" below). 2 GiB also passed, but with 1 MiB to spare. Below the
minimum nothing is promised; the automatic low-RAM mode (boot-menu.md) is what such a PC
gets. Its edge is 3.0 GiB of `MemTotal` (3,145,728 KiB; the user, 2026-12-15, first built
at 2.5 GiB): a 3 GiB PC (`MemTotal` about 2.7-2.85 GiB) runs from the stick in low-RAM
mode, a 4 GiB PC (about 3.3 GiB or more, even with 512 MiB taken by integrated graphics)
from RAM.

## Decided: keep all firmware and drivers

On 2026-12-06 the user decided that the image keeps all firmware and loads every driver as
it does today. This is a disaster recovery stick: it must work on hardware we have never
seen, at the worst possible moment.

An earlier draft cut NVIDIA, AMDGPU and sound firmware (about 200 MB) and blacklisted
`amdgpu` and `nouveau`. The blacklist was needed because without their firmware those
drivers leave a black screen. Both changes were dropped, for three reasons:

- **They save almost no RAM in a normal boot.** Firmware is read from the stick only when a
  driver asks for it, and it is page cache the kernel can drop.
- **They only matter in run-from-RAM mode.** Even there, R3 and R4 below save memory without
  touching hardware support.
- **They cost too much at the wrong time.** Blocking the GPU drivers can leave a desktop
  whose monitor hangs off the graphics card, or a dock setup, with a blank screen or a
  fallback-resolution screen.

The existing firmware tiers 2 (ARM SoC firmware on amd64, x86 SoC firmware on arm64) and 3
(switch ASICs) stay. They cover hardware that cannot be in the machine the stick boots.

Background: `docs/design/rescue-base-eval.md`.

## Where the RAM goes

These are from the shared slim on Chopin (`slim-20261120`, kernel 7.3.0-11, Ubuntu 26.10):

- Base squashfs: 780 MB (1.35 GB unpacked, of which 506 MB is firmware).
- initrd: 80 MB.
- vmlinuz: 17 MB.
- Layer squashfs: about 69 MB.
- The whole image: about 1.28 GB.

A normal boot reads the squashfs on demand. Its pages are page cache the kernel can drop, so
the image's size costs little RAM. What does hold RAM:

- the writable overlay, which lives in tmpfs;
- the processes themselves.

The image's size becomes resident only with `toram`.

## R3. Run from RAM

### R3a. A GRUB entry

Add **"BackOtter rescue (run from RAM)"** to `make-img.sh`'s menu:

- id `bko-rescue-toram`, kernel line `toram`, plus a serial twin;
- not the default entry (Q1; reversed 2026-12-11: boot-menu.md's top-level items run from
  RAM).

casper's own `toram`:

- copies the live medium into a tmpfs, unmounts the stick, and moves the copy to `/cdrom`;
- turns persistence off;
- falls back to the stick, with a warning, when `MemFree + Cached` is smaller than the copy.

These were checked in the slim's `scripts/casper`: `copy_live_to`, and the caller near line
938.

### R3b. Copy only what is mounted

casper's `copy_live_to` copies all of p1:

- the 80 MB initrd and the kernel;
- `boot/` and `EFI/`;
- md5sum.txt.

The appended initrd cpio (where `find_livefs` and `13swap` are already patched) gets one more
patch. In the RAM case, `copy_live_to` should copy only:

- `casper/*.squashfs` (base and layer) and the files casper reads next to them;
- `.disk/`.

The build check that refuses a changed casper text covers this hunk too. Expected saving is
about 100 MB. That puts the RAM copy at about 0.9-1.0 GB; S4 measures it.

### R3c. Finding the stick after `toram`

After `toram`, `/cdrom` is a tmpfs. The tools that ask `findmnt -nro SOURCE /cdrom` for the
stick would get `tmpfs`:

- `bko-stick-lib` (stick backup and restore, and the two-stick guard);
- `console`;
- `key-access`.

Add one function to `bko-stick-lib`, `live_medium`, and use it in all three:

1. If `/cdrom`'s source is a block device, use it, as today.
2. Otherwise, take `live-media=/dev/disk/by-partuuid/<p1>` from `/proc/cmdline`. make-img
   writes it on every stick boot.
3. Otherwise (a CD boot with `toram`), report "no stick", and the stick-only menu items are
   hidden, as they already are on a CD.

The two-stick guard keeps its rules, checked against that partition instead of `/cdrom`.
A second check is worth adding: the marker's `image_id` in `/cdrom/.disk/backotter.json` (the
RAM copy) must match the stick's p1. Otherwise a swapped stick would go unnoticed.

`bko-holt stick` and `bko-rescue` read their config from p3, found through the stick, so they
follow the same function.

The stick can be pulled once the system is up. Backup to the stick (p4), restore from it and
the config partition (p3) still need it plugged in, and the menu says so.

## R4. Compress memory at run time: zram

Install `systemd-zram-generator` in the layer, with `/etc/systemd/zram-generator.conf`:

```
[zram0]
zram-size = min(ram / 2, 8192)
compression-algorithm = zstd
swap-priority = 100
```

zram compresses into RAM; nothing touches a disk. Typical ratio is 2.5-3× for this kind of
data. It helps most on 2-4 GB machines during large restores and with `toram`.

It must not break the rule that the rescue system never turns on the target machine's swap:

- casper's `13swap` stays a no-op;
- the live system has no `/etc/fstab` entries for target disks;
- `systemd-gpt-auto-generator` must be checked to activate nothing on a live overlay root, and
  masked if it does.

The boot tests assert that `swapon --show` lists only `/dev/zram0`.

## R5. The config partition: read at boot, unmount at once

The user's rule (2026-12-07): BACKOTTER is mounted as briefly as possible, and mounted again
only when something must write to it or restore from the stick.

The image already keeps it unmounted:

- `key-access` mounts it read-only at boot, copies the SSH keys and host key, and unmounts it.
- `bko-holt stick` reads the FAT partition without mounting it.
- The stick tools mount `/mnt/bko-config` for one run, under `stick_lock`, and unmount it when
  the run ends.

What is missing: once the stick is pulled (R3), the settings go with it. bko-rescue can no
longer see the machine list, where each machine's backup lives, or the keyboard layout and
time zone to offer. A restore from another disk, such as a USB SSD holding the repository,
then starts from nothing.

### R5a. A copy in RAM

At boot, right after `key-access` (or in the same unit), copy these from the config partition
to `/run/backotter/config/` (tmpfs, mode 700, root only):

- `backotter/stick.json` and `backotter/settings.json` (and an older stick's `settings.toml`,
  so the copy gives the note the stick would: holt-json.md's open question 4);
- `backotter/machines/<install-id>/system.json`, `system.prev.json` and their `.sha256`.

Copy nothing else: not `bin/`, `reports/`, `realworld/`, `restore-logs/`, `authorized_keys`
or the host key. Each file keeps the size limit `bko-holt stick` already applies, and the
copy is made with the same read-only mount options. Then unmount right away.

Next to the copy, `/run/backotter/config/source.json` records where it came from: the
partition's PARTUUID, the FAT serial and label, the image_id, and the time it was copied.

The config partition never holds repository passwords (stick-config.md), so the copy holds
no secret.

### R5b. Which copy is read

`bko-holt stick` and bko-rescue choose:

1. **The stick is in** (`live_medium` finds it and its image_id matches): read the partition,
   as today. It is the fresher copy, and settings may have been edited on another computer.
2. **The stick is gone:** read `/run/backotter/config/`, and report
   `"config_from": "ram_copy"` with `source.json`'s fields in the JSON (holt-json.md).
3. **Neither:** no config, as on a CD boot.

The checksums are checked the same way for both copies.

### R5c. Writes need the stick

Anything that writes to the config partition still mounts it, for that write only:

- "Remember this backup";
- a restore log;
- a bug report;
- repairing the partition.

With the stick gone, bko-rescue keeps the restore log and bug report in
`/run/backotter/pending/`. It offers to save them when a BackOtter stick with the same FAT
serial is plugged in again. Otherwise it says where they are, so the user can copy them.

The RAM copy is never written back to the stick.

### R5d. Tests

- A boot-test mode extending `toram`: boot, pull the stick, attach a second disk that holds a
  rustic-bko repository, and check that `bko-holt stick --json` reports `ram_copy` with the
  stick's machines.
- Then restore one machine from the second disk, with no stick, in QEMU.
- After boot, `findmnt` shows nothing from the config partition mounted.

## Tests

1. **Image build, then `boot-modes.sh`** in all modes (bios, uefi, uefi-secureboot, cdrom,
   cdrom-uefi, two-stick).
2. **New `toram` mode in `boot-test.py`:**
   - p1 is unmounted;
   - `/cdrom` is tmpfs and holds only `casper/` and `.disk/`;
   - the stick backup and restore entries still find the stick;
   - pulling the stick (detaching the QEMU drive) leaves a working shell and SSH;
   - the RAM used by the tmpfs is recorded.
3. **Low memory:** `toram` in a 1.5 GB guest falls back to the stick and boots.
4. **zram:** `swapon --show` lists zram0 only, in every mode. Add a guest disk carrying a swap
   partition to prove it is left off.
5. **Hardware:** BackShot1 on the A100 from the new image, then one `toram` boot with the stick
   pulled after boot.

## Steps

| Step | What | Where |
|---|---|---|
| S1 | `live_medium` in `bko-stick-lib`; console and key-access use it | `stick/layer/` |
| S2 | `toram` menu entry + the `copy_live_to` patch in the appended cpio | `make-img.sh` |
| S3 | zram-generator + config; swap assertion in boot tests | layer, `boot-test.py` |
| S4 | `toram` and low-memory boot modes; RAM copy size measured | `boot-modes.sh`, `boot-test.py` |
| S5 | Full image round + ImgTest2All, then the hardware checks | farm, A100 |
| S6 | R5: RAM copy at boot, `bko-holt stick` fallback, pending writes, boot test | `key-access`, `holt/src/stick.rs`, `boot-test.py` |

S1 must land before S2's entry is offered. S6 waits for the X13 session's `find_disks` fix in the stick tools. S3 is independent of both. Source changes run at
High effort.

## What S6 built

- **R5a**, `key-access`: while it has the partition mounted (read-only,
  once), `copy_config` copies `backotter/stick.json`, `settings.json`
  (and `settings.toml`, an older stick's, since holt-json.md's open
  question 4) and
  each install-ID directory's `system.json`, `system.prev.json` and their
  `.sha256` (the first 64 by name) into a new 0700 directory, put in place
  whole as `/run/backotter/config/`, every file 0600.  Each file keeps
  `bko-holt stick`'s limit (64 KiB, 64 MiB for the system files); a file
  over it is left out and logged.  The whole copy is held to a quarter of
  `MemAvailable`: every machine's `system.json` first, then the previous
  ones, and anything left out makes `source.json`'s `complete` false.
  `source.json` (format `backotter-config-copy`): `partuuid`,
  `fat_serial`, `label` (blkid, low-level probe), `image_id` (the marker),
  `copied`, `complete`, `bytes`.  A failed copy leaves none and says so; the
  SSH keys go on as before.
- **R5b**, `bko-holt stick` (`stick.rs`): the stick first, always.  When the
  stick this system was started from can't be read (no partition where
  /cdrom or `live-media=` says, or, found by `live_media`, a partition that
  isn't the marker's), the copy is read the same way (`read_config` over a
  `Store`: fatfs's `Volume` or `RamDir`), and the document says
  `config_from` `ram_copy`, with `ram_copy` (source.json's fields),
  `boot_disk` and `config.dev` null, and the note `config_from_ram_copy`
  first.  The copy is refused (`damaged`) unless its directory is this
  user's and no one else may write it, and its source.json names the
  marker's image, serial and label; no file is read through a link.  A
  normal boot (the stick at /cdrom) never falls back.  Golden
  `holt/tests/fixtures/stick-json/ram-copy.json`.
- **R5c**: the stick tools (`bko-stick-backup`, `-restore`,
  `bko-realworld-1a`) all need the stick (`find_stick` stops with "plug
  that stick in again"), and none writes to the config partition without
  it.  bko-rescue's restore log and bug reports: with `config_from`
  `ram_copy`, or the stick's partition gone since bko-rescue read it (it
  starts at boot, the stick in) while the copy made at boot is there,
  nothing is mounted; a copy goes to `/run/backotter/pending/`,
  at its path on the partition, and the screen says the stick isn't
  plugged in and where the copy is.  Saving it when the stick comes back
  is left: bko-rescue has no hook for a plugged-in stick yet.
- **R5d**: boot modes `bios-toram-repo`, `uefi-toram-repo`,
  `uefi-secureboot-toram-repo` (`boot-test.py --toram --repo-disk`).  The
  stick's overlay gets machine `REPO_ID` (its system.json names a local
  repository); a 256 MiB ext4 disk holds a rustic-bko backup made by the
  image's own rustic-bko.  `linux/ramcopy-checks.sh` (stick in): the copy
  at boot, nothing of the partition mounted, `stick --json` from the stick.
  The stick is pulled, the disk plugged in by QMP as a USB disk, and
  `linux/toram-repo-checks.sh`: `stick --json` from the copy with the
  machine, no vfat mount and no BACKOTTER partition, and the backup
  restored with rustic-bko from that disk with no stick, its files
  compared.  A whole-machine restore (`bko-holt load` of a layout from the
  copy onto a disk) with no stick isn't in it: it needs a dumped machine
  and its backup on the second disk, which no harness piece makes yet.

## Leftovers plan (2026-12-09, approved by the user 2026-12-09; L2-L6 done 2026-12-09, L7 and L8 checked)

What S1-S6 left behind, as steps L1-L9. Code changes are made by High-effort Opus agents.
Only L2's bko-rescue change gets an adversarial review: it is the only one that writes to the
stick. Restore output is untouched throughout. No step needs the farm claim: each runs single
cells or `--test` images under `cmp-run.sh` reservations, spread with `pick-host`.

### L1. The Gigastone stick's test line (needs the user)

On 2026-12-07 the A100 run added `set bko_entry=bko-rescue-toram` to the first line of the
stick's ESP `boot/grub/grub.cfg`, so that GRUB would boot "run from RAM" by itself.

- The user plugs the stick into the Thinkpad.
- Over SSH: mount p2 read-write, delete that one line, and check the file matches the same file
  in round-20261207a's image (`cmp`). Then unmount.
- Alternative: re-flash the stick with the next round's image.

### L2. Pending files go to the stick when it comes back (R5c)

Today, with the stick gone, bko-rescue keeps restore logs and bug reports in
`/run/backotter/pending/`, and nothing offers them back.

- bko-rescue checks for the stick on each screen redraw and at most every 5 s. It looks for a
  BACKOTTER partition whose FAT serial and label match `/run/backotter/config/source.json`.
  It checks `/sys/block` only and mounts nothing.
- When it finds one and pending files exist, it offers "Save N files to the stick". On yes, it:
  - mounts the partition read-write for that write only;
  - writes each file to its own path under `backotter/`, by temp-then-rename;
  - unmounts;
  - deletes the pending copies only after the unmount succeeds.
- If a file of the same name already exists on the stick, it is kept and the new file gets a
  `-N` suffix. This also fixes the low finding about `keep_pending`'s `create_new`.
- A stick with another serial is never written. Its notice says so.
- **Tests:**
  - rescue unit tests for: same stick, other stick, a name clash, a failed mount (pending files
    kept), and a failed unmount (pending files kept);
  - boot-test: the toram-repo modes plug the stick back in via QMP and check that the files
    land on p3 and `pending/` empties.

### L3. Order key-access before the console

- `backotter-key-access.service` gets `Before=getty@tty1.service serial-getty@ttyS0.service`.
  bko-rescue never starts before the RAM copy exists.
- To keep sshd from waiting on the copy (a low finding from the review), the unit installs the
  keys first and copies the config second. The copy is still capped at MemAvailable/4 and in
  practice takes under 1 s.
- **Test:** a boot-test check compares the journal times: key-access finishes before
  getty@tty1 starts.

### L4. The review's other low findings

- **`complete` in source.json:**
  - `stick.rs` treats a missing or non-boolean `complete` as false, and adds the
    `ram_copy_incomplete` note;
  - key-access writes the boolean as it does now.
- **Notes for machines left out of the copy:**
  - key-access records them in source.json (`left_out: [{name, why}]`);
  - `bko-holt stick` turns them into the same `machines_over_limit` and
    `machines_not_install_ids` notes the stick itself would give;
  - holt-json.md and holt_schema.py are updated to match.
- **`boot-test.py`:** refuse `--repo-disk` with `--arch arm64` on an amd64 host, with a clear
  message.
- **The stale `dev` from before R3:** bko-rescue checks that the partition at `dev` has the
  FAT serial it recorded before it mounts. This covers the case where the RAM copy is
  missing.

### L5. The round and ImgTest2 boot the run-from-RAM modes

- The image round's Linux boot check and ImgTest2's `img:linux` cell gain `uefi-toram` and
  `uefi-toram-repo`, about 2 minutes more each. The other toram modes stay in `boot-modes.sh`
  for by-hand runs.
- This re-keys `img:linux`, so its next run is fresh. It does not change `stic` digest inputs.

### L6. BackShot1 harness

- **`bs1-restore`:** skip made-up block devices, as `real_disk` does in bko-stick-lib, so
  zram0 is no longer logged as a bystander.
- **`backshot1 release-drive`:** unmounts every mount of mybig512 on the machine and says
  when it is safe to pull. The 2026-12-07 run pulled the drive while phase1 still had it
  mounted at `/mnt/bs1-backup`, and XFS shut down. The README tells you to run it before any
  "unplug the drive" step.
- **`backshot1 to-stick --no-drive`:** reboots into the stick by efibootmgr when the drive
  is unplugged, as was done by hand on 2026-12-07.

### L7. illumos: the owed `oi2610+img` cell

- In run t2i-20261207T1213-384e on chopin, the cell ended as HARNESS (exit 1) after 18.6 gm.
- First, check whether the OpenIndiana session already reran or fixed it (b14a7e18 touched
  oi2610's RAM sizes after that run).
- If not, a High-effort fixer finds the cause from the cell's records, fixes the harness, and
  reruns that one cell with `--harness-stop 4`.

### L8. The HoltTest2 run set aside on 2026-12-07

- Run t2h-20261207T0929-b8bc (HoltTest2, 20 cells due, copy c9e1d6e) had been stopped by
  SIGTERM. To let its own run start, the S5 workflow wrote a `report.txt` into its folder.
- Find the session that started it (from its copy commit c9e1d6e and the session list) and
  tell it.
- If no live session owns it, leave it as it is: the report claims no result, and the
  cells will come due again in a later HoltTest2.

### L9. No QEMU whole-machine restore without the stick

R5d restores files from a second disk in QEMU. The whole-machine restore with no stick passed
on the A100 (2026-12-07). Recommend: nothing more; BackShot1 covers it.

### Order

- **One agent:** L3, then L4, then L2. They share key-access, `stick.rs` and rescue/, so they
  run one after another, and a `--test` image's boot-modes run proves all three.
- **In parallel:** L5 and L6 (stick/ and testvm/), and the L7 and L8 checks.
- **Then:** commit, sync the hosts (only with no farm claim held by another owner, naming the
  hosts), promote bko-holt (L4 changes `stick.rs`) and run one image round. L1 can go any time
  the user is at the Thinkpad.

### What L3, L4 and L2 built (2026-12-09)

- **L3:** `backotter-key-access.service` has `Before=getty@tty1.service
  serial-getty@ttyS0.service serial-getty@ttyAMA0.service` (ttyAMA0: the
  arm64 image's serial console) and `TimeoutStartSec=180` (a oneshot has
  no start limit by default: a hung mount or copy would keep the consoles
  from starting).  `key-access` reads the keys and host key
  first, puts the user, its sudo and the host key in place and queues
  sshd's start (`--no-block`), then makes the copy, unmounts, and only
  then waits for sshd and writes `remote-access`.  A failed key step no
  longer skips the copy (the unit still fails).  `checks.sh`'s
  `key-access-before-console` (every Linux mode) compares PID 1's journal
  entries: key-access's start job done before the first entry of
  getty@tty1, serial-getty@ttyS0 and serial-getty@ttyAMA0 (at least one
  of them seen).
- **L4:** `stick.rs` reads only `"complete": true` as complete (missing or
  not a boolean: `ram_copy_incomplete`).  `key-access` writes `left_out`
  (`[{name, why}]`, `not_install_id` or `over_limit`, at most 100, names
  cut to 64 characters, UTF-8), and `bko-holt stick` turns it into the
  stick's own `machines_not_install_ids` and `machines_over_limit` notes,
  same words; holt-json.md says so, and holt_schema.py checks that a
  document read from the copy has `config_from_ram_copy` first and
  `ram_copy_incomplete` exactly when `complete` isn't true (fixture
  `stick-invalid/07`).  `boot-test.py --repo-disk` refuses an image of
  another architecture than the host (both ways, not only arm64 on
  amd64: either way the image's rustic-bko can't run here).  bko-rescue
  reads partition N's FAT serial and labels off `dev` when it reads the
  stick's document (Linux, not from the copy); before a write there it
  reads them again, and a partition that differs, or can't be read, is
  treated as the stick gone: the file waits in pending/, nothing mounted
  (a partition read at start with no label: its serial alone).
  None read at start (other platforms, or nothing readable): no check,
  as before.
- **L2:** `rescue/src/app/pending.rs`.  Before each screen but the first,
  at most every 5 s, while files wait (not in a dry run, nor while a
  restore runs), bko-rescue lists the partitions in `/sys/block` and
  reads each one's FAT boot sector and root directory label off the
  device (no mount).  The stick is the partition whose serial and label
  are source.json's (else the ones read at start).  It asks "Save N files
  to the stick" once each time that stick is plugged in; a BACKOTTER
  partition with another serial gets a notice (once while it is in) and
  is never written; two with the stick's serial, neither.  The save
  checks the partition again right before the mount (the stick may have
  been swapped while the question was up) and right after it (by reading
  the mounted device's serial and label; a mismatch is unmounted
  unwritten), and isn't made, nor offered, while a stick tool holds
  `stick_lock` (`/run/backotter/stick.lock` in /proc/locks, as the
  console checks it).  It mounts read-write for it only, writes each file by a temporary
  `.NAME.tmp` renamed into place, a name already there kept (the new one
  `-1`, `-2`, ... before its first dot, at most 99), unmounts, and deletes
  the waiting copies only after the unmount succeeded; a failed mount or
  unmount keeps them all.  It prunes nothing on the stick (a default
  taken).  `keep_pending` gives a name already waiting the same `-N`.
  `bko-rescue --save-pending` does the same without asking (exit 0: all
  saved, or nothing waits).  boot-test's toram-repo modes seed a log and
  a report in pending/ (`pending-seeded`, `pending-waits`: exit 1 with
  the stick out), plug the stick in again by QMP (`replug_stick`: its
  drive if QEMU kept it, else its overlay as a new node, `stickdev2`),
  and `linux/replug-checks.sh` checks the serial, the save, the files on
  p3, no temporary file, pending/ empty and nothing mounted.

## Restore memory (measured 2026-12-14/15)

How much RAM a whole-machine restore needs, and so how small a machine can restore while
the image runs from RAM (R3) with zram (R4). The largest backup measured is a real
BackShot1 machine's: Bazzite 44 on the A100 (run `bazzite-44-20261117-175231`, read from
Bigfoot's REST server): 1.12 million files, the most of any a100 or x13 run on the server.

### Results

The archiver alone, on a farm host (Ryzen 5 5600H, 12 threads; Chopin, and Cinqcent for
debian13 and mint22), restoring the snapshot to an SSD directory as `bko-holt load`'s
restore stage runs it. "Smallest cap" is the smallest cgroup `memory.max` under which the
restore still ends with exit 0 and no OOM kill (to 32 MiB; the failing cap below it in
brackets).

| backup | files | snapshot | repo | tool | anon peak | smallest cap | wall (uncapped) |
|---|---|---|---|---|---|---|---|
| debian13 (guest) | 32,641 | 879 MiB | 481 MiB | rustic-bko | 431 MiB | not bisected | 3.5 s |
| | | | | restic-bko | 234 MiB | not bisected | 4.9 s |
| mint22 (guest) | 524,259 | 7.2 GiB | 3.3 GiB | rustic-bko | 633 MiB | 884 MiB (856) | 31 s |
| | | | | restic-bko | 423 MiB | 604 MiB (576) | 48 s |
| garuda (guest, its snapper snapshots too) | 3,206,785 | 92.3 GiB | 7.5 GiB | rustic-bko | 805 MiB | 928 MiB (896) | 75 s |
| | | | | restic-bko | 365 MiB | 492 MiB (464) | 81 s |
| Bazzite 44, A100 (real, REST) | 1,123,768 | 58.9 GiB (17.5 GiB written) | 7.0 GiB | rustic-bko | 840 MiB | 1,072 MiB (1,048) | 283 s |
| | | | | restic-bko | 541 MiB | 616 MiB (592) | 284 s |

bko-holt and its whole tree: `bko-holt load` of the Bazzite backup, every stage
(partition to close), inside the Linux rescue image (`backotter-live-linux-dev.20261214.846a1f2`,
the host's pinned --test image, the same squashfs as the release) booted in QEMU (UEFI,
Secure Boot) onto a blank 512 GB disk, the repository on a second disk. "toram" is the
run from RAM entry: casper's copy is 854 MiB of tmpfs. bko-holt's own peak (VmHWM) was
10 MiB in every run (at most 19 MiB summed while its `atimes-back` helper runs beside
it); the tree's peak is the archiver's plus that.

| RAM | CPUs | boot | /run | after boot, available | result | wall | tree anon peak | tree RSS peak | lowest available | zram: stored, held |
|---|---|---|---|---|---|---|---|---|---|---|
| 6 GiB | 8 | toram | 10 % | 4,442 MiB | PASS | 380 s | 982 MiB | 1,002 MiB | 3,141 MiB | 0 |
| 6 GiB | 2 | toram | 10 % | 4,529 MiB | PASS | 291 s | 660 MiB | 681 MiB | 3,568 MiB | 0 |
| 4.5 GiB | 2 | toram | 10 % | 3,000 MiB | PASS | 458 s | 682 MiB | 702 MiB | 2,078 MiB | 956, 940 MiB |
| 4 GiB | 2 | toram | 10 % | 2,527 MiB | FAIL: /run full | 423 s | 677 MiB | 697 MiB | 1,553 MiB | 962, 945 MiB |
| 3 GiB | 2 | toram | 10 % | 1,499 MiB | FAIL: /run full | 555 s | 682 MiB | 702 MiB | 622 MiB | 1,136, 972 MiB |
| 2 GiB | 2 | toram | 10 % | 681 MiB | FAIL: /run full | 580 s | 495 MiB | 497 MiB | 42 MiB | 934, 896 MiB |
| 2.5 GiB | 2 | toram | 1 GiB | 1,171 MiB | PASS | 603 s | 640 MiB | 651 MiB | 318 MiB | 1,178, 985 MiB |
| 2 GiB | 2 | toram | 1 GiB | 677 MiB | PASS (barely) | 619 s | 621 MiB | 623 MiB | 3 MiB | 928, 896 MiB |
| 2 GiB | 2 | stick | 1 GiB | 1,524 MiB | PASS | 405 s | 683 MiB | 703 MiB | 613 MiB | 360, 139 MiB |
| 1.5 GiB | 2 | toram | 10 % | 186 MiB | FAIL: OOM kill (restore) | 472 s | 178 MiB | 184 MiB | 0 | 683, 678 MiB |
| 3 GiB | 2 | toram | 10 % | 1,508 MiB | PASS (fixed bko-holt; /run peak 22 MiB) | 517 s | 663 MiB | 682 MiB | 626 MiB | 1,053, 979 MiB |
| 2 GiB | 2 | toram | 10 % | 679 MiB | PASS, barely (fixed bko-holt; /run peak 22 MiB) | 665 s | 594 MiB | 596 MiB | 1 MiB | 936, 908 MiB |
| 2 GiB | 2 | stick, low RAM (`bko.lowmem`) | 10 % | 1,529 MiB | PASS (LR6; Clementi; /run peak 22 MiB) | 277 s | 769 MiB | 730 MiB | 600 MiB | 194, 127 MiB |
| 1.5 GiB | 2 | stick, low RAM (`bko.lowmem`) | 10 % | 1,026 MiB | PASS (LR6; Clementi; /run peak 22 MiB) | 291 s | 545 MiB | 630 MiB | 215 MiB | 225, 141 MiB |
| 2 GiB | 2 | stick, automatic low RAM (the top "Restore this PC", `bko.lowmem=auto`) | 10 % | 1,527 MiB | PASS (AL5; Clementi; /run peak 22 MiB) | 254 s | 620 MiB | 640 MiB | 741 MiB | 189, 132 MiB |

("/run 1 GiB": remounted that size before load, to see what memory alone allows. RAM is
QEMU's `-m`; the kernel's MemTotal is 170-310 MiB less. "Fixed bko-holt", the last two
rows (2026-12-15, Chopin): bko-holt built from beb46402 (fix 1 below), static, run from
the repository disk instead of the image's own (`inimage.sh --holt`), the image and
everything else unchanged; its plan's restore and boot stages ran the new gzipped list
and the piped comparison. `atimes.before.gz` was 23,082,824 bytes, 9.4 times smaller
than the old `atimes.before` (216,963,389), about 20 bytes a restored file; /run (282 and
188 MiB) peaked at 22 MiB in both runs, and nothing was OOM-killed. "Low RAM", the
last two rows (2026-12-15, boot-menu.md LR6): the image's low-RAM mode, as Other Options
> "Restore this PC (low RAM)" boots it (`inimage.sh --lowmem`: from the stick,
`bko.lowmem` on the serial entry's command line), in a `--test` image built from main
91b6ac3d (`backotter-live-linux-dev.20261215.91b6ac3-amd64.img`, its own bko-holt built
from the same commit, not promoted), on Clementi (Ryzen 7 255, so the walls are not
Chopin's). zram0 was all of MemTotal (1,875 and 1,371 MiB, against half before);
load ran under the image's own `lowmem_cap`, as bko-stick-restore runs it:
`BKO_ARCHIVER_THREADS`, `GOMAXPROCS` and `RAYON_NUM_THREADS` 2, CPUs 0-1 (with 2 CPUs
nothing to pin), and rustic-bko had at most 13 OS threads. Nothing was OOM-killed;
1.5 GiB, OOM-killed under toram, restores from the stick with 215 MiB to spare.
"Automatic low RAM", the last row (2026-12-15, boot-menu.md AL5): the top "Restore this
PC" itself (`inimage.sh --default`: its command line as built, `toram bko.lowmem=auto`,
with `bko.restore` blanked so that load is run by hand), in a `--test` image built from
main 0e8ceca3 (the edge at 3.0 GiB of MemTotal; `backotter-live-linux-dev.20261215.0e8ceca-amd64.img`,
its bko-holt built from d4a2e470, holt/ the same, not promoted), on Clementi. The initrd
saw 1,920,248 KiB of MemTotal, skipped the RAM copy and left the mark (/cdrom iso9660 on
the stick); zram0 1,875 MiB (all of MemTotal), load under `lowmem_cap` ("automatic: under
3.0 GiB of RAM": 2 threads, CPUs 0-1, at most 13 OS threads), no OOM kill. The same
backup and host as LR6's 2 GiB row, which booted `bko.lowmem` by hand: 23 s faster, 149
MiB less anon at the peak and 141 MiB more available at the lowest, run-to-run noise as
much as anything, since the two boots end in the same mode.)

What the runs show:

- **The archiver is the memory peak; bko-holt is not.** bko-holt itself stays near
  10 MiB. Of its other steps only the boot stage's `find | sort` of every restored path
  (the atimes check) is sizable: about 240 MiB of anon for 1.1 million files.
- **The archiver's memory grows with its threads.** rustic-bko (0.12.0+backotter.8, the
  same build on the hosts and in the image) on the same backup: 660 MiB with 2 CPUs,
  982 MiB with 8, 840 MiB on the 12-thread host. Its dry run (index and trees, no file
  data) peaks at 319 MiB. restic-bko needs one half to two thirds of rustic-bko's anon on
  the big backups (dry run 208 MiB), but load runs rustic-bko.
- **Before 2026-12-15 the binding limit was /run, not memory.** load kept two lists of every
  restored path with its atime (`/run/bko-holt/atimes.before` and `atimes.after`) in
  /run, which the image mounts as tmpfs at 10 % of RAM. For 1.1 million paths they are
  414 MiB together, so the boot stage fails ("sort: write failed ... No space left on
  device") below about 4.3 GiB of RAM, after a complete restore stage (at 2 GiB the
  full /run cut the run's own records short too). The lists stay in /run after load
  ends. /tmp and the overlay root are 50 % of RAM. *Fixed in bko-holt 2026-12-15 (fix 1
  below): one list, `atimes.before.gz` (`gzip -1`, about 12 times smaller on a real
  root, 4.4 times at worst), and the after list only in a pipe. Measured in the image
  (the last two rows): the list is 22 MiB for Bazzite (9.4:1), and the same restore that
  failed at 3 and 2 GiB with the stock /run now passes at both; memory is the limit
  again, and 2 GiB toram is at its edge (1 MiB available at the lowest).*
- **zram helps the archiver, not the RAM copy.** Without toram, zram held 360 MiB of
  swapped memory (the archiver's anon, the /run lists) in 139 MiB (2.6:1; sampler.py's
  probe of rustic-bko's anon estimated 2.3:1 on garuda and on Bazzite). With
  toram, under pressure the kernel swaps casper's tmpfs copy into zram, and that is
  squashfs, already compressed: 900-1,180 MiB stored in nearly as much (1.0-1.2:1). It
  keeps the system alive at 2 GiB, slowly (619 s against 291 s), but buys almost no room.
- **A cap needs the anon plus some cache.** The smallest passing cap is the anon peak
  plus 75-250 MiB for the page cache of what is being written, and near it a restore
  runs two to three times slower (Bazzite, rustic-bko at 1,072 MiB: 678 s against 283 s).
- **Uncapped memory.peak is page cache.** On the host it was 34 GiB for Bazzite; in the
  image the kernel writes back and drops it as needed, so it never limited a run.

### Method

- testvm/restmem/restmem.sh (host runs): `repo` backs up a farm guest's image, mounted
  read-only, with rustic-bko; `fetch` copies a BackShot1 run's repository from the REST
  server with GETs only (rest-mirror.py, every file's SHA-256 checked against its name)
  into an ext4 image on the SSD; `restore` runs the archiver with load's argv (rustic-bko)
  or the nearest (restic-bko), as root, in a transient systemd scope with
  MemorySwapMax=0, sampling the cgroup's memory.stat every 0.2 s and GNU time's maximum
  RSS; `bisect` finds the smallest MemoryMax that still completes. Targets on the SSD,
  so their page cache can be written back and dropped as on a real disk.
- testvm/restmem/inimage.sh (in the image): boots the host's pinned Linux image behind a
  qcow2 overlay whose menu default is patched to the run from RAM serial entry (or not,
  for "stick"), with a blank target of the source disk's size and the repository disk;
  img-boot.py starts sshd with a per-run key; inimage-inner.sh runs `bko-holt load
  layout.json --map nvme0n1=/dev/vdb --erase --only-disk --repo --snapshot
  latest:/mnt/bs1-src --no-nvram --commit` (bs1-restore's argv; the image's bko-holt, or
  with `--holt FILE` that one, copied onto the repository disk) in a systemd scope and
  samples every 0.5 s: the scope's anon, file and shmem, each process's VmRSS and
  VmHWM, MemAvailable, swap and zram0's mm_stat, and /run's use.
- `inimage.sh --lowmem` (2026-12-15): the low-RAM entry's boot, from the stick with
  `bko.lowmem` (the serial entry's `console=tty0` patched to it in the overlay, since the
  low-RAM entry itself has no serial console); inimage-inner.sh then runs load under the
  image's `lowmem_cap` and records what it applied (lowmem.log), the archiver's
  environment and CPUs (archiver-env.txt) and its thread count in each sample
  (inimage.tsv's `arch_threads_max`).
- `inimage.sh --default` (2026-12-15, boot-menu.md AL5): the top "Restore this PC"
  itself, its command line as built (`toram bko.lowmem=auto` and a `--test` image's
  serial console) but for `bko.restore`, blanked in place so that the console shows its
  menu; the initrd decides as on a real PC of that size, and inimage-inner.sh runs load
  under `lowmem_cap` when the image is in low-RAM mode by either way (`bko.lowmem` or
  the mark, which it records as lowmem-mark).
- All on Chopin and Cinqcent (LR6's and AL5's low-RAM rows: Clementi) under `cmp-run.sh --reserve-ssd`; records in
  `~/backotter-work/restmem/<run>/` on each host (results.tsv, bisect.tsv, inimage.tsv
  and every run's samples).

### Conclusion

The image takes about 1.3 GiB of a toram machine before the restore starts (the 854 MiB
copy and about 450 MiB of system), about 350 MiB booted from the stick. Then the restore
needs the archiver's anon (above), page cache to write through (the kernel takes what is
left), and, before 2026-12-15, /run room for load's two path lists: about 390 bytes a
restored file, in a /run of 10 % of RAM, so RAM of at least 3.9 KB a file, toram or not.
Since then load keeps one gzipped list (fix 1): about 16 bytes a file at the 12:1
measured on a real root, 45 at the worst case's 4.4:1, so /run is no longer the limit
and the "/run big enough" columns hold as they are: measured for Bazzite on
2026-12-15, the stock 10 % /run, 3 GiB toram PASS (626 MiB available at the lowest) and
2 GiB toram PASS with 1 MiB to spare, the list 22 MiB (about 20 bytes a file, 9.4:1).

| backup | archiver anon | path lists (before the fix) | path list since 2026-12-15 (estimate) | before the fix (toram or stick) | /run big enough: toram | /run big enough: stick |
|---|---|---|---|---|---|---|
| small (30 k files, 1 GB) | 230-430 MiB | 12 MiB | about 0.5-1.5 MiB | 2 GiB toram, 1.5 GiB stick | same | same |
| medium (0.5 M files, 7 GB) | 420-650 MiB | about 190 MiB | about 8-22 MiB | 2.5 GiB (a 2 GiB /run is just too small) | 2.5 GiB | 2 GiB |
| large (1.1 M files, 60 GB: Bazzite) | 540-980 MiB | 414 MiB | about 17-47 MiB | **4.5 GiB** (4 GiB fails) | **2.5 GiB** (2 GiB barely) | **2 GiB** |
| very large (3.2 M files: garuda) | 370-810 MiB | about 1.2 GiB | about 50-140 MiB | about 12 GiB | 3.5 GiB | 3 GiB |

The bold figures are measured end to end in the image ("/run big enough": remounted at
1 GiB, the lists still in RAM; the toram one measured again with the stock /run and the
fixed bko-holt, 2026-12-15: 2 GiB passes as barely as it did with /run at 1 GiB); the
others are estimates from the archiver's host figures, the image's own use and the
lists' size. Lists kept on the target's disk would
take their size off the last two columns.

- **Minimum RAM for a toram restore** (official minimum: 3.5 GiB, "Decided" above): 2 GiB for a small backup, 2.5 GiB for a medium
  one, and 2.5 GiB for a 1.1-million-file machine since fix 1 (before it 4.5 GiB,
  because of the /run lists): 3 GiB restores Bazzite with the stock /run with 626 MiB to
  spare; 2 GiB does too, but with 1-3 MiB to spare and over twice as slow.
- **zram's headroom:** about 2.5:1 on the archiver's anon, so it holds a few hundred MiB
  of it in under half that on a 2-3 GiB machine. Under toram it mostly holds the RAM
  copy instead, which is squashfs and doesn't compress (1.0-1.2:1): it then keeps a
  restore at the edge alive, slowly, but adds almost no room.
- **When the stick is needed:** casper falls back to the stick only when the copy itself
  doesn't fit (`MemFree + Cached` under about 850 MiB: a machine under about 1.2 GiB).
  That is too late for a restore: at 1.5 GiB the copy fits and the restore is
  OOM-killed; at 2 GiB a large backup only just survives, even with /run big enough. A machine under 2.5 GiB should
  restore booted from the stick (no toram) and keep the stick in; booted from the stick
  a large backup restores in 2 GiB with 600 MiB to spare (measured with /run at 1 GiB;
  since fix 1 the stock /run holds the list). The menu's low-RAM entries (boot-menu.md,
  "Other Options and the low-RAM entries": from the stick, 2 archiver threads, zram all
  of RAM) restore Bazzite with the stock /run at 2 GiB (600 MiB to spare) and at 1.5 GiB
  (215 MiB), measured 2026-12-15 (LR6, the table's last two rows). Since then those
  entries are gone: the top two switch to that mode by themselves under 3.0 GiB of
  `MemTotal` (first 2.5 GiB; the user moved it, with the 3.5 GiB minimum; boot-menu.md,
  "Automatic low-RAM mode"): measured 2026-12-15 (AL5, the table's last row), the top
  "Restore this PC" at 2 GiB switched by itself and restored Bazzite with 741 MiB to
  spare.

Fixes worth making (not made here: bko-holt and the image's menu, for the user):

1. **bko-holt load: the atimes lists out of /run.** `/run/bko-holt/atimes.before` and
   `atimes.after` (every restored path and its atime) are 414 MiB for Bazzite, more than
   a 4 GiB machine's /run, so the boot stage fails after a complete restore; they also
   stay in /run after load ends. Kept on the target's own disk (or compared as a stream)
   they would cost no RAM; on /tmp (50 % of RAM) they would at least fit.
   **Done 2026-12-15** (commands.rs `atimes_cmd_in`): the before list is kept
   `gzip -1`ed in /run (`atimes.before.gz`, written to a `.part` and renamed under
   pipefail), and the after list goes from `sort` to `comm` through a pipe, never a
   file. The target's disk was ruled out (restore fidelity), /tmp or a tmpfs of
   bko-holt's own only moves the wall, and the stick's partition isn't always there.
   gzip's ratio on cinqcent's Debian root (4.79 M paths, 525 MB): 12.1:1 at -1 (2.5 s),
   14:1 at -6, 15:1 for zstd -3 (not on every host); random atimes, the worst case,
   4.4:1. **Measured 2026-12-15** in the image with the stock /run: Bazzite at 3 GiB
   toram PASS (517 s), at 2 GiB PASS with 1 MiB to spare (665 s); /run peaked at 22 MiB,
   the list 22 MiB (9.4:1) (the table's last two rows).
2. **The toram entries' threshold:** fall back to the stick under about 2.5 GiB (the
   copy plus about 1.5 GiB), not only when the copy doesn't fit.
   **Done 2026-12-15** (boot-menu.md, "Automatic low-RAM mode"; the user): the top
   two entries carry `bko.lowmem=auto`; under 3,145,728 KiB (3.0 GiB; first built at
   2,621,440 KiB, moved by the user the same day with the 3.5 GiB minimum) of `MemTotal` the initrd
   copies nothing, marks `/run/backotter-lowmem` and casper runs from the stick, in
   low-RAM mode (2 archiver threads, zram all of RAM, the console says so). The
   low-RAM menu entries and the hint are gone. **Tested 2026-12-15** (boot-menu.md,
   AL5): uefi-default-restore-2g and -4g PASS, and Bazzite from the top entry at 2 GiB
   PASS in low-RAM mode (the table's last row).
3. **The archiver's threads on a small machine:** rustic-bko's anon grew from 660 MiB
   with 2 CPUs to 982 MiB with 8 (about 50 MiB a CPU); fewer restore threads when RAM is
   short would lower the peak. **Done** in low-RAM mode (boot-menu.md, LR1 and LR2:
   2 threads, the run pinned to 2 CPUs), which the top entries switch on by themselves
   under 3.0 GiB of `MemTotal` since fix 2.

## Open questions (recommendations first)

- **Q1.** Is "run from RAM" the default entry? **No:** it adds the copy time (10-60 s,
  depending on the stick) and about 1 GB of RAM. Offer it as entry 2.
  **Reversed by the user 2026-12-11** (docs/design/boot-menu.md): the top-level
  "Restore this PC" and "Back up this PC" boot with `toram`; casper falls back to the
  stick when the copy doesn't fit, and the console says which happened. Advanced runs
  from the stick, and "BackOtter menu (run from RAM)" moves to Advanced > Something else.
  Since 2026-12-15 Advanced's entries are right in Other Options, and the top two run
  from the stick by themselves under 3.0 GiB of `MemTotal` (boot-menu.md, "Automatic low-RAM mode").
- **Q2.** zram size cap. **Half of RAM, at most 8 GB.**

## Not covered

- **Cutting firmware, drivers, packages or kernel modules.** Decided against (see above).

### Outcome of L2-L8 (2026-12-09)

- **L2-L6 done:** committed 2026-12-09 (code 83796e3f, harness 2e0b373b). A --test image
  (bko-holt and bko-rescue built from the clean tree) passed all 18 Linux boot modes, including
  key-access-before-console, pending-waits, stick-back, save-pending and pending-on-stick.
  Not yet run on hardware; the next image round carries them.
- **L7:** `holt:oi2610+img` already PASSed after the fix (b14a7e18): run t2h-20261208T1654-b25b-img
  on Chopin, 17 GiB reserved, peak 14.7 GiB, RESULT PASS. The Mac's ledger lacks the row (linux-og
  ran it); bringing it over needs `merge-controller-state` and the user's OK. No rerun needed.
- **L8:** run t2h-20261207T0929-b8bc was stopped on purpose by its own session
  (4ea2766e-84b4-41bb-baa0-2204e942ae91, idle since 2026-12-08); its scheduled resume task is gone.
  The run folder is left as it is; for the user to decide.

