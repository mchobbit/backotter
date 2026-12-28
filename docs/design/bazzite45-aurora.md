# Bazzite 45 and Aurora 45 (approved)

2026-12-26. Asked for by the user after a comparison with DistroWatch's top
100. **Approved by the user 2026-12-26, with every recommended choice.** P1 is
done ("What P1 found", at the end), and so is P2 ("What P2 did", after that).
P3 is done too ("What P3 found"): its restore tests passed on all three systems,
and the user approved the restore comparison on 2026-12-28. P4 has registered
`kinoite45` ("What P4 did"): HoltTest2 passes; SticTest2 and GuestTest2 wait for
the user to accept known limits and log lines. This document extends
docs/design/bazzite.md, which holds the design; only the differences are here.
*Check* marks what no one has seen on a running 45 system yet.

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

## What P1 found

2026-12-26, on Chopin, with bko-holt 0.2.6 from `holt-bin` (0ebb18c9; its
`osrel.rs`, `ostree.rs` and `load/ostree.rs` are the same as on `main` that
day). holt was not changed.

**In short.** Kinoite, Bazzite and Aurora 45 have the shape dump and load
expect. Past the version check, dump reads all three without a warning, and
load plans all three without a problem. No restore was run: that is P3. One
thing needs more than the new rows: **dump accepts a system made with bootc's
own composefs backend, and says nothing.**

### The checks

| Check | Answer |
|---|---|
| The repository's shape: `mode=bare`, `.ostree.cfs` in each deployment, no `[ex-fsverity]` | **Yes, on all three.** No object has fs-verity (134,101, 237,527 and 208,550 files looked at). The missing `ostree.commit` label makes no difference on disk |
| Aurora: a separate /boot, and its label | **Yes, 2 GiB of ext4, with no label. From sources only**; P6 will show it. See "Aurora's installer" |
| A disk made with bootc's composefs backend is refused with a clear reason | **No.** See "bootc's composefs backend" |

### What was run

| | Kinoite 45 | Bazzite 45 | Aurora 45 |
|---|---|---|---|
| Version | 45.20261226.0 | 45.20261221 | 45.20261222.1 |
| Digest | `sha256:4ff625416bb9e5d4322f0c81c50cbae1cccd4abb9e6e3e8153c042773164f22a` (amd64), from the list `sha256:a1727ecac6a0a4aa857d1e349b1e85c00127b5550cf8d0934ed576eb8cc230a0` | `sha256:f4657136464032661431b24559223ad54e7a1f5181ab5c8718eae0a55259f94c` | `sha256:2efe6af6acf1821d2f7d77f5e369c34f31754bf9213aa6e7300e4807caa063a4` |
| Kernel | 7.3.11-300.fc45 | 7.3.9-ogc1.1.fc45 | 7.3.9-300.fc45 |
| ostree, bootupd | 2026.8, 0.4.1 | 2026.4, 0.3.2 | 2026.4, 0.3.2 |
| Used on btrfs | 4.9 GiB | 11 GiB | 11 GiB |
| Failed units | `systemd-remount-fs` | `bootloader-update` | both |

The same on all three: bootc 1.17.1, rpm-ostree 2026.3, composefs 1.0.8,
btrfs-progs 7.1, SELinux enforcing.

- `kinoite45` was built with the command in P1. The ISO's key matches both
  https://fedoraproject.org/security/ and Fedora's `fedora.gpg`.
- Bazzite and Aurora came from a plain `bootc switch` in overlays of it. No
  signature policy stopped them, and none was weakened: Kinoite's own policy
  accepts any image from ghcr.io, so **their signatures were not checked**.
  Their digests match what the registry gave separately.
- **Kept:** `~/backotter-work/kinoite45-wt/` on Chopin has the guest and its
  keys (`kinoite45/`), the ISO (`iso/`), every fact here (`facts/`) and dump's
  JSON for each system (`dumps/`). A `.janitor-hold` file protects it.
  The dumps were made past the version check, with a false os-release: look at
  them, but don't use them as test data as they are.
- **Deleted:** the overlays and the composefs disk. P3 makes them again by
  digest. The downloads took 28 and 22 minutes.
- The build and part of the Bazzite work ran in the RAM disk. The rest ran on
  `/bkoscratch`, because other sessions needed the RAM disk.

### The same as on 44

- `prepare-root.conf` says `enabled = yes` and `readonly = true`. There is none
  in `/etc/ostree`. The journal says "mounted successfully (verity=false)".
