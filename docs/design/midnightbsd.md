# MidnightBSD 4.0: feasibility and plan

2026-12-12. A feasibility study for adding MidnightBSD 4.0.x to bko-holt's
supported OSes. Status: desk study only. Nothing has been downloaded, built
or run, and no guest exists. The conclusion is that support is feasible and
mostly cheap, as a fourth member of the FreeBSD family after FreeBSD,
HardenedBSD and GhostBSD. It has one real risk: whether our FreeBSD 14/15
builds run on its FreeBSD 13-based libc (M1 below).

MidnightBSD is a desktop-oriented FreeBSD derivative. 4.0 was released on
2025-12-15 for amd64 and i386, built on FreeBSD 13-STABLE, with OpenZFS in
base. The 4.0.x point releases followed through 2026; 4.0.6 (2026-06-19) is
the newest one listed. It has its own package manager, mport(8), and its own
ports tree, mports. It has no live system. Its FreeBSD base, 13, is past
its end of life.

## Sources (read through the GitHub API; nothing run)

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

- **M1. Symbol versions (the real risk).** Image bko-holt is built on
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
- **M3. ZFS feature set.** *check* the OpenZFS version in MidnightBSD 4.0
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
- **M5. The installer.** It is bsdinstall-derived [inferred]. *check*
  whether it honours `installerconfig` scripting (unattended guest builds,
  as `testvm/make-freebsd.sh` does), and which layouts it offers: UFS, ZFS
  and GELI.
- **M6. Encryption.** *check* whether the installer offers GELI, for root or
  for swap. If it does, the existing GELI work applies (geli.md, geli2.md).
- **M7. Tools on the system.** BackShot1's adopt step (bs1-adopt) installs
  `bash`, `python3` and `avahi-app` with `pkg`. MidnightBSD uses
  `mport install`. *check* the package names and whether `sysrc` and
  `service` are as on FreeBSD [inferred yes].
- **M8. sysctls and GEOM.** bko-holt's FreeBSD dump reads `sysctl`
  (`kern.disks` among others), `diskinfo`, `glabel` and `mount -p`
  (holt/src/other/freebsd.rs).
  13-STABLE has them all [inferred]. HoltTest settles it.

## Plan

Follow the gate in docs/os-branches.md, which is written for Linux but
applies as is:

| Step | What | PASS means |
|---|---|---|
| G0 | This doc; D1-D3 answered | the user's answers recorded here |
| G1 | M1 on paper: `objdump -T` of the FreeBSD bko-holt, restic-bko and rustic-bko | no `FBSD_1.7`+ symbols, or D1 chosen |
| G2 | A `midnightbsd4` guest (UFS, plus ZFS if the installer offers it), built by an unattended script (M5) | boots, `ssh` in, os-release read |
| G3 | The FreeBSD binaries run on the guest: `bko-holt --version`, a dump, a rustic and a restic backup | all exit 0, `kernel_name` = MidnightBSD |
| G4 | `SUPPORTED` row, unit tests (os-release as written by rc.d, and the uname fallback), a `midnightbsd` scenario | `holt-warm test` green |
| G5 | Adversarial review (High) of every `holt/src` change | no open finding |
| G6 | HoltTest of a restore from the FreeBSD rescue image, with an fsmeta/judge comparison | the user approves the result (M2-M4) |
| G7 | BackShot1 on the A100, only on the user's say-so and on the disk serial the user confirms; bs1-adopt's `mport` branch (M7) | a full cycle PASS |
| G8 | The row in `bs1-all.md`, and a memory note | — |

What this needs from the main machine, by the CLAUDE.md rules: publishing the
`midnightbsd4` guest to the vm-store (Chopin), and any new build guest. A
second controller, or an OS branch, puts those in its report instead.

Rough cost: G1-G6 take 2-4 days if M1 holds. D1's build lane adds 1-2 days.
G7 is about a day more, following the GhostBSD follow-on in
freebsd-bs1.md:848.

## Decisions for the user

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
