# Bazzite 45 and Aurora 45 (approved)

2026-12-26. Asked for by the user after a comparison with DistroWatch's top
100. **Approved by the user 2026-12-26, with every recommended choice.** P1 is
next; nothing is built yet. It extends docs/design/bazzite.md, which holds
the design; only the differences are here. *Check* marks what no one has
seen on a running 45 system yet.

## Why

- `SUPPORTED` has `bazzite 44` only, so `bko-holt dump` refuses Bazzite 45.
  Bazzite's stable stream moved to 45 on 2026-11-04, so an updated Bazzite
  is one we refuse.
- `check_supported` also refuses Fedora's own atomic desktops (Kinoite,
  Silverblue) at 45.
- Aurora is built from the same kind of image by the same project
  (Universal Blue), but says `ID=aurora`, so no row takes it.

## What is known (read 2026-12-26)

| | Bazzite 45 | Aurora 45 |
|---|---|---|
| os-release | `ID=bazzite`, `VERSION_ID` from the Fedora base (`build_files/image-info.sh`) | `ID=aurora`, `ID_LIKE="fedora"`, `VERSION_ID=45`; keeps `OSTREE_VERSION` (`build_scripts/base/18-image-info.sh`) |
| Image | `ghcr.io/ublue-os/bazzite:stable`, 45.20261221, 4.4 GB compressed | `ghcr.io/ublue-os/aurora:stable`, 45.20261222.1, 3.9 GB compressed |
| Kernel | 7.3.9-ogc1.1.fc45 | 7.3.9-300.fc45 |
| Base | Kinoite or Silverblue 45 | `quay.io/fedora-remix-atomic-desktops-preview/kde:45` |
| Installer | Anaconda, `bootc` kickstart command, `rootflags=compress=zstd:1`; /boot labelled `bazzite_xboot` | Anaconda, the same command and flags; btrfs with `/`, `/home` and `/var`; `efi_dir = fedora`. *Check:* a separate /boot, and its label |

Fedora's configuration for its atomic desktops, branch `f45`, still has:

- composefs `enabled = yes`, not `verity` or `signed`, which load refuses;
- bootupd with a static GRUB config, as on 44.

So the design should hold with no change to dump or load beyond the rows.
That is a forecast from sources, not a result: P1 tests it.

**One difference to look at.** Neither Universal Blue image has an
`ostree.commit` label; Fedora's do. They are repacked by another tool
(Aurora's Justfile names chunkah). *Check* that the installed repository
still has the shape dump expects: `mode=bare`, `.ostree.cfs` in each
deployment, no `[ex-fsverity]`.

## What stays refused

As for Bazzite 44: LUKS, LVM, BIOS boot, no separate /boot, composefs
`verity` or `signed`, and bootc's own composefs backend. Aurora's Justfile
can already build disks with that last one, so P1 also checks that dump
or load refuses such a disk with a clear reason.

**LUKS is the gap users will meet:** both installers are Anaconda, which
offers encryption. See decision 3.

## Pieces

| # | Piece | Done when |
|---|---|---|
| P1 | Look before changing code. Build `kinoite45` with `make-fedora.sh --ostree quay.io/fedora/fedora-kinoite:45 --name kinoite45 45-1.4`. It needs Fedora 45's key in `RELEASE_KEYS`, checked against Fedora's security page. In throwaway overlays, `bootc switch` it to `bazzite:stable` and to `aurora:stable`. Record os-release, `prepare-root.conf`, the repository's config, mounts and boot entries. | Every *check* above is answered in this file |
| P2 | `holt/src/osrel.rs`: rows `("bazzite", "45")` and `("aurora", "45")`; Fedora's atomic desktops at 44 and 45. Tests use the real os-release files from P1 and still refuse 46, Bluefin, and Aurora 44. A scenario for each. Update holt's README. | Unit tests pass; reviewed |
| P3 | Restore tests in QEMU: HoltTest1 on `kinoite45`, then on the two switched overlays, booting both deployments each time. The overlays are too big for the usual RAM disk size, so size them first with `ram-size.sh`. | PASS, and the user approves the restore comparison |
| P4 | Register `kinoite45` as a farm guest (corpus, golden plan, Test2 and SticTest entries), as bazzite.md's B5 to B7 did for `kinoite44`. | `t2 self-test` is green; the guest is published |
| P5 | BackShot1, Bazzite 45: restore the library's Bazzite 44 backup (`lib-bazzite`, a100), upgrade it to 45, then back up, wipe, restore and verify. This is the path existing users took, and leaves a 45 default with a 44 rollback. | PASS, both deployments boot |
| P6 | BackShot1, Aurora 45: install from the official ISO, unencrypted, then the same round. | PASS |
| P7 | Rows in bs1-all.md and `rows.json`; bazzite.md's "Out of scope" corrected. | Committed |

Order: P1, P2, P3, then P4 and P5 side by side, then P6 and P7. A
surprise in P1 or P3 that needs a change to restore output stops the work
until the user has seen it.

Known run times: HoltTest1 on `kinoite44` took 11 minutes; its BackShot1 row
is estimated at 50 minutes. The new images are larger, so expect more.

## Risks

- **The images move.** `:stable` changes several times a month. P1 records
  each digest, and P3 uses the same ones.
- **A switched Kinoite isn't an installed Bazzite or Aurora.** It has their
  files on Kinoite's layout. Only P5 and P6 test their installers' layouts.
- **The upgrade in P5 may refuse** (signature policy, or too old a starting
  image). Then install Bazzite 45 from its ISO instead.
- **Newer btrfs features.** The rescue image must mount and make what
  kernel 7.3 uses. P3 shows this.
- **Fedora 46** will bring the same refusal again, around spring 2027. A
  row per release stays the rule, so 46 needs `kinoite46` when its beta is
  out, not after Bazzite moves.

## Decisions for the user

Decided 2026-12-26: the recommended choice for 1, 2 and 3. Decision 4 stays
open: each laptop run is asked for at the time.

1. **Where the work happens.** On `main`, in small commits (recommended:
   this is mostly a new release of a supported system), or on a branch
   `os/aurora` for Aurora's part.
2. **`kinoite44` after this.** Keep it beside `kinoite45` until Fedora 44's
   support ends (recommended: some users will still be on 44), or replace it
   now and save its farm time.
3. **Encrypted installs.** Do them next, as a separate piece for Bazzite,
   Aurora and Kinoite together (recommended), include them here, or leave
   them refused. Load already restores LUKS on openKylin's ostree. Here the
   prebuilt initramfs must find the container by `rd.luks.uuid=`; load keeps
   that UUID, so passphrase unlocking may need little. TPM2 unlocking
   would be a further step.
4. **The real-laptop runs.** P5 erases a100's internal disk. P6 erases the
   testbed the user names (x13, a100 or g3), and needs the user at the
   machine for the install. Each needs the user's word at the time.