- Mounts, subvolumes and the order of `/etc` before `/sysroot`; both deployment
  roots have `+i`; two boot entries; `bootupd-state.json`;
  `bootloader=none`.
- btrfs features: `extref`, `skinny-metadata`, `no-holes`, `free-space-tree`,
  `block-group-tree`, zstd. Nothing newer. load's `mkfs.btrfs` line names them all.

### New on 45

Compared with `kinoite44` as built on 2026-11-11:

- **Boot entries start with `/boot`:** `linux /boot/ostree/default-...`, where 44
  has `/ostree/default-...`. The repository's config has `bootprefix=true`. The
  link `boot -> .` in /boot, which ostree always makes, lets the path work.
  Anaconda 45 and `bootc install` both set this at install time (from their
  sources). A Bazzite upgraded from 44 should therefore keep the old form, so
  **both forms must work.** load's check of the entries should pass with the new form, because it
  follows the link; P3's restores showed that it does.
- **fstab mounts /boot with `ro`** (44: `defaults`). Anaconda 45 writes this for
  every ostree or bootc install (from its source). load's plan leaves the `ro`
  out while it restores, as it must.

### What dump says today

- Kinoite: "this is a Fedora 45 atomic desktop (ID=fedora, VERSION_ID=45,
  OSTREE_VERSION=45.20261226.0), and bko-holt dump supports Fedora's atomic
  desktops (Silverblue, Kinoite) at 44 only"
- Bazzite: "this is Bazzite (ID=bazzite, VERSION_ID=45), and bko-holt dump
  supports only Debian 13, ..." (then the whole list)
- Aurora: "this is Aurora (Version: 45.20261222.1) (ID=aurora, VERSION_ID=45),
  and bko-holt dump supports only ..." (the same list)

All three exit with 3. To see past that, dump ran in a mount namespace of its
own where os-release said 44 (and, for Aurora, `ID=bazzite`). So **dump
had not yet run on a system it knows as `aurora`** (P3 did that). Load planned a
restore to a blank disk: no problems, and the same format, mount and
`efibootmgr` commands for all three.

### bootc's composefs backend

