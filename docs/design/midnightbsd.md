# MidnightBSD 4: feasibility and plan

2026-12-12. A feasibility study for adding MidnightBSD 4 to bko-holt's
supported OSes, as a fourth member of the FreeBSD family after FreeBSD,
HardenedBSD and GhostBSD. The conclusion is that support is feasible and
mostly cheap.

Status 2026-12-27 (os/midnightbsd): unattended ufs and zfs guests exist for
4.0.5 and for 4.1.0. No stock install of "4.1.0" installs 4.1.0 ("The
mirror's 4.1.0 folder", below), so the 4.1 guests are 4.0.5 guests upgraded
from source ("4.1 guests by source upgrade", below). M1 PASSes on all four:
bko-holt, rustic-bko and restic-bko run. In 4.1, prowld(8) is installed but
off, and process 1 is still `init`. G4 is done: bko-holt accepts MidnightBSD 4
("bko-holt support", below). `bko-holt dump` PASSes on both 4.1 guests ("The
first real dumps", below), and both came back whole from a restore ("The restore
test", below). The user approved
that result on 2026-12-27, so G6 is done. G7, the hardware run, PASSed on the
X13 on 2026-12-28, with UFS ("The run's result", below), and with ZFS the same
night: 48,458 files, 0 unexpected, with the rustic-bko that has the flag fix
(below).

MidnightBSD is a desktop-oriented FreeBSD derivative. 4.0 was released on
2025-12-15 for amd64 and i386, built on FreeBSD 13-STABLE, with OpenZFS in
base. The 4.0.x point releases ran to 4.0.9 (2026-11-19), and 4.1.0 came
out on 2026-12-12. 4.1 adds prowld(8), a service manager that can run as
process 1 with an rc.d fallback, and a new mport(8) that records shared
libraries. MidnightBSD has its own package manager, mport(8), and its own
ports tree, mports. It has no live system. Its FreeBSD base, 13, is past
its end of life.

## Download (2026-12-13)

- **Release.** 4.1.0, the user's choice over 4.0.9 (2026-12-12). The
  support row stays `MidnightBSD 4`.
- **The EULA.** An `EULA` file sits beside the ISOs on the mirror. It denies
  the right to download or use compiled releases to people in
  jurisdictions that require OS age verification, unless they meet those
  laws themselves. Its list of such places is not published yet. The user
  OKed the download (2026-12-12). A copy is kept beside the ISO.
- **The ISO.**
  `https://discovery.midnightbsd.org/ftp/releases/amd64/ISO-IMAGES/4.1.0/MidnightBSD-4.1.0--amd64-disc1.iso`:
  1061236736 bytes, SHA-256
  `8245944e88cd6962507df08c69736a32a13f338ea2b702301c197e06b8233c26`.
  It matches the mirror's `CHECKSUM.SHA256` and `CHECKSUM.SHA512`, fetched
  over HTTPS. The vendor publishes no signature.
- **Where it is.** On Bigfoot in `~/backotter-work/midnightbsd-dl/` (the
  ISO, both checksum files and the EULA). Copied to cinqcent's
  `~/backotter-work/midnightbsd-dl/` and checked there again.
- **The host.** cinqcent, from `testvm/pick-host --reserve 5 6`, with 112 GB
  free in `~/backotter-work`, 29 GB in `/mnt/bko-ram`, QEMU and OVMF
  (`OVMF_CODE_4M.fd`). A clean copy of the repo at `434abf9e` (`git
  archive`, its commit in `.bko-wt-commit`) is in
  `~/backotter-work/midnightbsd-wt`. Runs there go under `cmp-run.sh
  --reserve` in `/mnt/bko-ram`, with `WEAR_TAG=midnightbsd:…`.

## The mirror's 4.1.0 folder (found 2026-12-13)

The disc1 ISO in `4.1.0/` matches the folder's `CHECKSUM.SHA256`, but it is a
4.0.5 build: volume id `4_0_5__AMD64_CD`, created 2026-05-20;
`USERLAND_VERSION="4.0.5"` in base.txz's `midnightbsd-version`; and the
installed guest's `uname` is `4.0.5 stable/4.0-n13794-ebf9c891ff`.
Checked by reading each image's volume id with a 32-byte range request:

| Image in `4.1.0/` | Volume id |
|---|---|
| disc1.iso (1.06 GB) | `4_0_5__AMD64_CD` |
| bootonly.iso | `4_0_5__AMD64_BO` |
| dvd1.iso (4710864896 bytes) | `4_1_0__AMD64_DVD` |

`4.0.9/`'s disc1 is `4_0_9__AMD64_CD`, a true 4.0.9.

The dvd1 (downloaded 2026-12-13 to Bigfoot's `~/backotter-work/midnightbsd-dl/`,
SHA-256 `d4398aa1127c706cbd039e5f4173f90775da16a5a91bce7ede400a0f1c862869`,
matching both checksum files) boots a real 4.1.0 live system: its kernel is
`MidnightBSD 4.1.0 stable/4.1-n14581-7c2a7f74a8`, and its
`bin/midnightbsd-version` says 4.1.0. But the sets it installs, in
`usr/midnightbsd-dist/`, are 4.0.5's. base.txz's `midnightbsd-version` says
4.0.5, and kernel.txz's kernel is `4.0.5 stable/4.0-n13794-ebf9c891ff`.
Its MANIFEST is byte-for-byte the same as the mirror's network-install
sets in `releases/amd64/4.1.0/`, so a network install gives 4.0.5 too. In
short, no stock install of "4.1.0" installs 4.1.0: the release's sets are
4.0.5's. The only installed 4.1 is one upgraded from source (stable/4.1),
as the release notes describe. So "The ISO" below
describes 4.0.5, not 4.1.0, and so does M1's check on paper.

## The ISO (inspected read-only, 2026-12-13; a 4.0.5 build, above)

- **The installer** is bsdinstall, with `auto`, `script`, `scriptedpart`,
  `zfsboot`, `hardening` and the rest under `usr/libexec/bsdinstall/`. The
  live system's `etc/rc.local` runs `bsdinstall script /etc/installerconfig`
  when that file exists. So a guest can be built unattended, as FreeBSD's is
  (testvm/make-freebsd.sh). Its distribution sets are in
  `usr/midnightbsd-dist/`: `base`, `kernel`, `kernel-dbg`, `lib32`,
  `mports`, `src` and `tests` (`.txz`, with `MANIFEST`). This settles M5;
  GELI (M6) is still to check, in `zfsboot` and `partedit`.
- **os-release.** base.txz's `etc/os-release` is a symlink to
  `../var/run/os-release`, as on FreeBSD, and `bin/midnightbsd-version`
  exists. osrel.rs reads it with no change.
- **prowld** is not in base.txz, which is 4.0.5's. 4.1's base has it, off by
  default ("4.1 guests by source upgrade", below). The installed
  `/sbin/init` and `etc/ttys` are the stock ones.
- **M1 on paper: PASS** (against 4.0.5's libraries). The libc defines versions up to `FBSD_1.8`. Every
  versioned symbol bko-holt (holt-bin/freebsd, built on freebsd15-builder)
  and rustic-bko (bko-bin/freebsd) import is defined in 4.1's
  `libc.so.7`, `libthr.so.3`, `libm.so.5` or `libgcc_s.so.1` (4.0.5's): 126 and 218
  symbols, `FBSD_1.0` to `FBSD_1.7`, none missing. Checked with
  `objdump -T`. restic-bko is a static Go binary. Confirmed by running
  them ("Guests", below).

## Guests (2026-12-13, cinqcent)

`testvm/make-midnightbsd.sh VERSION ROOT_FS WORK_DIR` (ufs or zfs, BIOS+GPT;
`ISO_DIR` takes a staged ISO and its `CHECKSUM.SHA256`). Results as
make-freebsd.sh's: `midnightbsdN.qcow2` with a `fresh-install` snapshot,
`root-password`, `id_ed25519`, `install-serial.log`. bsdinstall is FreeBSD
13's and reads its sets from `/usr/midnightbsd-dist`; the ZFS `umount`
workaround from the FreeBSD guests was needed here too. Built under
`cmp-run.sh --reserve 5 6`, `WEAR_TAG=midnightbsd:guest`:

- ufs: `~/backotter-work/midnightbsd-wt/vms/midnightbsd4/` (1.3 GB);
- zfs: `~/backotter-work/midnightbsd-wt/vms/midnightbsd4-zfs/` (574 MB).

These are temporary: the `*-wt` janitor rule archives them after 21 days, and
only Chopin publishes guests to the vm-store.

What they show (4.0.5):
- `uname -s` `MidnightBSD`; os-release `ID=midnightbsd`, `VERSION_ID=4.0.5`.
  PID 1 is `init` (no prowld in 4.0.5). `kern.disks` `cd0 vtbd0`.
- **Own GPT partition types**, not FreeBSD's:

  | Type | GUID |
  |---|---|
  | mnbsd-boot | `85d5e45e-237c-11e1-b4b3-e89a8f7fc3a7` |
  | mnbsd-swap | `85d5e45b-237c-11e1-b4b3-e89a8f7fc3a7` |
  | mnbsd-ufs | `0394ef8b-237e-11e1-b4b3-e89a8f7fc3a7` |
  | mnbsd-zfs | `85d5e45d-237c-11e1-b4b3-e89a8f7fc3a7` |

  bko-holt's probe and plan must know them, and load must write them back
  exactly. The FreeBSD 15 rescue image's gpart probably doesn't know these
  names, so load must use the raw GUIDs [*check*].
- ufs layout: p1 swap (2 GB), p2 boot (512 KB), p3 UFS (soft updates,
  journal, TRIM). zfs layout: p1 boot, p2 swap, p3 `zroot` with FreeBSD 13's
  datasets, `usr/mports` in place of `usr/ports`.
- ZFS: OpenZFS 2.1.15, `compatibility=off`, the 2.1 feature set (through
  draid, zstd_compress, device_rebuild). That settles M3 for 4.0.5.
- `rc.d/firstboot` asks console questions (mirror region, bsdstats,
  hw-probe, Ravenports, desktop) and waits forever unless `/etc/fbreceipt`
  exists; the builder creates it. A restore keeps it, but a restore test of
  a fresh install must expect it.
- `mport list` is empty (base only). Root's shell is tcsh, so ssh-driven
  tools must use `sh -c` or `/bin/sh -s`. ipfw is on
  (`firewall_type=DESKTOP`, ssh allowed).
- GELI: zfsboot offers it (as FreeBSD 13's); partedit doesn't. The installer
  uses `dialog`, not `bsddialog`. That settles M6.
- **M1 at run time: PASS** on both guests. The FreeBSD 14.5-built bko-holt
  0.2.6, rustic-bko 0.12.0+backotter.8 and restic-bko 0.20.0+backotter.4
  all start. A restic and a rustic backup of `/etc` work, and rustic reads
  restic's repository. `bko-holt dump` exits 3 ("supports only …"): that
  build is older than the `SUPPORTED` row (G4).

## 4.1 guests by source upgrade (2026-12-13, probed 2026-12-13 and 2026-12-26, chopin)

The user chose 4.1 guests made by a source upgrade (2026-12-13).
`testvm/midnightbsd/src-upgrade.sh FROM_DIR WORK_DIR` makes one from a 4.0.x
guest of `make-midnightbsd.sh`, ufs or zfs. It copies FROM_DIR's
`fresh-install` snapshot and never changes FROM_DIR.

### The method

1. **Source.** MidnightBSD/src at
   `7c2a7f74a85deaa62fccd9b36de6d95e60e5d653` (stable/4.1), the commit that the
   dvd1's live kernel names. The script checks that the commit is on the branch
   and that `newvers.sh` says 4.1.0.
2. **Build**, in the guest (6 CPUs, 8 GB), on a throwaway second disk that holds
   `/usr/src` and `/usr/obj`: `buildworld`, `buildkernel` (GENERIC),
   `installkernel`, reboot, `etcupdate -p`, `installworld`, `etcupdate -B`,
   `delete-old`, reboot, `delete-old-libs`. `src-upgrade-guest.sh` runs each
   step under daemon(8), and the host polls for the step's exit status,
   `/usr/obj/bko/STEP.rc`.
3. **Check boot** with the guest's normal settings, a clean power-off, and a new
   `fresh-install` snapshot.

It differs from UPDATING's method in one way: `installworld` runs in multi-user
mode over ssh, not in single-user mode. On ZFS it upgrades the running boot
environment and does not run `zpool upgrade`. It does not update the boot
blocks, so they are still 4.0.5's. `/boot/kernel.old` is the 4.0.5 kernel.

Put the build disk in RAM with `SCRATCH_DIR=/mnt/bko-ram/...`, and share the
fetched source between runs with `SRC_REPO`.

### The sshd fix

`installworld` replaces `/usr/sbin/sshd` while 4.0.5's sshd is still listening.
The old listener runs the new binary for each connection, and that fails
(`send_rexec_state: ssh_msg_send failed`). In the first ufs run, `installworld`
finished with exit 0, but the host could no longer log in to read that, and
waited until it was stopped by hand.

Since eb08350b1 the guest step restarts sshd after `installworld`, before it
writes `installworld.rc`. The host also gives up after 20 minutes without a
working login. The zfs run had the fix and went through in one go.

### How to resume

A failed run keeps its build disk, and `WORK_DIR/.upgrade-state` lists the
phases done. To resume, run the same command with `RESUME=1` and the same
`SCRATCH_DIR` and `SRC_REPO`:

- It goes on from the first phase not done, with a fresh boot.
- If a step's `.rc` is already on the build disk, the step is not run again: 0
  counts as done, and anything else fails the run.
- A step that left no `.rc` is run again, with the newest guest script.
- If the build disk is gone (a host reboot empties `/mnt/bko-ram`), start again
  in an empty WORK_DIR.

On chopin, reserve little disk for a resume (`cmp-run.sh --reserve 4 10`),
because the build disk already takes its room in `/mnt/bko-ram`.

### The guests

Both are in chopin's `~/backotter-work/midnightbsd-wt/vms/`, unpublished:

| | ufs | zfs |
|---|---|---|
| Directory | `midnightbsd41` | `midnightbsd41-zfs` |
| Made from | `midnightbsd4` | `midnightbsd4-zfs` |
| Image | 3.6 GB | 1.9 GB |
| Build step | 1 h 49 min | 1 h 52 min |
| Whole run | resumed twice | 2 h 4 min |
| Records | `logs/`, `../probe-41-ufs` | `logs/`, `../probe-41-zfs` |

### Results

The same on both:

- **Version.** `uname -r` and `midnightbsd-version -k` and `-u` say 4.1.0. The
  kernel is `MidnightBSD 4.1.0 stable/4.1-n14581-7c2a7f74a8`, the same string as
  the dvd1's. os-release has `ID=midnightbsd` and `VERSION_ID=4.1.0`, and is
  still a symlink to `../var/run/os-release`.
- **Process 1 is `/sbin/init`, not prowld.** Base has `/sbin/prowld`,
  `prowlctl`, `prowl-generator`, `/etc/rc.d/prowld` and `/etc/prowld/`, but
  `prowld_enable="NO"` and no `init_path` is set. This is the default of an
  upgraded system. No fresh 4.1 install exists to compare with.
- **M1: PASS**, with the same binaries as on 4.0.5. All three start; restic and
  rustic back up `/etc`; rustic reads restic's repository. `bko-holt dump` exits
  3, as expected of a build older than the `SUPPORTED` row (G4).
- **etcupdate** had one conflict, `/etc/ssh/sshd_config`; the script answers
  such conflicts by keeping the guest's file. `delete-old-libs` had OpenSSL
  1.1.1's `libcrypto.so.111` and `libssl.so.111` to remove.
- `mport list` is empty, `/usr/src` and `/usr/obj` are empty, and the guests
  shut down cleanly.

ufs: the same layout as in 4.0.5 (`mnbsd-swap`, `mnbsd-boot`, `mnbsd-ufs`, no GPT
labels), and `zfs.ko` is not loaded.

zfs:

- The same layout as in 4.0.5 (`mnbsd-boot`, `mnbsd-swap`, `mnbsd-zfs`; labels
  `gptboot0`, `swap0`, `zfs0`), and one boot environment, `default`.
- **OpenZFS is still 2.1.15**, as in 4.0.5. The userland says
  `zfs-2.1.15-FreeBSD_gfb6d53206` and the kernel module
  `zfs-kmod-2.1.15-FreeBSD_gd99134be8`: the same release, but different commit
  tags.
- **Features.** `compatibility=off`. The pool that 4.0.5 made has every feature
  4.1 supports: 33, up to `draid`, all `enabled` or `active`. `zpool upgrade` has
  nothing to add. Active are `empty_bpobj`, `lz4_compress`,
  `spacemap_histogram`, `enabled_txg`, `hole_birth`, `extensible_dataset`,
  `embedded_data`, `userobj_accounting`, `project_quota`, `spacemap_v2` and
  `log_spacemap`. A restored pool must have no feature outside these 33.

## bko-holt support (G4, 2026-12-26)

- **The row.** `("midnightbsd", "4", "MidnightBSD 4")` in osrel.rs. 4.0.5 and
  4.1.0 are accepted, 3.x and 5.0 refused. Without os-release, uname gives the
  same answer.
- **Partition types.** The dump images an `mnbsd-boot` partition as it does a
  `freebsd-boot` one, `mnbsd-swap` counts as swap, and an `mnbsd-ufs` partition
  with nothing recognised on it is reported. load writes the raw type GUIDs
  itself and never passes a type name to gpart, so the rescue image doesn't have
  to know the names.
- **Boot-repair advice.** When a dump couldn't read the boot code, load says how
  to put it back. FreeBSD's advice uses the rescue system's boot files.
  MidnightBSD's boot files look for its own partition types, so its advice mounts
  the restored root read-only on `/tmp/root` and uses the files there. The
  commands are tested as text only [*check* in G6].
- **Tests.** `scenarios/midnightbsd.rs` runs the ufs and zfs layouts (BIOS) from
  output recorded on the 4.1 guests; its header lists the stand-ins. UEFI, GELI
  and mirrors have no recorded MidnightBSD layout yet.
- **A shared disk.** A FreeBSD dump of a disk that also has MidnightBSD on it now
  images the `mnbsd-boot` partition too. That is the only change for the other
  FreeBSD-family systems.
- **Seen, not changed.** For a plain GPT disk, load writes the protective MBR's
  last CHS bytes as `fe ff ff` where gpart wrote `ff ff ff`. From the code this
  holds for every plain GPT disk that `write-table` writes. A fix changes restore
  output, so it needs the user's approval.
- **For G6.** The test scripts know MidnightBSD since 2026-12-27 ("The restore
  test, prepared", below).

### The first real dumps (2026-12-27, chopin)

bko-holt was cross-built for FreeBSD (`holt-cross.sh freebsd`, FreeBSD 14's
sysroot) from this branch at 227dd98ef, and `bko-holt dump` ran as root on
`midnightbsd41` and `midnightbsd41-zfs`, each in a throwaway boot. No restore
ran. On both: exit 0, no warnings, `kernel_name` = MidnightBSD.

Compared with what the system's own tools said in the same boot, all equal:

- each partition's start, end, type GUID, own GUID and label;
- the boot code: the MBR's 440 bytes, and the `mnbsd-boot` partition's image
  (`gptboot` on ufs, `gptzfsboot` on zfs). The dump leaves out the zeros at the
  image's end; with them back, the SHA-256 is the whole partition's;
- ufs: the `newfs` command, against `dumpfs -m`;
- zfs: the pool's 33 features, and the 22 properties set by hand on its
  datasets.

The dump changed none of what was compared before and after it: the partition
table, the mounts, swap, the disk's first 40 sectors, the end of the pool's
history and the list of devices. The dumps give no time zone because the guests
have none set (no `/etc/localtime`).

Not covered: 4.0.5, UEFI, GELI and mirrors. The dumps, the logs and the scripts
are on chopin in `midnightbsd-wt/dump-41/` (raw dumps, not for the repository).

One gap, not MidnightBSD's own: the ufs dump's `tunefs` is empty, though
`tunefs -p` printed its settings in the guest. `tunefs -p` writes to stderr
[inferred from its output's `tunefs:` prefix], and the dump reads stdout. The
recorded dumps of HardenedBSD, GhostBSD and freebsd15-geli-ufs have it empty
too. load sets ACLs, MAC multilabel and the volume label from it, so a UFS with
ACLs on comes back with them off. `newfs`'s own flags may still carry the other
two [*check*]. The guests here have none of the three on. A fix changes restore
output, so it needs the user's approval.

### The restore test (G6, 2026-12-27, chopin): PASS on both

Run `mb41a`, HoltTest1, bko-holt from 227dd98ef, the promoted rustic-bko
(round rel22), rescuer `freebsd15-ufs`. For ufs and for zfs:

- load's refusals, its dry run and all its stages behaved as they should;
- the restored disk boots by itself and answers ssh with the guest's key, with
  the source's services, swap on and, for zfs, a healthy pool. So MidnightBSD
  takes a UFS that FreeBSD 15's newfs made (M2) and boots from the restored boot
  code by BIOS (M4);
- the files agree but for what the restore writes itself: `/var/log/bko-holt`
  with `/var/log`'s time, the new `.sujournal` (ufs), `zpool.cache` (zfs);
- the planted extended attributes came back, and on zfs the NFSv4 ACL;
- the dumps of source and restored system have no difference that counts: 172
  fields for ufs, 812 for zfs, the pool's features among them (M3). The 5 and 70
  ignored are times, space in use and IDs that newfs and zpool make anew.

The guests' images are unchanged. The dumps don't hold the protective MBR's CHS
bytes, so the one-byte difference above wasn't compared. Peaks: 4.8 and 2.9 GiB
of RAM disk, 3.0 GiB of memory. Records:
`/bkoscratch/holttest1d/mb41a/GUEST` on chopin.

### How it was run

HoltTest1 takes both guests by hand: `ht1.sh` hands `midnightbsd*` to
`ht1-bsd.sh`, which treats them as FreeBSD sources with the `freebsd15-ufs`
rescuer. `HT_GUEST_DIR` names a guest's folder outside `vms/`. Both work on
overlays, never on the guest's image. No Test2 cell is re-keyed; the self-test
gate layer is due again.

On chopin, as m, with this branch's `testvm/` and a `COMMIT` file in
`midnightbsd-wt/ht1-src/`:

```
cd ~/backotter-work && B=$HOME/backotter-work/midnightbsd-wt
WEAR_TAG=ht1:mb41a:midnightbsd41 HT_PORT=2694 HT_NO_T2_ROW=1 \
  HT_GUEST_DIR=$B/vms/midnightbsd41 HT_HOLT=$B/dump-41/cross/freebsd/bko-holt \
  setsid -f ./cmp-run.sh --reserve 8 4 sudo -E $B/ht1-src/testvm/holttest1d/ht1.sh midnightbsd41 mb41a \
  >$B/ht1-mb41a-ufs.log 2>&1 </dev/null
WEAR_TAG=ht1:mb41a:midnightbsd41-zfs HT_PORT=2696 HT_NO_T2_ROW=1 \
  HT_GUEST_DIR=$B/vms/midnightbsd41-zfs HT_HOLT=$B/dump-41/cross/freebsd/bko-holt \
  setsid -f ./cmp-run.sh --reserve 6 4 sudo -E $B/ht1-src/testvm/holttest1d/ht1.sh midnightbsd41-zfs mb41a \
  >$B/ht1-mb41a-zfs.log 2>&1 </dev/null
```

The records land in `/bkoscratch/holttest1d/mb41a/GUEST`. `HT_HOLT` is needed
until the promoted bko-holt knows MidnightBSD; that build is from 227dd98ef, and
`holt/src` hasn't changed since. The reservations are estimates.

`compare-freebsd.sh`, the separate restic comparison, takes them too
(`GUEST_DIR`, `BKO_WORK`); G6 doesn't need it. It has run against stubs only.

## BackShot1 on the X13 (G7)

Built and rehearsed in QEMU on 2026-12-27. **Nothing here has run on the X13
yet.** "The run" below has every step for the person and for the controller.
testvm/realworld/backshot1/README.md, "MidnightBSD (G7)", has the lane's general
notes.

### How 4.1.0 gets onto the disk

No medium installs 4.1.0, and a 4.0.5 install upgraded from source would take
hours on the machine. So `testvm/midnightbsd/make-dist.sh` builds the installer's
own distribution sets (base, kernel, their debug files, lib32) from the release's
commit, 7c2a7f74a8, with the project's release Makefile. It does that in a
throwaway boot of the 4.1 guest, checks the sets, and fails if they hold a host
key, a host ID or a password. `midnightbsd-bootstrap.sh` then installs them from
the FreeBSD stick with the steps of MidnightBSD's installer, read off its source:
the same partitions, datasets, `newfs` options, loader paths and settings. The
file systems are made by MidnightBSD's own `zpool`, `zfs`, `newfs` and
`newfs_msdos`, which run in a chroot on the stick, so the pool has 4.1's 33
features.

Differences from what a user gets:

- The sets are our build of the release's source, not the project's binaries.
- DHCP on every Ethernet port, not on one picked port.
- The first boot's questions are answered in advance with "no", or they hold the
  boot before sshd starts. The age verification service is therefore off.
- root's shell is `/bin/sh`, not tcsh. sshd has one fixed host key, takes root by
  key alone, and doesn't look up the client's name.
- No user account, and no installer log.
- `adopt` adds bash, python3 and python3's sqlite3 from MidnightBSD's packages.

### The hardware, checked on paper

Read on the X13 on 2026-12-27, over SSH as an ordinary user, while the user's
FreeBSD 15.2 ran there; compared with MidnightBSD's source at 7c2a7f74a8.

- **Network.** The X13 has no usable socket of its own: its Intel port (`em0`,
  8086:0d4f) shows "no carrier" and never gets a cable. Everything goes through the
  shared USB adapter c8:a3:62:50:99:10, which is an **ASIX AX88179B** (0b95:1790,
  release 2.00) in a USB-C hub. 4.1's `if_axge` is FreeBSD 13.5's, names that
  chip's family by that release number (`AXGE_FLAG_179A`), and is a module that
  devmatch loads by itself. **One doubt.** It throws away every packet that has the
  mark `AXGE_RX_MII_ERR`. FreeBSD took that out in June 2026 (8011f6b0d8ba),
  because an older AX88179 marks good packets so, and then never gets an address.
  FreeBSD 15.2, the user's, has the fix; 15.1, the rescue stick's, and 4.1 don't.
  Whether this AX88179B sets the mark is unknown.
  The stick answers that before anything is erased: its driver has the same check
  and the same code but for how it calls the network stack. If the stick answers
  over this adapter, 4.1 should too. The other shared adapter, 00:e0:4c:68:23:c3,
  is a Realtek one (RTL8152 or RTL8153, by freebsd-bs1.md's list; not read from
  it here). 4.1's `if_ure` has both. On the A100, FreeBSD found such an adapter as
  `ure0`; no record shows that it carried the network there. So it is the fallback,
  but an untried one.
  The ASIX one also went silent on the X13 three times, under Linux, in long
  downloads or restores (steamos.md, mint27.md). Only `adopt` downloads much here.
- **Disk.** Micron 2300 (MTFDHBA256TDV), 256,060,514,304 bytes, 512-byte sectors,
  serial 214532A60C34, a plain NVMe disk: `nvme` and `nvd` are in 4.1's kernel.
- **Firmware.** UEFI (Lenovo N2YET45W, 1.34), Secure Boot off, since FreeBSD's
  unsigned loader starts.
- **USB.** Two controllers, both known to 4.1: the X13's own ports, and the
  Thunderbolt one with the hub and the adapter. The sticks go in the X13's own
  ports: behind the hub a stick once dropped off the bus.
- **Disk names.** 4.1 calls the NVMe disk `nvd0`, the stick `nda0`. bko-holt
  maps one to the other in the restore.

### Rehearsal results

On chopin, `bs1-qemu-bsd.py`, UEFI, an NVMe disk, an e1000e port, today's FreeBSD
rescue image, bko-holt from 227dd98ef (its source is unchanged on this branch
since), rustic-bko from round rel22, the sets built above:

| layout | install, first boot | adopt to phase 1 | restore | verify | files compared |
|---|---|---|---|---|---|
| `ufs` | PASS | PASS | PASS, boots by itself | **PASS**, 0 unexpected; no layout difference | 48,452 |
| `zfs` | PASS | PASS | PASS, boots by itself | **FAIL**: 2 unexpected, the known gap below, nothing else | 48,457 |

- `ufs` was run twice. The second run did two rounds, the second by
  `backshot1 cycle` as on the X13: PASS, 48,454 files, 0 unexpected, the same
  number of boot entries after each round.
- The refusals work: with a stand-in for the disk no step may touch plugged in,
  every step on the installed system and on the stick stops.
- On both, the comparison before the restored system's first boot finds nothing.
- On `zfs` the ESP's FAT16 comes back with 30 reserved sectors for 1: a note, not a
  failure. bko-holt didn't pass that number to the stick's `newfs_msdos`; since
  2026-12-28 it does, and the X13's ESP came back with its 1.
- MidnightBSD needed no new entry in the list of files a boot changes.
- FreeBSD's own `ufs` lane, rerun with the changed scripts: PASS, 0 unexpected,
  52,835 files.

Not covered: the X13's real port and firmware, the USB adapter, the PNY drive and
the real stick (an older image than the rehearsal's), and `cycle` on `zfs`.

Logs: chopin `/bkoscratch/midnightbsd-g7-wt/` (`ufs`, `ufs-2rounds`, `zfs`,
`freebsd-ufs`; `standin-*` are trials with throwaway sets); the sets with their
debug files and build logs: cinqcent `/bkoscratch/midnightbsd-g7-wt/dist-4.1.0/`.

To repeat one, on chopin as m, from this branch's copy in `midnightbsd-wt/`:

```
cd ~/backotter-work && B=$HOME/backotter-work/midnightbsd-wt W=/mnt/bko-ram/midnightbsd-g7-ufs
mkdir -p $W/tmp
WEAR_TAG=midnightbsd:g7 TMPDIR=$W/tmp MIDNIGHTBSD_MEDIA=$B/media-4.1.0 \
  HOLT=$B/dump-41/cross/freebsd/bko-holt setsid -f ./cmp-run.sh --reserve 14 6 \
  python3 $B/testvm/realworld/backshot1/bs1-qemu-bsd.py --port 27361 \
  --tool-root /bkoscratch/f13-wt/tool-root --layouts midnightbsd-ufs --rounds 2 \
  $B/stick-g7.img ~/backotter-work/img-media/freebsd-15.2 $W >$B/g7-ufs.log 2>&1 </dev/null
```

#### The X13's own run, from a disk with FreeBSD on it

`bs1-qemu-x13.py` does "The run" below, step by step, with the tools in
`~/backotter-work/midnightbsd-x13/`. It starts from what the X13 has: a disk of
its size, FreeBSD 15.2 on ZFS with the same partitions sector for sector, that
system's boot entry, and a 16 GB lane drive that is still the FreeBSD installer.

**First try, 2026-12-27: FAIL**, on one file and on the network part.

- The install over FreeBSD held: the pool's labels, the old partitions and
  FreeBSD's boot entry were gone, and MidnightBSD booted by itself.
- `verify` found `/etc/host.conf` changed: the same bytes, a new time. That is
  MidnightBSD's own doing, not the restore's; the strict comparison before the
  restored system's first boot found no difference. Its `rc.d/nsswitch` writes the
  file anew at any boot where it is older than `/etc/nsswitch.conf`, and the first
  boot after an install leaves it so. The second boot settles it. The earlier
  rehearsals had one more boot before the backup and never saw it. So "The run"
  has a **restart after `adopt`**. The file was not added to the churn list.
- With a USB network adapter and no other link, SSH didn't answer. QEMU's adapter
  got no address: its driver told the system of no link, and MidnightBSD asks for
  an address when a link comes up. This says nothing for or against the X13's
  adapter, whose driver does watch its link. The network part now tests what QEMU
  can show: the adapter's modules load by themselves, and a port whose link comes
  up only after the boot gets its address.

**Second try, the same evening, with the restart: PASS**, every step.

| step | time in QEMU |
|---|---|
| `format-lane --yes`, `stage --rescue` | 9 s, 22 s |
| install, `wait-host` | about a minute, 49 s |
| `adopt`, `restart` | 375 s, 44 s |
| `tools --from`, `stage`, `preflight` | 6 s, 27 s, 4 s |
| `phase1` | 130 s |
| `cycle`, one round | 291 s; `verify` PASS, 48,453 files, 0 unexpected, no layout difference |

Not covered: the X13's firmware, its USB adapter and its driver, the two real
sticks, and the F12 menu (the rehearsal starts the stick by the firmware's own
entry for it).

Logs: chopin `/bkoscratch/midnightbsd-g7-wt/ufs-over-freebsd/` (`run1-fail`,
`run2-pass`, and `x13.sh`, the command). To repeat it, copy this branch's tree and
`~/backotter-work/midnightbsd-x13/` to a farm host.

### Fixed: a cleared `uarch` flag on ZFS, through nullfs

ZFS sets `uarch` on every file it writes; `install(1)` leaves it cleared on
files it copies from UFS.  Before OpenZFS 2.4 (MidnightBSD 4.1, and FreeBSD 14
included), ZFS has no project ioctl on FreeBSD, so rustic-bko up to
0.14.0+backotter.13 can't tell ZFS behind a nullfs mount, and those files come
back with `uarch` set.  On the whole 4.1 ZFS guest that was 23,758 of 45,022
files.  restic-bko up to 0.20.0+backotter.6 loses it on every version, FreeBSD
15 included.  UFS, and a backup of the ZFS paths themselves, aren't affected.

Fixed on 2026-12-28 (output approved by the user that day): rustic_core
0.14.0+backotter.14, rustic-bko 0.12.0+backotter.14, restic-bko
0.20.0+backotter.7. They also ask `lpathconf(_PC_MIN_HOLE_SIZE)`, which is always
512 on such a ZFS. Snapshots made through nullfs before then don't have the
flag; a new backup does. BackShot1's `verify` stays strict. `bko-bin` and the
rescue images made before then still hold the older versions.

### The run's result (2026-12-28): PASS

UFS, on the X13's disk 214532A60C34, from the FreeBSD 15.1 rescue stick (image
dev.20261227.59f522a), with the Lexar as the lane drive and the tools in
`~/backotter-work/midnightbsd-x13/MANIFEST`. Run
`midnightbsd-4.1.0-20261228-002911`.

| Step | Result |
|---|---|
| Install 4.1, first start by its own firmware entry | OK |
| Backup, then a read of all its data | OK, 1.5 min |
| Erase, restore, start | OK, `cycle 1` in 6 min |
| The restored tree before its first start | no differences |
| The layout | no differences |
| 48,455 files against the manifest | 0 unexpected (30 changed, 3 added and 1 missing, all as at any start) |

The ASIX AX88179B adapter (`ue0`, `if_axge`) carried the whole run, on the stick
and in 4.1; the Realtek wasn't needed. Logs on Bigfoot:
`~/backotter-work/midnightbsd-x13/state/g7-20261228/`.

### The run, step by step (done on 2026-12-28)

**2027-01-02: these steps can't be repeated as written.** The PNY stick they name,
07188A90D1861099, is now g3's Linux stick. The FreeBSD lane has no stick until a
new one is named (testvm/realworld/backshot1/README.md, "Testbeds").

#### What it erases

| Disk | Serial | What is on it now | When it goes |
|---|---|---|---|
| The X13's internal disk, Micron, 256 GB | **214532A60C34** | the user's own FreeBSD 15.2 on ZFS (pool `zroot`, 1.2 GB used): the account `m`, its SSH key pair `/home/m/.ssh/id_ed25519`, `x13-setup.sh`, `x13-local.sh`, the Wi-Fi settings | at the install, and again at the restore |
| The Lexar stick, 125 GB | **5403529639613871** | nothing: its Solus installer was erased on Bigfoot, 2026-12-28 | at `format-lane --yes` |

Nothing of either comes back. The rescue stick (PNY, 07188A90D1861099) is
started from, and isn't erased.

**The user's yes comes first.** The earlier OK (2026-12-27, "run G7 on x13 once
the merge is pushed") was for a disk that held a test install. Since then the
user put their own FreeBSD there. So the run waits until the user writes, in the
chat, something that names both disks and what is on the first:

> Yes: erase the X13's disk 214532A60C34, with my own FreeBSD on it, and the
> stick 2F95738A.

**Given on 2026-12-28**, for both. The same day the user put the Lexar,
5403529639613871, in the 16 GB stick's place and agreed to erase it. 2F95738A
stays out of the X13 and isn't erased.

**No program asks for this.** `x13-bsd.conf`, `bs1-lane` and
`midnightbsd-bootstrap.sh` check which disk it is, by its serial, and that nothing
on it is mounted or imported. None of them looks at whose system it holds. The rule
to stop at "data that doesn't look like a test install" is CLAUDE.md's, and the
session keeps it, not a script: in the rehearsal the bootstrap went straight over
such a FreeBSD. As long as that FreeBSD is running, BackShot1's steps can't touch
it, since its keys don't log in there. From the stick, nothing holds them back.

#### What the person at the X13 does

1. Write the yes above in the chat. Copy anything you want to keep from the X13
   first. *You see:* Claude says that it is ready for the sticks.
2. Shut the X13 down. *You see:* the screen and the power light go off.
3. Take the PNY stick out of Bigfoot. Put it in one of the X13's **own** USB
   ports, not in the hub. Leave the charger and the USB network adapter, with its
   cable, plugged in. Leave the Lexar stick out for now, and any other USB disk.
4. Switch on, press F12 at once, and choose the PNY stick ("USB 2.0 FD").
   *You see:* lines of white text for a minute or two, then BackOtter's rescue
   menu. Choose nothing there.
5. Put the Lexar stick in the X13's **other** own USB port. *You see:* perhaps a
   line or two of text. Nothing else happens yet.
6. Write "ready" in the chat, and leave the X13 alone, with its lid open. *You
   see:* it restarts by itself four times in about half an hour: twice into a text
   login that says MidnightBSD, once into BackOtter's menu, and once more into
   MidnightBSD's login. Type nothing.
7. If Claude writes that it can't reach the X13, take the USB network adapter out,
   and put the other one (the Realtek, 00:e0:4c:68:23:c3) in its place, with the
   same cable. *You see:* its lights come on.
8. When Claude writes that it is done, take both sticks out. *You see:* a text
   login that says MidnightBSD.

If the X13 comes back up in MidnightBSD where Claude waits for the stick, Claude
asks for step 4 again. Nothing else should need a person.

#### What the controller does, in order

On Bigfoot, from this worktree (`~/git/backotter-os-midnightbsd`): the conf and
the scripts are this branch's. The tools are the ones rehearsed below, in
`~/backotter-work/midnightbsd-x13/` (its `MANIFEST` has their commits and sums).
Every `bs` step takes the X13's claim on Chopin by itself.

    cd ~/git/backotter-os-midnightbsd
    T=~/backotter-work/midnightbsd-x13
    export BS1_STATE=$T/state
    bs() { testvm/realworld/backshot1/backshot1 --on x13-bsd "$@"; }
    K=~/.ssh/backshot1 B=/mnt/bs1-backup/backshot1
    s1() { ssh -i $K/id_ed25519 -o IdentitiesOnly=yes -o HostKeyAlias=bs1-thinkpad \
        -o UserKnownHostsFile=$K/known_hosts "$@"; }

**A. Before the person starts** (nothing on the X13 is touched):

    sha256sum $T/tools/bko-holt $T/tools/rustic-bko     # as MANIFEST says
    (cd $T/tools/midnightbsd/media && sha256sum -c SHA256SUMS)
    bs claim show                                       # free

**B. The stick is up** (person's step 4). These only read. If `find-rescue` gets
no answer within 5 minutes of the menu, the adapter is the suspect ("The
hardware", above): the person's step 7, and `find-rescue` again. Nothing has been
erased yet.

    bs find-rescue                                      # RESCUE=ADDRESS
    R=$(cat $BS1_STATE/rescue-ip); export BS1_HOST=$R
    s1 backotter@$R 'for d in $(sysctl -n kern.disks); do mdo diskinfo -v $d | grep -E "ident|descr|mediasize"; done; mdo gpart show; mdo zpool import'
    s1 backotter@$R 'ifconfig ue0; kldstat | grep -E "axge|ure"'      # which adapter carries this

**The gate.** Go on only if (1) the user's yes, in the words above, is in the
chat; (2) the disks are 214532A60C34, 07188A90D1861099 and, once it is in,
5403529639613871, and no other; (3) the X13's disk holds what the yes names: `efi`,
`freebsd-boot`, `freebsd-swap`, `freebsd-zfs` and one pool, `zroot`. Anything
else on it: stop and ask. Never `zpool import` with a name: that would write to
the user's pool.

**C. The Lexar stick** (person's step 5):

    bs format-lane 5403529639613871                     # shows it: 125 GB, Lexar
    bs format-lane 5403529639613871 --yes               # ERASES it
    bs stage --rescue $T/tools

**D. The install:**

    s1 backotter@$R "mdo sh $B/midnightbsd/midnightbsd-bootstrap.sh 214532A60C34 ufs $B/midnightbsd/media $B/keys x13"   # ERASES 214532A60C34, at once
    s1 backotter@$R 'mdo cat /var/run/backotter/midnightbsd-install.exit'            # again until it says 0
    s1 backotter@$R 'mdo tail -n 3 /var/run/backotter/midnightbsd-install.out'       # BKO-MIDNIGHTBSD-INSTALL-OK
    bs reboot
    bs wait-host                                        # MidnightBSD 4.1.0

**E. The backup and the restore:**

    s1 root@$R 'ifconfig ue0; kldstat | grep axge'      # the adapter, by if_axge
    bs adopt                                            # downloads packages: 3 to 6 min
    bs restart                                          # not to be left out: see the rehearsal
    bs tools --from $T/tool-root
    bs stage $T/tools
    bs preflight                                        # UNLOCK=none, PREFLIGHT OK
    bs phase1                                           # RUN=midnightbsd-4.1.0-STAMP
    bs cycle RUN 1 --erase-serial 214532A60C34          # ERASES 214532A60C34 again, restores, verifies: PASS
    bs release-drive                                    # SAFE TO PULL
    bs claim release

#### Stopping safely

| When | How to stop | What is left |
|---|---|---|
| Before C | do nothing more; the person restarts the X13 without the stick | the user's FreeBSD and the installer stick, as they were |
| C | let `format-lane` end, then the same | the user's FreeBSD as it was; the Lexar is erased |
| D, once the bootstrap has said "started" | don't: let it end (about a minute) | the user's FreeBSD is gone from its first seconds. An install that failed has left no system: run D again from the stick |
| After D, or between two steps of E | `bs release-drive`, then `s1 root@$R 'shutdown -p now'` | a working MidnightBSD |
| During `phase1` | let it end (some minutes): stopping the driver doesn't stop it on the X13. Then `bs release-drive` | MidnightBSD as it was |
| During `cycle` | let the round end. If the driver dies in the restore, the restore goes on by itself: wait until `s1 backotter@$R 'mdo cat /var/run/backotter/restore.exit'` prints a number. 0: `bs reboot`, `bs wait-host`, `bs verify RUN`. Else, or if the X13 was switched off: the stick by F12, `bs find-rescue`, `bs phase2 RUN` | the backup on the Lexar is whole whatever happens to the disk |

#### If the network fails after the install

The X13 has no socket of its own, so its USB adapter is the only way in, and
root's password is locked, so nobody can log in at the keyboard.

1. If `bs wait-host` runs out: `unset BS1_HOST` and run it again. It then looks
   for the X13 by the adapter's MAC, should the router have given it another
   address.
2. Else the person's step 7, the other adapter: the install asks for an address on
   every port, also one that is plugged in later.
3. Else the person does step 4 again: the stick answered over its adapter before.
   From it, `mdo fsck_ffs -p /dev/nda0p2`,
   `mdo mount -r /dev/nda0p2 /mnt`, and read `/mnt/var/log/messages`; then unmount
   it and `bs reboot`.

## Sources (read through the GitHub API, plus the ISO above)

- **MidnightBSD/src `master`.** `libexec/rc/rc.d/os-release`.
- **MidnightBSD/mports `master`.** `lang/rust/Makefile`, `lang/go/Makefile`
  and `sysutils/restic/Makefile`.
- **Release notes and press.** midnightbsd.org/notes/4.0, Heise
  (heise.de/-11121096), Phoronix (MidnightBSD 4.0.4) and Wikipedia.
- **Not read yet.** The installer's source and its scripting interface, the
  4.0 ISO, base's `newfs`/`tunefs` defaults, and the OpenZFS version and
  feature set in base.

## What already fits

- **ABI.** MidnightBSD runs FreeBSD binaries as its own. mports' `lang/rust`
  builds for `${ARCH}-unknown-freebsd`, bootstrapped from FreeBSD's
  prebuilt compiler (`_RUST_TARGET`, Makefile:96, and
  `FREEBSD_LOCAL/rust:bootstrap`). There is no `midnightbsd` Rust target
  or Go `GOOS`. `sysutils/restic` is a plain `go:modules` build of 0.18.1.
  So bko-holt, restic-bko and rustic-bko as built for FreeBSD are the
  candidates. On MidnightBSD, `std::env::consts::OS` is `freebsd`, and
  `Family::current()` gives `Family::FreeBsd` (holt/src/other/mod.rs:47-58).
- **os-release.** At boot, rc.d `os-release` writes `/var/run/os-release`
  with `ID=midnightbsd`, `VERSION_ID` taken from `midnightbsd-version -u` up
  to the first non-digit, non-dot character (so `4.0.6`), and
  `PRETTY_NAME="MidnightBSD …"`. osrel.rs reads `/etc/os-release`, then
  `/usr/lib/os-release` (osrel.rs:68-72). *check* that `/etc/os-release`
  is a symlink to `/var/run/os-release`, as on FreeBSD. If not,
  `other::os_release` falls back to `uname -s`/`-r`
  (holt/src/other/mod.rs:254-273). `uname -s` prints `MidnightBSD`
  [inferred], so the fallback gives `ID=midnightbsd` and `VERSION_ID=4.0`
  as well. Either way the support row is
  `("midnightbsd", "4", "MidnightBSD 4")` in `SUPPORTED`, next to
  `ghostbsd` (osrel.rs:349).
- **Boot code.** On `Family::FreeBsd`, load writes the source's partition
  table, GUIDs and boot code exactly (other/load.rs:772-783). Boot
  partitions and the ESP come back imaged, so MidnightBSD's own loader
  returns, not the rescue system's FreeBSD 15 loader [inferred from the
  FreeBSD path; *check* in M4].
- **ZFS.** Load recreates each pool with only the source's active features
  (`-o feature@F=enabled`) and its local properties, `compatibility=`
  included (load/plan.rs:404-473). A pool restored from the FreeBSD rescue
  image (newest OpenZFS) should therefore stay importable by MidnightBSD's
  older OpenZFS [inferred]. The one-image-per-platform rule holds: no
  MidnightBSD rescue image.
- **The report.** `os_json` records `kernel_name` from `uname -s`
  (other/mod.rs:243), so reports tell MidnightBSD apart from FreeBSD without
  new code.

## Unverified assumptions and open checks

- **M1. Symbol versions (the real risk; on paper PASS 2026-12-13, "The ISO" above).** Image bko-holt is built on
  `freebsd15-builder` (stick/freebsd/platform.conf:9). The shipped tools
  come from the `freebsd14` guest (stick/freebsd/README.md:100,
  build-round.sh:673). A dynamic binary that binds any libc, libthr or
  libutil symbol at `FBSD_1.7` (FreeBSD 14) or later will not start on a
  13-based libc.
  - rustic is built against the libc crate's FreeBSD 12 ABI
    (stick/freebsd/build-rustic.sh:21), so it is probably fine.
  - restic-bko is Go and makes syscalls directly. It should run if
    MidnightBSD's kernel is new enough for the Go release we build with
    [inferred].
  - Check: `objdump -T BIN | grep -o 'FBSD_1\.[0-9]*' | sort -u` on each
    FreeBSD binary, then run each one on a MidnightBSD 4.0.6 guest.
  - If anything needs `FBSD_1.7` or later, a FreeBSD 13-compatible build
    lane is needed: a `freebsd13` build guest, or a sysroot from 13.5 base.
    That is D1 below.
- **M2. UFS on restore.** The FreeBSD 15 rescue image runs `newfs` for a
  MidnightBSD UFS2 file system. Any flag or superblock field newer than
  13-STABLE (journaled soft updates options, the 15.x superblock checks)
  must be one MidnightBSD's kernel and `fsck_ufs` accept. *check*: format
  with the rescue image, then mount and `fsck -n` on MidnightBSD. The
  fsmeta/judge comparison covers what the restore writes.
- **M3. ZFS feature set** (4.0.5 and 4.1.0 read 2026-12-26: OpenZFS 2.1.15,
  33 features, `compatibility=off`; the restored pool is still to check). *check* the OpenZFS version in MidnightBSD 4.0
  base, and that a pool its installer creates uses no feature the rescue
  image lacks (it shouldn't: the rescue image's OpenZFS is newer) and
  carries no `compatibility=` file the rescue image lacks (load/plan.rs:473
  reports `ZfsCompatMissing`).
- **M4. Boot.** *check*:
  - the ESP layout and loader path the installer writes (`EFI/BOOT` or
    `EFI/midnightbsd`) and the NVRAM entry's name;
  - `gptboot`/`gptzfsboot` in the boot partition for BIOS;
  - that a restored disk boots under OVMF and SeaBIOS with no step from
    holt.
- **M5. The installer** (settled 2026-12-13: bsdinstall, `installerconfig` honoured; "The ISO" above). It is bsdinstall-derived. *check*
  whether it honours `installerconfig` scripting (unattended guest builds,
  as `testvm/make-freebsd.sh` does), and which layouts it offers: UFS, ZFS
  and GELI.
- **M6. Encryption.** *check* whether the installer offers GELI, for root or
  for swap. If it does, the existing GELI work applies (geli.md, geli2.md).
- **M7. Tools on the system.** BackShot1's adopt step (bs1-adopt) installs
  `bash`, `python3` and `avahi-app` with `pkg`. MidnightBSD uses
  `mport install`. Settled 2026-12-27: `bash`, `python3` and `py312-sqlite3`
  are mport packages, `sysrc` and `service` are as on FreeBSD, and the base
  system's `mdnsd` replaces avahi.
- **M8. sysctls and GEOM.** bko-holt's FreeBSD dump reads `sysctl`
  (`kern.disks` among others), `diskinfo`, `glabel` and `mount -p`
  (holt/src/other/freebsd.rs).
  4.1.0 has what the dump needs (2026-12-27, "The first real dumps").

## Plan

Follow the gate in docs/os-branches.md, which is written for Linux but
applies as is:

| Step | What | PASS means |
|---|---|---|
| G0 | This doc; D1-D3 answered | the user's answers recorded here |
| G1 | M1 on paper: `objdump -T` of the FreeBSD bko-holt, restic-bko and rustic-bko against the release's libraries | every needed symbol defined, or D1 chosen. PASS 2026-12-13 against 4.0.5's libraries |
| G2 | A `midnightbsd4` guest (UFS, plus ZFS if the installer offers it), built by an unattended script (M5) | boots, `ssh` in, os-release read. PASS for 4.0.5 and 4.1.0, ufs and zfs |
| G3 | The FreeBSD binaries run on the guest: `bko-holt --version`, a dump, a rustic and a restic backup | all exit 0, `kernel_name` = MidnightBSD. Versions and backups PASS on 4.0.5 and 4.1.0; the dump PASS on 4.1.0 (2026-12-27), not run on 4.0.5 |
| G4 | `SUPPORTED` row, unit tests (os-release as written by rc.d, and the uname fallback), a `midnightbsd` scenario | `holt-warm test` green. PASS 2026-12-26 |
| G5 | Adversarial review (High) of every `holt/src` change | no open finding. G4's change reviewed 2026-12-26, its findings fixed |
| G6 | HoltTest of a restore from the FreeBSD rescue image, with an fsmeta/judge comparison | the user approves the result (M2-M4). Both PASS and approved 2026-12-27 |
| G7 | BackShot1 on a testbed (the X13), only on the user's say-so and on the disk serial the user confirms; bs1-adopt's `mport` branch (M7) | a full cycle PASS. Built and rehearsed in QEMU 2026-12-27, also over a FreeBSD like the one now on the X13; not run on the machine: it waits for the user's yes ("The run"); **PASS 2026-12-28** |
| G8 | The row in `bs1-all.md`, and a memory note | done 2026-12-28 |

What this needs from the main machine, by the CLAUDE.md rules: publishing the
`midnightbsd4` guest to the vm-store (Chopin), and any new build guest. A
second controller, or an OS branch, puts those in its report instead.

Rough cost: G1-G6 take 2-4 days if M1 holds. D1's build lane adds 1-2 days.
G7 is about a day more, following the GhostBSD follow-on in
freebsd-bs1.md:848.

## Decisions for the user

- **D4. Which release to pin: settled** (user, 2026-12-13). 4.1.0, as guests
  upgraded from source at 7c2a7f74a8, since no 4.1.0 media installs 4.1.0.
  The support row is `MidnightBSD 4` either way.

- **D1. If M1 fails:** a FreeBSD 13-compatible build of the three binaries,
  used for MidnightBSD only or for every FreeBSD-family system; or no
  MidnightBSD support. *Recommend:* build every FreeBSD-family binary
  against 13's ABI only if G3 shows a real failure. One set of binaries is
  simpler than two.
- **D2. Which branch.** The OS-branch rules (CLAUDE.md, "OS branches") are
  for Linux OSes. GhostBSD came in through the FreeBSD BackShot1 work.
  Options: an `os/midnightbsd` branch by the same flow, or this
  controller's `og1/` branch. *Recommend:* `os/midnightbsd`, since it keeps
  the shared-file hunks small and mergeable.
- **D3. Which layouts count as supported.** UFS only, or UFS and ZFS
  (and GELI, if M6 finds it in the installer). *Recommend:* every layout
  the installer offers by default, as for the other OSes.

## Risks

- **A small project.** One main developer; expect MidnightBSD-specific bugs
  and slow upstream fixes. A point release can change base tools under us.
  The guest is refreshed by vm-update like the others. *check* that
  `in-guest.sh` can drive `mport upgrade` and the base updater.
- **An end-of-life base.** FreeBSD 13 is past its end of life. MidnightBSD
  backports fixes itself (4.0.4's RPCSEC_GSS fix), but a 5.0 on a newer
  base would change M1-M3. The support row is per major release, so 5.0
  gets its own row and its own checks.
- **amd64 and i386 only.** No arm64, so it has no part in arm64 work
  (arm64.md).