Aurora's image, installed as its Justfile does it (`bootc install to-disk
--bootloader grub --composefs-backend`, from its container), boots. It has
none of the three signs `ostree::detect` looks for:

| Sign | ostree | composefs backend |
|---|---|---|
| `/run/ostree-booted` | there | absent |
| Source of `/` | `composefs` | `composefs:eb3dbd8f...` |
| Kernel command line | `ostree=` | `composefs.digest=v1-sha512-12:eb3dbd8f...` |

The image and os-release are the same as on ostree. So with the version check
passed, **dump exits with 0, no warnings and `boot.ostree` null.** Its
`backup_sources` are `/boot` and `/sysroot`, with no `/`. load does refuse, but
only when the user restores, and only because "nothing in fstab or the ZFS
datasets mounts /": this fstab is empty. An installer that writes `/` to fstab
would remove even that.

A restore of such a backup should not boot (reasoned, not tried): `/` is mounted
with `verity=require`, and the archiver doesn't keep fs-verity.

This gap is there today for any such system that says `bazzite 44`. It was
not tried with other IDs, but nothing in the test above depends on the ID.
The new rows would open it to Bazzite 45 and Aurora 45.

### Aurora's installer

From sources: get-aurora-dev/iso at 283723f, Anaconda's branch `fedora-45` at
9be834b. Nothing was downloaded or run.

- Aurora's profile lists `/`, `/home` and `/var` only, but Anaconda always adds
  the platform's own partitions: `/boot/efi` (500 to 600 MiB) and `/boot`
  (2 GiB). On x86 with GRUB, /boot is ext4 by default.
- Nothing sets a label on /boot. Bazzite's `bazzite_xboot` comes from a script
  of its own (`e2label`), which Aurora doesn't have.
- Anaconda writes the whole fstab after bootc has finished, so `/` and `/boot`
  should be in it, as load needs.
- Anaconda 45 allows /boot on btrfs, so a user who partitions by hand can
  leave out a separate /boot. That stays refused.

### Where the plan was wrong

- "The design should hold with no change to dump or load beyond the rows": true
  for ostree, not for the composefs backend.
- Aurora's published os-release has no `VARIANT` or `VARIANT_ID`, though
  its current source writes both. Don't rely on them.

### What P2 needs

1. The rows, and Fedora's atomic desktops at 44 and 45. The test
   `bazzite_and_kinoite` in `osrel.rs` expects a refusal of Bazzite 45 and of
   Kinoite 45 ("at 44 only"), and must change.
2. **New: dump refuses bootc's composefs backend, whatever the ID.** Signs: the
   source of `/` starts with `composefs:` (or `transient:composefs=`, from
   bootc's source, not seen), or the command line has `composefs.digest=` or
   `composefs=` and no `ostree=`. The message should name the
   backend and say that fs-verity isn't kept. This changes no restore output.
   Do it before the rows, or in the same commit.
3. A scenario for each system, with `/boot/ostree/...` in the boot entries and
   `ro` on /boot in fstab; and one for the composefs backend.
4. A test of load's `check_script` with the `/boot` form and the link
   `boot -> .`, beside the old form.

### What later pieces should know

- **Bazzite restarts itself on its first boot.** `bazzite-hardware-setup` adds a
  kernel argument (`bluetooth.disable_ertm=1` here), which makes a second
  deployment and drops Kinoite's. Wait for that restart before taking a
  baseline (P3, P5). Aurora doesn't do this: it keeps Kinoite as its rollback,
  so P3 tests two different systems on one disk.
- **`uupd.timer` is enabled on both** (04:00, and at the next boot if missed). It
  would pull a newer image. Turn it off in the overlays.
- `bootloader-update.service` fails on both switched systems: their bootupd
  0.3.2 can't read the state that Kinoite's 0.4.1 wrote ("missing field
  `rpm_evr`"). An install from their own ISO should not have this. Compare
  failed units before and after the restore, as HoltTest1 does.
- Bazzite has greenboot, which can boot the rollback after three failed boots.
  Aurora doesn't.
- An overlay took 7.2 GiB (Bazzite) and 7.7 GiB (Aurora), on a base of 5.6 GiB.

### The os-release files

Test data for P2, as read from `/usr/lib/os-release`.

Kinoite 45:

```
NAME="Fedora Linux"
VERSION="45.20261226.0 (Kinoite)"
RELEASE_TYPE=stable
ID=fedora
VERSION_ID=45
VERSION_CODENAME=""
PRETTY_NAME="Fedora Linux 45.20261226.0 (Kinoite)"
ANSI_COLOR="0;38;2;60;110;180"
LOGO=fedora-logo-icon
CPE_NAME="cpe:/o:fedoraproject:fedora:45"
DEFAULT_HOSTNAME="fedora"
HOME_URL="https://kinoite.fedoraproject.org"
DOCUMENTATION_URL="https://docs.fedoraproject.org/en-US/fedora-kinoite/"
SUPPORT_URL="https://ask.fedoraproject.org/"
BUG_REPORT_URL="https://pagure.io/fedora-kde/SIG/issues"
REDHAT_BUGZILLA_PRODUCT="Fedora"
REDHAT_BUGZILLA_PRODUCT_VERSION=45
REDHAT_SUPPORT_PRODUCT="Fedora"
REDHAT_SUPPORT_PRODUCT_VERSION=45
SUPPORT_END=2027-12-08
VARIANT="Kinoite"
VARIANT_ID=kinoite
OSTREE_VERSION='45.20261226.0'
```

Bazzite 45:

```
NAME="Bazzite"
VERSION="45.20261221 (Kinoite)"
RELEASE_TYPE=stable
ID=bazzite
ID_LIKE="fedora"
VERSION_ID=45
VERSION_CODENAME="Kinoite"
PRETTY_NAME="Bazzite"
ANSI_COLOR="0;38;2;138;43;226"
LOGO=bazzite-logo
CPE_NAME="cpe:/o:universal-blue:bazzite:45"
DEFAULT_HOSTNAME="bazzite"
HOME_URL="https://bazzite.gg"
DOCUMENTATION_URL="https://docs.bazzite.gg"
SUPPORT_URL="https://discord.bazzite.gg"
BUG_REPORT_URL="https://github.com/ublue-os/bazzite/issues/"
SUPPORT_END=2027-12-08
VARIANT="KDE"
VARIANT_ID=bazzite
OSTREE_VERSION='45.20261221'
BUILD_ID="Stable (F45.20261221)"
BOOTLOADER_NAME="Bazzite Stable (F45.20261221)"
IMAGE_ID="bazzite-45.20261221"
```

Aurora 45 (the same on ostree and on the composefs backend):

```
NAME="Aurora"
VERSION="45.20261222.1"
RELEASE_TYPE=stable
ID=aurora
ID_LIKE="fedora"
VERSION_ID=45
VERSION_CODENAME="Stargazer"
PRETTY_NAME="Aurora (Version: 45.20261222.1)"
ANSI_COLOR="0;38;2;60;110;180"
LOGO=fedora-logo-icon
CPE_NAME="cpe:/o:universal-blue:aurora:45"
DEFAULT_HOSTNAME="aurora"
HOME_URL="https://getaurora.dev/"
DOCUMENTATION_URL="https://docs.getaurora.dev"
SUPPORT_URL="https://github.com/ublue-os/aurora/issues/"
BUG_REPORT_URL="https://github.com/ublue-os/aurora/issues/"
SUPPORT_END=2027-12-08
OSTREE_VERSION='45.20261222.1'
BUILD_ID="34ca6d5"
IMAGE_ID="aurora"
IMAGE_VERSION="45.20261222.1"
```

## What P2 did

2026-12-27. **State: the code is committed. bko-holt's full test suite and
bko-mondo's tests pass. No restore was run in P2: P3 did the restores.** What a
restore writes should be the
same as before, for every system that was supported already. One line of `load`
was changed to keep it so: `load` takes a directory on the ESP that has the name
of a supported system for that system's own, and may then write GRUB to another
one. The new `aurora` row would have added `EFI/aurora` to those names. It is
left out (`others_vendor_dir` in `load/commands.rs`), because Aurora's own
loader is in `EFI/fedora`.

- **Dump refuses bootc's composefs backend** (`composefs_backend` in
  `holt/src/ostree.rs`, called in `dump_with` before the check of the ID, so
  the ID doesn't matter). It exits with 3, as dump's other refusals do. Either
  sign is enough:
  - `/` is an overlay whose source starts with `composefs:` or `composefs=`,
    with or without `transient:` before it. ostree's source is `composefs`
    and nothing more. The review of P2 confirmed the `transient:` form in
    bootc's source; no one has seen it on a running system.
  - The kernel command line has a word that starts with `composefs=` or
    `composefs.digest=`, and none of ostree's own signs is there:
    `/run/ostree-booted`, the source `composefs`, an `ostree=` word. This
    sign isn't used in a system opened by `bko-holt source open`: the command
    line there is the rescue stick's.

  The message says that the backend *can* require fs-verity. A `?` before the
  digest on the command line allows files without it.
- **The rows:** Bazzite 45 and Aurora 45. Fedora's atomic desktops are taken at
  44 and 45 (`FEDORA_ATOMIC` in `osrel.rs`). 46, Bluefin and Aurora 44 stay
  refused. The check takes any system with `ID=fedora` and an `OSTREE_VERSION`
  at those releases, not only Silverblue and Kinoite (bazzite.md, decision 2).
  Fedora CoreOS and IoT would pass it too. Only Kinoite has been looked at.
- **Tests:** P1's three os-release texts; a scenario for each system with the
  new boot entries and `ro` on /boot, dumped and planned; Aurora on the
  composefs backend, refused under six os-release texts; Kinoite and Bazzite
  44, openKylin and deepin, not refused; load's `check_script` with both forms
  of the boot entries.
- **bko-mondo** has its own table of holt's systems, and its tests compare the
  two. It has the new rows now, as systems that Mondo can't back up.

**Left for later pieces**

- P3: any restore (done since). What a Bazzite upgraded from 44 really has in
  its boot entries is seen only in P5.
- P4: `kinoite45` in `testvm/test2/classes.json`, the limits, estimates and
  RAM sizes, SticTest1 and HoltTest1's family 1F, `holt/tests/corpus`, and
  bko-mondo's `tests/matrix.tsv`, which has a row for each guest.
- P7: `bs1-all.md`, `rows.json`, and "Out of scope" in bazzite.md.
- Not planned: `bko-holt source open` (a backup of a system that is switched
  off, from the rescue stick) looks for an `/etc/fstab` and an os-release at the
  top of a file system. By its code it opens neither kind of image-based system
  here; that was not tried.

## What P3 found

2026-12-28, on Clementi. **State: HoltTest1 passed on all three systems, and the
user approved the comparison the same day.** bko-holt 0.2.6 was built from
958a9cc54, which includes P2, and read each system's real os-release. The
archiver was the shipped rustic-bko (round rel22). The images are P1's, by the
same digests. No restore output had to change.

| | Kinoite 45 | Bazzite 45 | Aurora 45 |
|---|---|---|---|
| Run | `p3k2/kinoite45` | `p3b1/kinoite45-bazzite` | `p3a1/kinoite45-aurora` |
| Result | PASS | PASS | PASS |
| Time | 23 min 20 s | 16 min 52 s | 16 min 58 s |
| Default deployment | Kinoite 45 | Bazzite 45 | Aurora 45 |
| Rollback deployment | Kinoite 45 | Bazzite 45 | Kinoite 45 |
| Both boot, before and after | yes | yes | yes |
| Failed units, default | `systemd-remount-fs` | `bootloader-update` | both of these |
| Failed units, rollback | `systemd-remount-fs` | `bootloader-update` | `systemd-remount-fs` |
| Dump's warnings | none | none | none |
| `ostree fsck` | 66 commits, no errors | 323, no errors | 323, no errors |
| Paths compared | 540,225 | 828,124 | 713,988 |
| Peak disk | 12.3 GiB | 18.1 GiB | 18.6 GiB |

The failed units were the same before the backup and after the restore. The
records are in `/bkoscratch/holttest1d/<run>` on Clementi: `report.txt`,
`logs/fsjudge.txt` (files), `logs/judge.txt` (dumps), and `logs/probe-src.txt`
and `logs/probe-dst.txt`.

**The same before and after**, by a read-only script run in both systems
(`HT_PROBE`): the repository's config, refs and origins, the composefs digests,
the boot links and entries, a hash of each file in /boot and on the ESP,
bootupd's state, grubenv, fstab with its `ro` for /boot, the mounts, and the
changes in /etc. On Kinoite and Bazzite one line differs: `systemd-run` printed
an "invocation ID" before the restore and not after.

**Differences in the files.** The judge counted none. It set these aside, under
its existing rules:

| | Kinoite 45 | Bazzite 45 | Aurora 45 |
|---|---|---|---|
| Hard-linked symlinks restored as separate symlinks | 95,928 | 132,646 | 109,819 |
| `var/log/bko-holt` and its `load.log`, added by load | 2 | 2 | 2 |
| Time of `var/log`, changed by that | 1 | 1 | 1 |

The archivers link regular files again, but not symlinks. Those symlinks are all
in `ostree/deploy` and `ostree/repo`. Each one has the right target, owner,
label and times, and every regular file kept its links. A second script, which
sets nothing aside, listed the same paths and no others.

**Differences in the dumps.** None in 837, 842 and 846 fields. Set aside: 32, 35
and 40 fields that a new file system or a new boot always changes (times, space
used, btrfs generations and subvolume UUIDs, zram and, on Aurora, device
numbers).

**load's warnings.** Two lines in each run: 19 files on the ESP had the inode
flag 0x40000000, which the file system there doesn't take. Other guests' runs
have the same lines. The comparison shows no difference in flags.

**bootc's composefs backend.** Aurora 45 was installed with it, booted, and
refused by dump with exit 3 and the message P2 wrote.

**One change to the harness.** HoltTest1 picks the rollback by writing grubenv,
which failed on the first Kinoite run (`p3k1`) because 45 mounts /boot `ro`.
For guests named `kinoite45*` it now makes /boot writable for that one command
and then `ro` again. The judge and its lists are unchanged. The code is a
`# t2-only: ro-boot` block in `ht1.sh`, which keyed no HoltTest cell then (since P4,
only `holt:kinoite45`).

**What later pieces should know**

- P4: `kinoite45`'s entry in `testvm/test2/holt/spec.json` needs
  `only:testvm/holttest1d/ht1.sh#ro-boot`, as openKylin's has for `kylin`. Then
  `ro-boot` can come out of `BY_HAND` in `testvm/test2/stic/check-manifests.py`.
- These runs worked on an SSD (`HT_RAM=0`), not in RAM. The memory peak was
  5.0 GiB, for Bazzite.
- Not tested: Bazzite's or Aurora's own installer's layout (P5, P6), and the
  shipped bko-holt in `holt-bin`, which P3 didn't use.

## What P4 did

2026-12-28. **State: `kinoite45` is registered beside `kinoite44`. Its corpus dump
and golden plan are in, and the guest is published to vm-store as
`i5def7af1ec31c421`, on all six hosts. HoltTest2 passes. SticTest2 and GuestTest2
don't count as passed yet.** Merged into `main` as ccd9fc0de.

**The first runs (2026-12-28)**

- **HoltTest2:** PASS on Cinqcent, in the RAM disk (`t2h-20261228T1912-4e86`,
  12 min 51 s). 0 differences in the files and in the dumps, and the restored
  rollback boots. Peaks: 9.1 GiB of RAM disk and 3.9 GiB of memory.
- **SticTest2's check, by hand:** the first trial's pass was false ("The false
  pass", below). With the fix, trial `p4t2` on Cinqcent gave 64 PASS, 8 LIMIT and
  0 FAIL on Kinoite 45 and on Kinoite 44, need for need the same. Two of the
  limits, both on ext4, aren't in `limits.json`: the user is asked.
- **GuestTest2:** TO-CLASS on Chopin (`t2v-20261228T1913-c307`). Every check of the
  system passed or gave a known limit. 24 log lines are new for this guest: 23 are
  accepted for `kinoite44`, and the other is `systemd-tmpfiles[N]: fchmod() of /
  failed: Read-only file system`. The user is asked.

**Registered**

- **Test2:** a HoltTest2 source in family 1F, a GuestTest2 guest and a SticTest2
  check. Nothing is held (`holds.json`), because its dump is in the corpus.
- **HoltTest1:** families, `holttest1all.batch`, the RAM-disk size (14 GiB, and
  5 GiB of memory) and RescueGrind1's list. The size is measured: the peaks of
  P3's run `p3k2`, by `ram-size.sh`'s rule. It is one run, on an SSD.
- **The `ro-boot` block** in `ht1.sh` now keys `holt:kinoite45`, and only that.
  A second block of that name makes HoltTest1 fail if the report lacks the
  restored rollback's boot, as it does for `kinoite44`.
- **SticTest1:** `testvm/stictest1/kinoite45/check.sh`. All that runs in the guest,
  and the judge, are `kinoite44`'s files. Two of them changed after the trial.
- **Corpus:** the dump of `p3k2`, collected and redacted by the usual tools. The
  golden plan differs from `kinoite44`'s only in what newer dumps say of FAT,
  btrfs and ext4's orphan file size (`orphan_file_size=128`).
- **bko-mondo:** a row that says Mondo can't back it up, as for `kinoite44`.
- **`rebuild-one.sh`** can build it again. It takes what the `:45` tag names then.

**The false pass (trial run `p4t1` on Cinqcent, 2026-12-28)**

- **What happened:** the check passed with one result, the non-root backup. The
  judge had crashed for btrfs, ext4 and vfat, so nothing had judged them.
- **Cause:** Fedora 45 has Python 3.15, which no longer has `load_module()`.
  `kinoite44`'s `judge.py` loaded `fsmeta.py` with it. `inner.sh` ignored the crash,
  and `check.sh` looked only for FAIL lines.
- **Fix:** `judge.py` loads `fsmeta.py` in a way that Python 3.13 to 3.15 all have. A
  judge that crashes or gives no result is now a FAIL for its file system, in
  both Kinoite checks, and `NEED_FILTER` can't hide it. Unit tests cover both.
- **What the trial's records say:** the fixed judge, run on the Mac on a copy of
  them, gives no FAIL: 65 passes and 8 limits with the non-root line, as many as
  `kinoite44` has. This doesn't replace a new run.

**Estimates, not measurements**

- SticTest2's time (404 s) and GuestTest2's (951 s) are `kinoite44`'s. The 951 s is
  the median of its 57 measured runs, passed or not.
- HoltTest2's (1400 s) is measured, but on a busy host's SSD. In a RAM disk it
  should be shorter.

**Known limits carried over, not seen on 45 yet**

- GuestTest2: the four that `kinoite44` has. P1 and P3 saw two of them on 45: the
  failed `systemd-remount-fs`, and so the state "degraded". P3 also saw one error
  from `findmnt --verify`, but not its text. The fourth, `/` shown as full, is
  expected of composefs.
- SticTest2: `kinoite44`'s four btrfs and three FAT limits. One of them, the
  restore onto `compress=zstd:1`, stays listed although `kinoite44`'s own runs have
  always passed it. The trial's records pass it too.
- **Left out:** `kinoite44`'s two ext4 limits (birth times; project IDs). The trial's
  records show both on Kinoite 45. So the first SticTest2 run will report both as
  new limits, and someone must then accept them.

**Not registered, on purpose**

- BackShot2: `kinoite45` is in its `EXCLUDE` list, as "later". The user chose to
  keep `kinoite44` whole there; that choice is still to be made for this one.
