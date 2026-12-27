# BackShot2All: all of BackShot2, every OS family, fresh (plan, agreed)

2026-11-14. Plan agreed with the user in conversation.
Revised the same day: parallel lanes, and the word runs early.
**Status (2026-12-17):** A0, A1, the Linux lane (A2, A7, A9), Sculpt OS of
A6 (2026-12-03), A3 for Linux, and A4-A6's families with their tier 0 are
built ("A3-A6, built" below); A4-A6's tiers 1 and 2 and A8 are not.
**2026-12-20:** tiers 1 and 2 of A4-A6 are built, unproven on the farm:
the 14 BSD sources ("A4's tiers 1 and 2, built"), illumos' four HoltTest2
guests ("illumos at tiers 1 and 2, built"), Haiku's tier 1 ("Haiku's tier
1, built") and Redox's ("Redox's tier 1, built"; haiku6 and redox are BIOS:
no tier 2).  `bs2 BackShot2All` runs 93 sources at tiers 0 and 1 (every
Linux source with a family, ZFS, md and more than one disk too, Sculpt OS,
the BSDs, illumos' four, Haiku and Redox; tier 2 for the UEFI ones) and 2
at tier 0 only (omnios58 and omnios58-mirror: not HoltTest2 sources, so
ht1-bsd.sh's case mode doesn't take them), and lists
their tiers 1 and 2, 16 other sources (A8's 2, "later"'s 14) and tier 3
as SKIPPED: PARTIAL PASS at best.  **Nothing built
2026-12-17 has run on the farm: it waits for Bigfoot** (the farm proofs in
"A3-A6, built", then a full run).  How Bigfoot (`linux-og`) starts it:
"Starting it from Bigfoot" below.
Since 2026-11-25 a space preflight, leaner tools and slimmed big sources
("Room, slimming and placement" below): vanilla3 is off the SSD lane, and
`plan` says ~7.8 h on six hosts.  The first full run (bs2all-20261125-120413)
was paused and then **aborted by the user** the same day ("The first run,
aborted" below); the next run starts fresh from current main, when the user
says so.
It fills in the word that `docs/design/backshot2.md` ("Words") reserved:
"`BackShot2All` | reserved for all of BackShot2, fresh, later". est. marks an
estimate. `backshot2.md` is `docs/design/backshot2.md`; its words (case,
tier, the three rules, INVALID, the corpus) are used as defined there.

## Summary

- **BackShot2All** runs BackShot2's generator, fresh, over every source of
  every OS family bko-holt supports: Linux, the BSDs, illumos, Haiku, Redox
  and Sculpt OS. It includes the ZFS, md and multi-disk guests, BackShot2Alpine's
  full run, the corpus, the leftovers set and 5 Thinkpad cases.
- **It is a superset of BackShot2Alpine** (the user's choice): one tool
  (`testvm/backshot2/bs2`), one generator, case format and corpus. Content
  drift and the option sweep, which are Alpine-only in milestone 1, extend to
  every source.
- **Shape stays the same** in this version. Shape changes (`/home` split,
  adding or removing LUKS or LVM, UEFI and BIOS, GPT and MBR) are BackShot2
  phase 2. They are specced after BackShot2All passes once, and join All when
  built.
- **The word runs early** (the user, 2026-11-14, replacing "waits for all
  of it"): `BackShot2All` runs every family that is built and lists each
  unbuilt one as SKIPPED (unbuilt: A-piece named) in its plan and report. A
  run with any SKIPPED family is a partial All: it reports PARTIAL PASS, not
  PASS, and doesn't count as the full All in CarpetBeater's record.
- **Size:** about 66 sources today. The QEMU tiers have ~1,250 cases, and a
  run is ~15-16 h on the four hosts (est.).
- **Build:** 16 days of effort (est.), built in parallel lanes: about a week
  of calendar time (est.) to all families, with the first (Linux) run after
  about 4-5 days (est.).

## Naming

The naming rules are the same as for the QEMU tests: the number is the
generation, a suffix narrows the scope, and All means the whole generation,
fresh. So:
- `BackShot2Alpine` is BackShot2 narrowed to Alpine;
- `BackShot2 [SOURCE...] [N]` covers named sources, drawing what the ledger
  says is due;
- `BackShot2All` covers every source and every set, fresh: ledger rows don't
  excuse a case. This matches HoltTest2All, SweepTest2 and HoltTest1All.

"All" means all of BackShot2 *as specced*. When phase 2 (shape changes)
lands, All grows to include it, the way HoltTest1All grew with the guest list.

## Sources

Sources are every guest in HoltTest2's corpus list
(`holt/tests/corpus/index.tsv`) **at run time**, so the distros being added
(AnduinOS, elementary, KDE neon, BigLinux, Garuda, PikaOS) join without an
edit here. It also takes BackShot1 library runs (`run:...`) for the Thinkpad
tier. Counts as of today, est.:

| Family | Sources | Count |
|---|---|---|
| Alpine | `alpine324`, `-uefi`, `-lvm`, `-luks` (BackShot2Alpine's) | 4 |
| Other Linux, one disk | aerynos, arch, artix-dinit, artix-s6, biglinux, cachyos, chimera, chimera-uefi, debian12, debian13, devuan6, endeavouros, endeavouros-grub, fedora44, fedora44-uefi, gentoo, gentoo-systemd, kinoite44, manjaro, mint22, mx25, nixos2605, omarchy, pop24, rocky10, rocky10-lvm, tumbleweed, ubuntu24, ubuntu26-luks, ubuntu26-uefi, vanilla3, void-musl, zorin18 | 33 |
| Linux ZFS, md, multi-disk | cachyos-zfs, chimera-zfs, debian13-zfs, debian13-stack, fedora44-raid, proxmox9, proxmox9-mirror, rocky10-raid5, ubuntu26-raid, ubuntu26-zfs, ubuntu26-zfsmirror | 11 |
| BSD | freebsd14, freebsd15, freebsd15-mirror, ghostbsd26, ghostbsd26-zfs, hardenedbsd15, hardenedbsd15-zfs, dragonfly6, netbsd11, openbsd8, alpinebsd | 11 |
| illumos | omnios60, omnios60-mirror, oi2610, oi2610-bios | 4 |
| Haiku, Redox, Sculpt OS | haiku6, redox, sculpt2610 | 3 |
| | | **66** |

**Proxmox VE 9** (2026-11-15, docs/design/proxmox.md): `proxmox9` (ZFS raid0)
and `proxmox9-mirror` (raid1, an ESP on each disk) join the ZFS row. (The
other guests added since 2026-11-14, PikaOS, Kali, KDE neon and the rest,
join at run time as Sources says, and aren't counted here.) Their own rule
is built: the `proxmox-boot` trait (`bs2lib/families/proxmox_boot.py`:
proxmox-boot-tool's unmounted ESPs, which load rebuilds from the volume IDs
it lists), with their golden in `tests/golden/linux.json`; the unit tests'
smoke draws 300 cases of each, all valid under the rules (tier 0's dry runs
not run yet). Their tier 1 and 2 (source map, `SECS`) are A2's, their drift
on the mirror's second disk A3's: about 15 min more agent time for each
lane (est.). A run gains 2,000 tier 0 cases (~10 min), 40 tier 1 and 10
tier 2 cases (both are UEFI): ~4 slot-hours at ~5 min a case, about 0.5 h
of wall clock over 8 slots (est.). Room per case as HoltTest1's
(`holttest1d/ram-sizes.tsv`): D 9 and 13 GiB, MEM 4, so
`proxmox9-mirror`'s cases stay on Chopin and Cinqcent (a small host's
10 GiB RAM disk doesn't hold D 13), as `ubuntu26-zfsmirror`'s (D 15) do.

**Solus 4.9** (2026-11-15, docs/design/solus.md): `solus49` is one of those
run-time joiners (its corpus dump is in `index.tsv`), with no module of its
own. The registry makes it `linux` with the `systemd-boot` trait:
clr-boot-manager's loader entries are BLS ones, and its initrds are
prebuilt, so no generator trait (`tests/test_families.py` names it; the
smoke draws 300 valid cases). It is the one source whose ESP is `/boot` and
out of fstab. Nothing here needs to know: tiers 1 and 2 run inside ht1.sh,
whose `SOLUS_BOOT` runs `clr-boot-manager mount-boot` before each dump, and
judge.py's `SOLUS_KEPT` holds the whole ESP to the source's bytes. It isn't
in `tests/golden/linux.json` yet, as Kali and the other late joiners aren't.

**Guix System 1.5.0** (2026-11-24, docs/design/guix.md): `guix15` (UEFI,
ext4) and `guix15-bios` (BIOS, Btrfs `@`, `@home`, `@gnu`) join the
one-disk row with a family of their own, `bs2lib/families/guix.py` (golden
`tests/golden/guix.json`; they leave `linux.json`): no renumbering of the
swap (config.scm's swap-devices isn't in the dump) or, with two or more
generations, of a partition mounted outside / and the store (older
generations' fstab isn't either); rule 3 over every generation's boot
parameters; content recipe `guix-small-1`; tier 0 with dry runs in the
system profile's tools. `bs2` runs them (`GUIX_SOURCES`, tier 2 for
`guix15` only), each case at HoltTest1's room (D 7/6, MEM 4: a host whose
`cmp-run.sh --ceiling` holds it, so not choubox's 3.0 6.0; `held()` leaves
such a host out of a source's holders). First run bs2a-20261124-1028: tier 0 229 + 220 PASS, tier 1 and 2
guix15 10 + 3 PASS, guix15-bios 7 PASS and 3 harness FAILs (fail-007,
fail-008); fail-006 (bko-holt: renumbering / left grubx64.efi's prefix
naming the old partition) was written by hand from guix15's image; all
three fixed (e8cbfd4 for bko-holt). Second run bs2a-20261124-1111 with the
fix: tier 0 229 + 220, tier 1 20 + 20, tier 2 5, all PASS (~235 s a guix15
case, ~153 s a guix15-bios one, contended). On
BIOS the same prefix is in core.img (LZMA-compressed, written back by
grub-bios-setup), which load can't renumber: the generic rule 3 already
draws no renumbering of guix15-bios's / (grub.cfg searches by label), and
that stays a bko-holt limit, not drawn.

**Vanilla OS 3** (2026-11-15, docs/design/vanillaos.md): `vanilla3` (ABRoot
v2: two btrfs roots on thin LVs of `vos-root`, the init LV, an ext4 /boot
and a btrfs /var on `vos-var`, one disk, UEFI with Secure Boot) joins the
one-disk row. Its rules are built: the `abroot` trait
(`bs2lib/families/abroot.py`: the master grub.cfg's entries, each root's
abroot.cfg, ABRoot's kargs as rule 3 texts; load restores both roots, the
init LV and /boot as they were) and the generic `lvm-thin` trait
(`lvm_thin.py`: no `lv_split` or `lv_resize` of a thin pool's data,
metadata or spare LV, which load's lvcreate sizes and places itself), with
its golden in `tests/golden/linux.json`; the smoke draws 300 cases, all
valid (tier 0's dry runs not run yet; Vanilla's root has no sfdisk, so the
table's dry run takes the host's). Its tier 1 and 2 are A2's, and they
can't run in RAM: HoltTest1's room for it is D 30 GiB
(`holttest1d/ram-sizes.tsv`), over every RAM disk, so its cases need a
`/bkoscratch` mode in `bs2-host` (as ht1-queue.sh's `DISK_OVER=1`) on Chopin
and Cinqcent only. A run gains 1,000 tier 0 cases (~5 min), 20 tier 1 and 5
tier 2 cases at ~20 min each (two restored boots, one per root, as
HoltTest1's): ~8 slot-hours, ~4 h of wall clock on one disk slot per big
host (est.), so it should start first.

**Known findings are steered around, not waited for** (backshot2.md's
`generate.KNOWN` rule). OpenBSD's rustic-bko restore OOM in the 3 GiB image is
blocked until rustic_core bounds restore memory. Its tier 1 cases therefore
stay a corpus case, not a reason the word refuses. Haiku runs rustic-bko only,
as everywhere.

## What it runs

| Set | Per source (non-Alpine) | Alpine | Tier |
|---|---|---|---|
| tier 0 | 1,000 cases | 1,000 | plan and dry runs |
| tier 1 | 20 cases | 200 | QEMU |
| tier 2 | 5 cases, UEFI sources only | BackShot2Alpine's share | QEMU, NVRAM kept |
| corpus | every case in `cases/`, tier 1 | the same | 1 |
| leftovers | the set (L1-L9), strict | | 1 |
| tier 3 | 5 Thinkpad cases in all, from BackShot1 library runs, rotating distros | | the Thinkpad |

- **Content drift and the option sweep** go to every source. The content
  recipe is per filesystem, with only what that filesystem holds: ext4, XFS,
  btrfs, ZFS, UFS/FFS, HAMMER2, BFS, RedoxFS, FAT. `--no-nvram` and
  `--removable` are drawn only where the firmware is UEFI.
- **Tier 3** stays at 5 cases per round (the user, 2026-11-12). Their sources
  are BackShot1 library runs, a different distro each round in rotation. LUKS
  cases unlock from the key file on mybig512 (`bs1-luks-unattended`), so
  they're hands-free. Anything still needing a typed passphrase or the console
  goes first in the Thinkpad block (front-load rule).

**Wall clock (est.):**
- ~1,160 non-Alpine tier 1 cases at ~4-5 min each (BSD and illumos slower)
  come to about 87 slot-hours. Over ~8 RAM-limited slots across the four
  hosts, that's ~11 h.
- Tier 2 adds ~1.5 h, BackShot2Alpine's part ~2 h, and the corpus and the
  leftovers set ~1 h.
- **About 15-16 h**, an overnight-plus run. The Thinkpad's 5 cases add
  ~1-2 h at the end.
- `bs2 BackShot2All plan` prints the real figure from the hosts' slots and
  each source's measured seconds (`SECS` per source, from B12).

## Fit

- **Ledger:** Test2's ledger, family `bs2`, keyed as backshot2.md says (case
  hash, bko-holt and rustic-bko sha256, source generation). All writes rows
  like any run, but ignores them when choosing cases.
- **Placement:** bs2's existing `split()` sends each case to a host that holds
  its source, by slots (hosts.json `bs2_slots`). Cage and Copland take only the
  guests their caches hold. Every run stays in RAM under `cmp-run.sh
  --reserve`, WEAR_TAG `bs2`, and keeps within HoltTest2's per-source wear
  budgets for the big guests.
- **Non-Linux tier 0:** a Linux host can't chroot into a BSD, illumos or Haiku
  root to run its own `newfs`, `gpart` or `zpool` dry runs. For those sources,
  tier 0's dry runs run in one booted source guest per source and host, batched,
  so the 1,000 cases cost one boot, not 1,000.
- **CarpetBeater:** BackShot2Alpine every round, as now. **BackShot2All takes
  its place every second round** (about monthly), and once after any change to
  load's command code (`holt/src/load/commands.rs`). Until the word is built,
  CarpetBeater runs BackShot2Alpine every round.

## What must be built first (est.)

| # | Piece | Effort |
|---|---|---|
| A0 | BackShot2Alpine run to phase 1's end (backshot2.md), measured with the reuse switches on and off | 0.5 d |
| A1 | B11, grown: rule 2 tables and source quirks for the other Linux sources: dracut, mkinitcpio, booster, systemd-boot, shim, Limine, snapper, ostree (kinoite44), ABRoot and LVM thin pools (vanilla3: `abroot`, `lvm-thin`, built 2026-11-15), NixOS generations, Gentoo, Chimera. Plus rule 3's loader paths (Limine, systemd-boot entries, NixOS's generated GRUB) | 3 d |
| A2 | B12: tier 1 and 2 for those sources: source map, `SECS` per source, which cases go to tier 2; a `/bkoscratch` mode for sources over the RAM disk (vanilla3, D 30 GiB) | 1 d |
| A3 | ZFS, md and multi-disk drift, shared by Linux, BSD and illumos: ashift, vdev partitions placed and sized, md metadata version and offsets, per-disk targets, member placement. Rule 3 for pool and array names (Linux sources built 2026-12-17 with the generic drift; A3's own drift not: a new GENERATOR) | 2 d |
| A4 | BSD: rule 2 tables (gpart, newfs, bsdlabel and disklabel for OpenBSD and NetBSD, HAMMER2), tier 0 dry runs in a source guest, rule 3 (`/dev/ada0p2` in fstab, `vfs.root.mountfrom`, boot code) (families and tier 0 "plan" built 2026-12-17; tiers 1-2 with UFS/FFS content 2026-12-20; dry runs and own drift not) | 4 d |
| A5 | illumos: EFI and VTOC labels, ZFS root, the loader and bootadm, rule 3. OmniOS's guests and OpenIndiana's, whose `oi2610` adds UEFI (an ESP nothing mounts), a boot environment with a `/var` child and the dump volume; and inactive boot environments, which come back as full copies since FO3 (openindiana.md), so a case's target must hold them (family and tier 0 "plan" built 2026-12-17; tiers 1-2 for HoltTest2's four guests 2026-12-20, omnios58's two not) | 1.75 d |
| A6 | Haiku, Redox, Sculpt OS: partition drift, BFS block size, their rule 3 (Sculpt OS built 2026-12-03; Haiku's and Redox's families and tier 0 2026-12-17; Haiku's and Redox's tier 1 2026-12-20, no tier 2: both BIOS) | 1.5 d |
| A7 | Content recipes per filesystem | 1 d |
| A8 | B10: tier 3 glue, a case onto the Thinkpad through backshot1. Copy the library runs' `layout.json` and repositories from mybig512 to a host | 0.75 d |
| A9 | The `BackShot2All` word, its `plan`, SKIPPED families (naming the unbuilt piece) and PARTIAL PASS, its report | 0.5 d |
| | **≈ 16 d** of effort, then a first run and its fix cycle | |

**Order: parallel lanes** (the user, 2026-11-14).
1. **Serial start:** A0, then A1. A1 also fixes the **family interface**: one
   module per family under `testvm/backshot2/bs2lib/` (its rule 2 tables,
   quirks, rule 3 paths, content recipe hooks), registered in one table, so
   later lanes add files rather than edit the same generator code.
2. **Parallel lanes, one session each, once A1 lands:** A2+A7 (Linux tiers and
   content recipes), A3 (ZFS, md, multi-disk), A4 (BSD), A5 (illumos), A6
   (Haiku, Redox, Sculpt OS), A8 (Thinkpad tier). Each lane owns its family
   module and its tests; shared files (the registry, `generate.KNOWN`, the
   README) are edited by one lane at a time, in small commits on main.
3. **A9 early:** the word with SKIPPED families lands with the Linux lane, so
   the first partial `BackShot2All` runs as soon as A2+A7 are in. Each later
   lane's family joins the next run.

Each family can also run under `BackShot2 SOURCE...` as soon as it's built.
**Re-estimate after A0 and A1:** their measured time sets the rate for the
rest (recent specs of this size ran well under their estimates).

### A0 and A1, measured (2026-11-14)

**A1** (be13648) took about 1 h of agent time against its 3 d estimate
(53 min wall clock, ~25 of it queued for a host). Its tier 0 smoke: 100 of
100 PASS on each of 45 Linux corpus guests.

**A0** took about 11 h of wall clock against its 0.5 d. Most of that went on
two harness bugs the first real run found, plus host contention:
- **False PASSes (022f00e).** A resumed rescuer read its targets' sizes from
  images QEMU had locked, so ht1.sh's phase loop died partway and still
  printed `RESULT: PASS`. The first run (bs2a-20261114-0655) was void. A PASS
  now needs every phase in both the report and `phases.tsv`.
- **Tier 2 never booted the restored disk (d5e8686).** OVMF matched its boot
  option by device path and rank, which moved between the two boots.
  `vm-run --disk-ports` puts each disk behind its own root port in both.
- **Generations moved mid-run.** Chopin's Alpine guests were updated at
  06:06, and Copland, Cage and Chopin moved to the vm-store's images at 12:00.
  A run must keep to hosts at one generation (`--hosts`). The tier 2 cases
  were therefore drawn again at the new generation, on Cage and Copland.
- **Contention.** Other sessions' reservations held Cinqcent to 2 of its 5
  slots most of the day, and it was off 10:00-11:20 for an NVMe swap.

Phase 1 results (run bs2a-20261114-0827, tier 2 in bs2a-20261114-t2n):

| | Result |
|---|---|
| tier 0 | 4,000 of 4,000 PASS (1,000 a source), with dry runs, ~0.28 s a case |
| tier 1 | alpine324 200/200, -lvm 200/200, -uefi 198/200 + 1 vm-mount flake (PASS on replay) + 1 HARNESS (another session's QEMU held a port), -luks 190/200 at 18:00 (the last 10 still queued on contended Cinqcent, none failed) |
| tier 2 | 30 of 30 PASS (10 each, uefi, lvm, luks) |
| tier 3 | not run: needs B10 (A8) |
| corpus | the five open findings (fail-001 to fail-005) still fail at their own checks, at tiers 0 and 1 |

No FAIL was a bko-holt finding, so nothing new was shrunk into `cases/`.

Seconds per tier 1 case (mean `wall_s` of PASSes):

| Source | Free host (Cage, Copland), reuse on | Reuse off | Cinqcent, contended |
|---|---|---|---|
| alpine324 | 40.3 | 73.5 (25 cases) | |
| alpine324-uefi | 56.4 | | 85.7 |
| alpine324-lvm | 59.8 | | 113.5 |
| alpine324-luks | 84.0 | | 140.5 |

- **Reuse on** saves about 45% (alpine324: 0.2/4.6/22.9/11.6 s for
  source/backup/rebuild/verify, against 12.5/5.1/40.1/15.0 off), with
  identical verdicts on the same 25 cases.
- **Tier 2:** 52-71 s for uefi and lvm, 74-98 s for luks.
- **Contention:** a contended big host runs a case 1.5-1.7 times slower than
  a free small one. Plan by the contended figure.

**Re-estimate.** Code ran at about a twentieth of its estimate; first real
runs ran at about twice theirs, because they find harness bugs and wait for
hosts. Each lane is therefore about 2-4 h of agent work plus one first real
run and its fix cycle, which is half a day to a day of wall clock.

| Lane | Was | Now (agent / wall clock) |
|---|---|---|
| A2+A7 (+A9) | 2.5 d | ~4 h / 1 d: the most sources, first tier 1 for 45 guests |
| A3 | 2 d | ~3 h / 1 d: big multi-disk guests, wear budgets |
| A4 | 4 d | ~4 h / 1-1.5 d: tier 0 in a booted guest is new code |
| A5 | 1.5 d | ~2 h / 0.5 d, after A3's zfs trait |
| A6 | 1.5 d | ~2 h / 0.5 d (Sculpt OS built 2026-12-03) |
| A8 | 0.75 d | ~2 h / 0.5 d, plus the user's go-ahead to wipe the Thinkpad |

All six in parallel: about 1.5 days of wall clock to the first full
`BackShot2All`, bounded by host time, not code. The full run's own length
(about 15-16 h above) stands, at the contended rate.

### The Linux lane, built (2026-11-24)

A2, A7 and A9 in about 3 h of agent time against their ~4 h / 1 d (review
and one smoke round included).  testvm/backshot2/README.md "BackShot2All"
says how it works; in short:

- **A2** (9ec34de, e3e00a1, ec57929, 045bc14): `bs2lib/sources.py` reads the
  corpus at run time and classes each amd64 guest built (54: every one-disk
  Linux source with a family) or SKIPPED by piece: A3 15 (ZFS, md, more
  than one disk, from the dumps; includes ubuntu24, truenas25, void-zbm and
  -enc), A4 14, A5 4, A6 3, A8 2 (the realworld dumps), later 2
  (guix15-luks, LUKS1; uc24-fde); since 2026-12-02 A3 16 and later 3, with
  guix15-zfs (its /home and /data pool) and guix15-lvm (LVM on LUKS1),
  docs/design/guix.md "guix15-lvm and guix15-zfs"; since 2026-12-03 55 built
  and A6 2 (haiku6, redox).  UEFI from the dump; seconds a case
  measured for Alpine and Guix, else 0.7 of HoltTest1's (est.).  vanilla3,
  over every RAM ceiling, runs on `/bkoscratch` (`--reserve-ssd`, `HT_RAM=0`)
  on the `holt_disk_mode` hosts only, one SSD case at a time per host
  (since img-speed F3, 2026-11-27: on every `disk_scratch` host, any source
  over that host's RAM ceiling).
- **A7** (e50924c, 81d8fd5, f546085): GENERATOR 6, a content recipe per
  filesystem holding `/srv/bs2`: ext2/3/4, XFS, btrfs, f2fs, JFS, NILFS2,
  bcachefs (and 32-bit-time forms); ZFS with A3; FAT holds none; none for
  ostree (kinoite44) and Ubuntu Core.  Alpine's and Guix's draws unchanged.
  ABRoot's content lands in /var/srv (the `srv` hook); planting walks by fd
  and never follows a link out of the source.
- **A9** (cf78660, cfa8117, 2340354, 9539db4..d136502): `bs2 BackShot2All
  [plan]`, then `corpus RUN`, `leftovers RUN` (not chained: both take port
  2949) and `report RUN [--json]`: FAIL, INCOMPLETE, PARTIAL PASS or PASS;
  ledger rows say word BackShot2All.  No whole-run ledger row.
- **Smoke** (bs2a-20261124-1738, five hosts, nine sources over six
  recipes, 2 tier 1 and 1 tier 2 each): tier 0 653 of 653 PASS; tier 1 18
  of 18 PASS (content planted on ext-1, xfs-1, btrfs-1, f2fs-1, jfs-1,
  bcachefs-1); tier 2 fedora44-uefi and aerynos FAILed on by-path links
  only, a harness bug (tier 2's disk sits behind its own PCIe root port),
  fixed in judge.py `--disk-ports` (d1c0974), both PASS on replay.
  bs2a-20261124-1754: vanilla3 on chopin's SSD, tier 1 PASS in 810 s.  No
  bko-holt finding.
- **Time.** Measured tier 1 cases took 1.06 times sources.py's estimates
  (vanilla3 0.71); tier 2 1.0-1.8 times its tier 1.  `bs2 BackShot2All plan`
  says ~8.0 h (the queues ~7.3 h after the leads' ~135 min tier 0 sweeps,
  then the corpus and leftovers ~45 min) on six free hosts; with the
  measured ratios **~9 h on a quiet farm, ~12-13 h contended** (A0's 1.5
  times), est.  Each further lane adds its sources (A3's big guests the
  most).  Its SSD share: vanilla3's 25 cases, ~0.7 TB written on chopin and
  cinqcent a run (est.).

### Room, slimming and placement (2026-11-25)

The first BackShot2All start (bs2all-20261125-065134) filled cinqcent's
/bkoscratch before a case ran: nothing sized the sources' preparations and
tools.  testvm/backshot2/README.md "Sources and tools on /bkoscratch" and
"Slimming" say how each piece works; in short:

- **Space preflight and lean tools** (ddb8011, dd3ee16, 4ea50fb, 8ca9e01): a
  source's older preparations go once nothing uses them (`prune_preps()`;
  one a live case still uses stays, and `bs2-host room` reports it, so the
  preflight counts it as kept); tools (the root copy tier 0's dry runs
  chroot into) only on a source's lead and only for a family with dry runs,
  a leaner copy (kinoite44's from its deployment); and `bs2lib/space.py`
  works out each host's peak on /bkoscratch from `bs2-host room` and
  `space-sizes.tsv`, printed by `plan`, and a run refuses to start on a host
  that lacks it (30 GiB margin).
- **Slimming** (3be0b8f, 4780572, 8759aaf): a source whose full room is over
  the small hosts' `cmp-run.sh --ceiling` is slimmed in its preparation
  (`bs2lib/slim.py`: caches, logs, flatpaks, snaps, locales, docs, themes,
  fonts, firmware; never the layout, the boot chain, `/etc` or the content
  recipes' paths; btrfs snapshots left alone), 20 sources today.
  **ubuntu26-luks, kinoite44 and garuda stay full fat, the user's choice**
  (`slim.FULL_FAT`): three whole desktop guests (LUKS, ostree, snapper) at
  every tier.  A slimmed source's generation carries the recipe (`+slim1`),
  so its ledger rows name the slimmed source.
- **vanilla3 leaves the SSD lane**: slimmed, its room is D 12 (was 30, over
  every RAM ceiling), so its cases run in chopin's and cinqcent's RAM disks
  like the rest; no source needs `--reserve-ssd` now (~0 GB written to the
  SSDs a run, records only, against ~0.7 TB before).
- **Placement** (`BS2_WT=bs2all-wt bs2 BackShot2All plan`, 2026-11-25): the
  small hosts' ceilings (9 GiB RAM disk, 10.1 memory) still leave out 15
  sources each (the slimmed desktops whose room is still over them, and the
  three full-fat ones), choubox's (3, 6) all but five.  chopin and cinqcent
  take ~445 cases each on 5 slots, copland, cage and czerny ~270 each on 2,
  choubox 285 on 1 (alpine324's 200, artix-dinit, artix-s6, debian13, uc24);
  each host ~7.1 h (chopin and cinqcent after their ~135 min tier 0 sweeps),
  then the corpus (8 cases, ~16 min) and the leftovers set (9 steps on
  chopin, ~27 min): **~7.8 h est.**  The space preflight is OK on every host
  (peaks chopin +37 GiB of 306 free, cinqcent +41 of 145; the small hosts
  free room as their tools go).
- **The report counts cases, each once** (2026-11-25 review): seeds often
  draw the same case, so a tier plans its distinct cases (the leads' pick
  lists and sweeps' plans) and counts only their rows; `enqueue` queues a
  case once; `--sweep` and `--tier2` are refused for BackShot2All (decision
  5's sizes are the word's; `BackShot2` takes them).

- **The prepared repository is read from the SSD** (7007cfe, a0c40dd; user's
  decision): a shared-backup case (no content drift, one snapshot, about one
  case in four) binds its preparation's `backup/repo` read-only into its share
  instead of copying it into the RAM disk, and reserves `d_shared`
  (`slim-sizes.tsv`), 2-3.5 GiB less; reads only, so no SSD wear.  A case
  that makes its own backup still writes its repository in RAM.  If the bind
  fails, the case copies the repository only when the copy provably fits its
  reservation, else refuses as HARNESS (04384ac).
- **Per-case placement** (d5c70d0): a shared-backup case may go to a host that
  holds its `d_shared` (anduinos2, biglinux, endeavouros(-grub), mint22, mx25,
  neon24, solus49 and zorin18 on copland, cage and czerny).  `plan` uses it
  only where the run finishes sooner; for BackShot2All it doesn't (7.24 h
  against 7.16 h: the hosts are already balanced and the small hosts would
  spend ~36 min preparing).  Smaller runs gain (mint22+mx25+neon24 x20: 0.37 h
  against 0.42 h).
- Rejected on the way (2026-11-25): fresh installs on 6-10 GB disks and
  shrinking partitions.  Neither cuts the RAM peak, which is written bytes
  (the restored disk and the repository), not disk size.

### The first run, aborted (2026-11-25)

bs2all-20261125-120413 started 12:04 with bko-holt and tools from fdd6d27.
It was paused ~15:30 (stop files on every host) and aborted by the user;
each host's run folder has `stop` and `ABORTED`.  Rows when it stopped:
tier 0 30,162 PASS, 2,173 FAIL, 409 INVALID; tier 1 385 PASS; tier 2 16
PASS; no tier 1 or 2 failure.  The tier 0 non-PASS rows are two harness
bugs fixed during the run: Slackware's rescue disk names and XFS geometry
(e4d008a, 8a7ee5f, 35e08b4; 1,708 rows) and uc24's snap-based tools and
boot.snapcore records (b199bdc, a4da957, a98cd58, 3cd3dab; 409 INVALID,
465 FAIL), plus the XFS log limit (9017804, GENERATOR 8).  Not reached:
the rest of the queues, the corpus, leftovers and the report.

The next run needs the bs2all-wt tree and planner rebuilt from current main
and bko-holt rebuilt (a98cd58's message); every source re-prepares once and
each host rebuilds its saved rescuer once (7007cfe's `multidevs=remap`).

### Sculpt OS, built (2026-12-03)

A6's first family: `families/sculpt.py`, the guest sculpt2610 (BIOS, so no
tier 2; tier 0 the plan and its invariants).  Haiku and Redox stay PLANNED.

- **What goes back byte for byte** (load writes the dump's copies; nothing
  regenerates a boot loader) is what rule 3 pins: the MBR's boot.img and
  core.img's first sector name core.img's sectors by LBA, so BIOSBOOT keeps
  its start; the ESP's grub.cfg sets `root=($disc,3)`, so GENODE keeps its
  number, and the ESP its size.  Found on hand-made disks booted by
  sculpt-check.sh with no bko-holt (21 layouts, Chopin): BIOSBOOT 8 sectors
  on, and GENODE as partition 7, don't boot; BIOSBOOT or the ESP under any
  number, either of ESP and GENODE moved (by odd sectors too), 1 GiB to
  20 GiB disks, and every ext2 geometry drawn, do.  (GENODE before the ESP
  boots too; rule 3 doesn't reorder a partition named by number, so it isn't
  drawn.)
- **Drawn:** `gap_before`, `align`, `renumber`, `resize`, `ext4_geometry`
  (GENODE's ext2; never 128-byte inodes, which hold no nanoseconds),
  `target_size` (bigger only), content on GENODE (`ext-1-32bit`),
  `--snapshot`, and its own `disk_size`: the layout's disk smaller or bigger,
  its GPT's end with it, GENODE to the new end or as it was.  That is the
  smaller disk: load refuses a target smaller than the layout's disk, and
  `--fit-largest`, for this family (`grow_only`).
- **Tier 1** runs through `bs2-offline.sh`, not ht1.sh (nothing in Sculpt
  runs bko-holt): ht1-offline.sh's round trip on a case, with a backup of
  its own per case (37 MB) from a raw copy the content is planted in.
  Verdict: fsmeta, the deep tree, the restored disk's boot by
  sculpt-check.sh under BIOS and, since 2026-12-08, under UEFI too
  (`--uefi`, OVMF with S3 off, as ht1-offline.sh; the source's check boot
  stays BIOS only), its dump against the drifted layout.
- **Measured** (Czerny, 2026-12-03, bs2-sculpt-20261203): tier 0
  1,000 of 1,000 PASS (43.5 s, all distinct); tier 1 20 of 20 PASS on the
  first attempt, 84 to 103 s each (mean 90), RAM disk and memory peaks at
  most 0.6 GiB: 0 fsmeta differences, 0 dump differences, every
  restored disk booted to the Leitzentrale. 16 of the 20 had content
  planted, one `--snapshot`. Guest generation 45d40f6a (build 2026-10-30,
  from a pinned copy), bko-holt 3b5c4485869d, rustic-bko rel16.

### A3-A6, built (2026-12-17)

Built on the Mac with no farm, host or testbed: unit tests, the self-tests,
tier 0's plan run locally (the bs2_plan test binary built on the Mac) and
a dry run of `BackShot2All plan` with the hosts stood in.  **All of it
waits for Bigfoot's farm proofs** (below); A4's BSD proofs PASS on
2026-12-21 ("A4's tiers 1 and 2, built").

- **A3, Linux.**  The ZFS, md and multi-disk Linux sources are built (16:
  cachyos-zfs, chimera-zfs, debian13-stack, debian13-zfs, fedora44-raid,
  guix15-zfs, proxmox9, proxmox9-mirror, rocky10-raid5, truenas25, ubuntu24,
  ubuntu26-raid, ubuntu26-zfs, ubuntu26-zfsmirror, void-zbm, void-zbm-enc):
  `sources.classify()` no longer skips them.  ht1.sh and ht1-bs2.sh already
  take every dumped disk (src-I, dst-I, a target a disk), as HoltTest1 runs
  them.  Their draws are what the generic generator already drew for them
  (their goldens in `tests/golden/linux.json` unchanged): the partition
  edits on the first disk, where the edits refuse what they can't follow (a
  ZFS member's or an md member's size), and rule 3 as ever.  `case.touches_esp`
  counts an ESP on md (fedora44-raid's md126) by its members.  The four over
  the small hosts' ceiling (proxmox9-mirror, truenas25, ubuntu26-raid,
  ubuntu26-zfsmirror) stay whole, not slimmed, until a first run passes
  (`slim.A3_WHOLE`).  Not built: A3's own drift (ashift, vdev and member
  placement on the other disks, md metadata, per-disk targets): a new
  GENERATOR, after the first proof; and a ZFS content recipe (none drawn on
  a ZFS `/srv`, as before).
- **A4-A6's families** (`bs2lib/families/`): `freebsd` (FreeBSD, GhostBSD,
  HardenedBSD), `netbsd` (NetBSD, AlpineBSD), `openbsd`, `dragonfly`,
  `illumos` (OmniOS, OpenIndiana), `haiku`, `redox`; what they share is in
  `_other.py`: `grow_only` (load writes their tables itself and refuses
  `--fit-largest`), tier 0 `plan`, no content drift, and `tier1` None (a new
  field of the interface: `ht1`, `offline` or None).  They draw only what
  the plan and the rules show safe: FreeBSD the generic partition edits,
  freebsd-boot and a glabel'd partition keeping their size, loader.conf in
  rule 3's texts; an MBR slice with a disklabel (OpenBSD, NetBSD's
  netbsd11, DragonFly) no partition edit at all, only a bigger target;
  AlpineBSD's wedges and illumos's slices never renumbered (their names
  follow the table's order or number), illumos's reserved partition and
  every ESP kept byte for byte at their size; Haiku what rule 3 leaves
  (`/dev/disk/scsi/.../N` names the partition by number); Redox as Sculpt
  OS (its BIOS boot partition pinned, its ESP kept), never renumbered.
  Goldens in `tests/golden/{freebsd,netbsd,openbsd,dragonfly,illumos,haiku,redox}.json`;
  the smoke draws 300 cases of each, all valid (`tests/test_family_other.py`).
- **Tier 0, run locally** (load's plan and invariants, bs2_plan built on the
  Mac, 2026-12-17): 200 seeds a source, every distinct case PASS on 21
  sources (freebsd14, freebsd15, -mirror, -geli, -geli-bios, ghostbsd26,
  -zfs, hardenedbsd15, -zfs, alpinebsd, openbsd8, netbsd11, dragonfly6,
  omnios58, -mirror, omnios60, -mirror, oi2610, -bios, haiku6, redox).
  freebsd15-geli-ufs: load refuses every case without `--key-file
  vtbd0p3:1=FILE` (its GELI key slot 1 holds a passphrase), so it stays
  SKIPPED (A4, `sources.EXCLUDE`) until a case can carry one.
- **Tier-0-only sources** (`sources.py` "tier0", 21; since 2026-12-20 2,
  omnios58 and omnios58-mirror, whose family's driver runs HoltTest2's
  guests only): a family whose `tier1` is None.  bs2-host makes one ready
  from its corpus dump (`source SOURCE`: `source_from_corpus()`, no boot,
  no preparation, generation `corpus:` and the dump's sha256), every host of a run holds it (`held()`),
  its lead runs its 1,000 tier 0 cases, it draws no tier 1 or 2 case
  (`n_of()`, `tier2_of()`), and the word lists its tiers 1 and 2 SKIPPED
  under its piece (`allrun.skipped()`: entries with `"tiers": "1-2"`).
  The verdict stays PARTIAL PASS at best until they have a driver.
- **What tiers 1 and 2 need** (not built): BackShot2's case in
  testvm/holttest1d/ht1-bsd.sh (`HT_VARIANT=bs2`: the drifted layout
  written before load, the case's targets and options, content planted
  through the rescuer), which BSD, illumos and Haiku guests run under
  (built 2026-12-20 but for omnios58's two, as is Redox's path and UFS/FFS
  content: "Haiku's tier 1, built" and the sections after it); for
  Redox, bs2-offline.sh's Redox path (redoxfs on a raw copy, the serial
  console's boot check); then per filesystem the content recipes (UFS/FFS,
  HAMMER2, BFS, RedoxFS, ZFS), tier 0's dry runs in a booted source guest
  (`tier0` "guest"), and each family's own drift (disklabel partitions,
  newfs and HAMMER2 geometry, BFS block size).
- **A8** (tier 3, the Thinkpad's glue) is not built: it needs a testbed
  (a100, x13 or g3) and BackShot1 library runs, now on Bigfoot
  (`DantePool/backotter-backshots`), so the user's say-so.

**Farm proofs Bigfoot runs first** (each from its branch head with
`origin/main` merged in, under its farm claim, from `BS2_WT=bs2all-wt`):
1. `bs2all build` (bko-holt and bs2_plan from that head, copied to every
   host), then `bs2 BackShot2All plan`: the space preflight and placement
   with the A3 sources and the tier-0-only ones on the real hosts.
2. A3 at tiers 1 and 2, small: `bs2 BackShot2 cachyos-zfs debian13-zfs
   debian13-stack fedora44-raid rocky10-raid5 ubuntu26-zfsmirror
   proxmox9-mirror void-zbm truenas25 2 --sweep 50 --tier2 1`; every FAIL
   gets a fixer (a bko-holt finding is shrunk into `cases/`, a harness one
   fixed in bs2).
3. The tier-0-only path: `bs2 BackShot2 omnios58 omnios58-mirror 1 --sweep
   200` (no tier 1 case; each source made ready from its corpus dump, no
   boot).  Since 2026-12-20 the BSDs, illumos' four HoltTest2 guests,
   haiku6 and redox have tiers 1 (and 2) of their own, each with its own
   proof: "Haiku's tier 1, built", "illumos at tiers 1 and 2, built",
   "A4's tiers 1 and 2, built", "Redox's tier 1, built" below.
4. Then the full `bs2all run` (or `bs2all start` and `bs2all finish`).

### Haiku's tier 1, built (2026-12-20)

Built on the Mac on branch `claude/bs2-haiku-547b7b`, with no farm, host or
testbed: unit tests (`tests/test_bs2_haiku.py`, the hooks in bash with ssh
and QEMU stood in, ht1-bsd.sh's own phase_rebuild among them) and a dry run
of `bs2 BackShot2All plan` with the hosts stood in (haiku6: 1,000 tier 0,
20 tier 1, 0 tier 2, ~201 s a case est.; no longer SKIPPED).  **Bigfoot's
farm proof passed** (2026-12-22, below).

- **How.**  The family's `tier1` is `"ht1-bsd"` (`families/haiku.py`;
  `sources.no_prep()`, `platform()`), so haiku6 is a built source.  A case
  runs through ht1.sh, which hands haiku* to ht1-bsd.sh; with
  `HT_VARIANT=bs2` ht1-bsd.sh sources `testvm/backshot2/ht1-bsd-bs2-PLAT.sh`
  (`ht1-bsd-bs2-haiku.sh`; a PLAT with no such file is refused, exit 2) and
  calls its hooks: `bs2_grow` (the targets' sizes), `bs2_load_args` (load's
  options, the snapshot), `bs2_judge_args` (judge.py's flags), `bs2_wrap`
  (the four phases wrapped).  Every one of those lines sits in a `# t2-only:
  bs2` block of ht1-bsd.sh, so no Test2 holt cell re-keys (each plain,
  bigger, oneshot, img, json and espfmt key is the one before).
- **What a case does.**  source: ht1-bsd.sh's, then `bs2-host apply` on the
  fresh dump (`dumps/live.json`; the drifted layout `dumps/drifted.json`).
  backup: ht1-bsd.sh's, by the source's own dump; a --snapshot case (Haiku
  draws `{count 2|3, restore I}`) then boots the backup's rescuer again, and
  before each other snapshot writes the round's seeded change (`bs2-host
  change` into a mirror on the host, `/srv/bs2/rounds`) into the source's BFS
  mounted read-write, backs it up read-only, and lists the files again at the
  snapshot load restores.  rebuild: targets of the case's sizes, load given
  the drifted layout, the case's options and `--snapshot ID:/mnt/src`.
  verify: the restored files against that listing, `judge.py --expect` (and
  `--grow`) against the drifted layout.  `dumps/src.json` is the source's dump
  in backup and the drifted layout in rebuild and verify (the hooks copy it).
- **No preparation.**  `bs2-host source haiku6` takes the corpus dump to
  draw from (generation: the guest's), and each case boots its own source and
  backs it up: no boot, backup, rescuer state or zram target is reused, so a
  case is HoltTest1's whole run (~201 s, `sources.secs`).  Its bko-holt and
  rustic-bko are Haiku's (`holt-bin/haiku`, `bko-bin/haiku`: bs2-host passes
  no `HT_HOLT`); its rows are keyed to them too (`bins(source)`).
- **Not built, each a refusal or a FAIL, never a PASS:** content drift (no
  BFS recipe; Linux can't write BFS; the family draws none); `--reformat`;
  tier 2 (haiku6 is BIOS, so none is drawn; `BS2_TIER=2` exits 2); a target
  smaller than its disk, or disks grown by different amounts (grow_only:
  never drawn).  Its cases are drawn from the corpus dump: if haiku6's disk
  ever differs in size from that dump's, `bs2-host apply` refuses (HARNESS)
  until the corpus is refreshed.
- **Keys.**  ht1-bsd.sh's hunks key no holt cell.  Every bs2 ledger row
  re-keys (bs2lib/*.py and bs2-host are its harness), and gate:selftest
  (`tree:testvm/backshot2/**`).  Since 2026-12-21 the bs2 harness
  (`ledger.HARNESS_FILES`) holds every case driver too: ht1-bsd.sh,
  backshot2/*.sh (ht1-bs2.sh, the `ht1-bsd-bs2-*.sh` hooks, bs2-bsd.sh,
  bs2-offline.sh), bs2-qmp.py and bs2lib/families/*.py, each less other
  variants' t2-only blocks, as HoltTest2 keys them (so every bs2 row
  re-keyed once).

**Bigfoot's farm proof** (under its farm claim, from its branch head with
this merged and `origin/main` merged in, `BS2_WT=bs2all-wt`, as "Starting it
from Bigfoot" says):
1. Haiku's binaries on every host that holds haiku6: `ls
   ~/backotter-work/holt-bin/haiku/bko-holt ~/backotter-work/bko-bin/haiku/rustic-bko`
   and their `SHA256SUMS` lines (ht1-bsd.sh refuses otherwise, exit 2).
2. `testvm/backshot2/bs2 BackShot2 haiku6 4 --sweep 20` (tier 0 and four
   tier 1 cases on whichever hosts hold haiku6; no tier 2).
3. After 2, on the hosts it prepared: a --snapshot case by hand (seed 45: target +512 bytes, three snapshots,
   the second restored), from the checkout:
   `python3 -c 'import sys; sys.path.insert(0, "testvm/backshot2/tests"); sys.path.insert(0, "testvm/backshot2"); import corpus_cases as K; from bs2lib import case as C; C.write("testvm/backshot2/haiku6-snap.case", next(c for c in K.cases("haiku6") if c["seed"] == 45))'`,
   then `testvm/backshot2/bs2 replay testvm/backshot2/haiku6-snap.case --tier 1`
   (and delete the file after).  Its report must show `PASS rustic-bko backup
   3 of 3`, `PASS 3 snapshots in the repository`, and load's restore of the
   second snapshot's ID.
4. Every FAIL or HARNESS gets a fixer, as the proofs above; then haiku6 joins
   the full `bs2all run`.

**Result (2026-12-22, Bigfoot, `origin/main` 5c1002f3, holt-bin and bko-bin's
Haiku binaries alike on all six hosts).**  All PASS, no fixer needed.  Run
bs2a-20261222-2208: tier 0 26 of 26, tier 1 4 of 4 (chopin 2, cage 1,
copland 1; 186-248 s a case).  Seed 45 replayed at tier 1
(replay-20261222-2214, chopin, 263 s): three backups, three snapshots, load
restored the second.  cinqcent was left out (67 GB free on /bkoscratch).

### illumos at tiers 1 and 2, built (2026-12-20)

Built on the Mac on branch `claude/bs2-illumos-aacf86`, with no farm, host
or testbed: unit tests (`tests/test_bs2_illumos.py`: ht1-bsd.sh's own four
phases with the hooks, in bash, every host tool stood in) and a dry run of
`bs2 BackShot2All plan` with the hosts stood in.  **It waits for Bigfoot's
farm proof** (below): no illumos case has run on a host.

- **Which.**  HoltTest2's illumos guests: omnios60, omnios60-mirror,
  oi2610, oi2610-bios (`families/illumos.py` tier1 `"ht1-bsd"`, as
  Haiku's: `sources.no_prep()`, `platform()` "illumos").  omnios58 and
  omnios58-mirror stay tier 0 only, their tiers 1 and 2 SKIPPED (A5): they
  aren't HoltTest2 sources (`testvm/test2/classes.json` holt.families), so
  no HoltTest2 PASS vouches for ht1-bsd.sh on them.  Tier 2 is UEFI's:
  oi2610 only (the others boot BIOS).  `BackShot2All` draws 20 tier 1
  cases for each of the four and 5 tier 2 cases for oi2610; ~337-360 s a
  case est. (HoltTest1's whole run: nothing reused).
- **How.**  ht1.sh hands an illumos guest to ht1-bsd.sh, which with
  `HT_VARIANT=bs2` sources `testvm/backshot2/ht1-bsd-bs2-illumos.sh` and
  calls its hooks (the shared `# t2-only: bs2` blocks: no Test2 holt cell
  re-keys).  No preparation: each case boots and backs up its own source
  (`bs2-host source` takes the corpus dump to draw from); bko-holt and
  rustic-bko are illumos' (holt-bin's and bko-bin's, `HT_HOLT_BIN` and
  `HT_BKO_BIN` to name others; tier1.py passes no `HT_HOLT`).
  - source: as ever, then `bs2-host apply` (`HT_NVRAM=1`: the case's
    `--no-nvram` stays its own): `dumps/live.json` the source's dump,
    `dumps/drifted.json` the case's layout.  The family draws only
    `target_size` edits and `--snapshot`, `--no-nvram`, `--removable`
    (oi2610); content drift and `--reformat` FAIL (none is drawn).
  - backup: ht1-bsd.sh's; a `--snapshot` case then boots that rescuer again
    for the other snapshots: the pool imported by the backup's own mount
    script (illumos' imports it read-write; the root boot environment,
    where `srv/bs2` is, mounts writable), before each backup the round's
    seeded changes (`bs2-host change`, the bytes a Linux source gets) put
    under `/srv/bs2/rounds`, the listing taken again at the snapshot load
    restores.
  - rebuild: each target the case's size (`bs2_grow` makes ht1-bsd.sh's
    `size_of` say a disk's target until load has its arguments: a mirror's
    disks may grow by different amounts); load gets the drifted layout,
    the case's options and its snapshot by index (oldest first).  Tier 2
    boots the rebuild's rescuer under OVMF, Secure Boot off, with the case's
    own NVRAM file (`R/vars.fd`), its disk in slot 16 (first to boot), each
    target in the PCI slot its source disk has (`bs2lib/illumos_t1.py
    slots`: the dump's vdev `phys_path`, which is the disk's name on
    illumos: oi2610 3, omnios60 and oi2610-bios 4, the mirror 4 and 5), the
    decoy in the first free slot from 4.  The backup's, the rounds' and the
    verify's rescuers stay BIOS.
  - verify: the restored boot at the source's own slots, on tier 2 with the
    rescuer's NVRAM (`--uefi-vars`) and Secure Boot off; judge.py with
    `bs2-host apply`'s flags against the drifted layout (checked on the four
    corpus dumps).  illumos' load writes no NVRAM entry (installboot, or the
    ESP's image back byte for byte), so `--no-nvram` and `--removable`
    change nothing load does.
- **Re-keys.**  No Test2 holt or stic cell (ht1-bsd.sh's lines are the
  shared `bs2` blocks, byte for byte Haiku's); gate:selftest (its tree
  input `testvm/backshot2/**`) and every bs2 ledger row (`bs2lib/*.py`).
- **What only the farm can prove:** the omnios60 rescuer booting under
  OVMF from slot 16 on q35 with the targets at their source slots; the
  restored oi2610 booting from the NVRAM the rescuer left; the rounds'
  writes into the imported pool; real seconds and room (`ram-sizes.tsv`
  D: omnios60 7, -mirror 8, oi2610 17, oi2610-bios 11; oi2610's two are
  `slim.WHOLE`: never slimmed, so they stay off the small hosts' RAM).
- **Farm proof, first try (bs2a-20261221-0705):** the omnios60 rescuer
  booted under OVMF but had no network: installed on the PC machine, its
  NIC (vioif0) is slot 3's, and q35's NIC in slot 2 is a new instance with
  no IP interface (slot 3 is oi2610's disk's, its target's).  Since then
  the rebuild's throwaway rescuer boots once under BIOS first and gets a
  boot script (`/etc/rc2.d/S99bkonet`, `bs2_net_any`) that gives each NIC
  with no IP interface a DHCP address.
- **Second try (bs2a-20261221-0946):** load and the file checks passed,
  but the restored boot stopped at OVMF's `Shell>`. The rescuer's disk
  has vm-run's bootindex (`--disk-slots`), so in the rescuer's boot OVMF
  connected that disk alone (QEMU's bootorder) and left no option for
  the target. In the restored boot the target's option is made anew, at
  the end of BootOrder, after "EFI Internal Shell", which never returns.
  Since then the restored boot runs with the shell off
  (`opt/org.tianocore/EFIShellSupport=no` through `--qemu-options`,
  `bs2_noshell`), as a real machine's firmware has none.

**Its farm proof** (Bigfoot, under its claim, from `BS2_WT=bs2all-wt`,
after step 1 of "Farm proofs Bigfoot runs first"; holt-bin's and bko-bin's illumos builds current on
every host, bko-holt's with libgcc linked statically, d9ffa22c: the cross
build on the omnios60 sysroot needed gcc 15's `libgcc_s`, which oi2610
lacks; built, not yet retested in the farm):
1. `bs2 BackShot2 omnios60 omnios60-mirror oi2610 oi2610-bios 2 --tier2 1`
   (2 tier 1 cases each and oi2610's tier 2 case); every FAIL gets a fixer.
2. `bs2 BackShot2 oi2610 omnios60-mirror 5 --tier2 2`, for the
   `--snapshot` cases' rounds and a second tier 2 case.
3. Then they join the full run (step 4 above) with no flag.

### A4's tiers 1 and 2, built (2026-12-20)

Built on the Mac on branch `claude/bs2-bsd-20b10b` with no farm, host or
testbed: unit tests, tier 0's plan run locally and a dry run of ht1-bsd.sh's
case mode with the VMs and hosts stood in.  **Bigfoot's farm proofs PASS
(2026-12-21, below)**: 10 of 10, 9 of 9 and 76 of 76 cases.

- **The case mode.**  ht1-bsd.sh takes `HT_VARIANT=bs2` (a plain run, GV
  the case's name) in `# t2-only: bs2` blocks, which no Test2 cell's text
  keeps (`t2lib/keys.only_text`): no holt cell re-keys.  The blocks are
  Haiku's (38eb7dfc on `claude/bs2-haiku-547b7b`, byte for byte) plus one:
  an optional `bs2_targets` after the targets are made (`declare -F`
  guarded, so Haiku's file needn't define it).  They source
  `testvm/backshot2/ht1-bsd-bs2-PLAT.sh` (the four BSDs' each source the
  shared `bs2-bsd.sh`) and call its hooks: `bs2_wrap` (before the phases),
  `bs2_grow` (the targets' sizes), `bs2_targets` (a target grown by another
  amount than the others: freebsd15-mirror's cases), `bs2_load_args` (the
  case's load options after the map, its snapshot) and `bs2_judge_args`
  (judge.py's flags).  Content planting, tier 2's first boot and GELI's
  slot 1 key need no hook of their own: the first two are in the wrapped
  phases, the third is ht1-bsd.sh's own.  illumos' case mode
  (`claude/bs2-illumos-aacf86`) uses the same blocks with no block of its
  own (merged 2026-12-20): `ht1-bsd-bs2-illumos.sh` defines no
  `bs2_targets`.
- **What a case does** (`bs2-bsd.sh`): the source phase as
  HoltTest1's, then `bs2-host apply` (with `--uefi 0`: ht1-bsd.sh gives load
  no `--no-nvram` of its own) and `bs2-host bsd-scripts`; `dumps/src.json`
  is the source's dump (`live.json`) in the source and backup phases and the
  drifted layout in the rebuild and verify, as Haiku's; the backup, for a
  case with content or more than one snapshot, in one rescuer boot: the
  source mounted read-write by the mount script without `-r` (`geli attach`
  too), the content planted or changed by a sh script and a payload, then
  mounted read-only and backed up, the mtree listing and the key-file GELI
  provider's file list at the backup the case restores; the rebuild under
  `HT_QUICK=1` with the case's targets, options and snapshot; the verify's
  mtree against that listing and `judge.py --expect` with bs2-host apply's
  flags.
- **Content** (`bs2lib/bsd.py`): recipes `ufs-1` (FreeBSD's family) and
  `ffs-1` (NetBSD's, AlpineBSD's, OpenBSD's) on a UFS or FFS `/srv`:
  `content.plan()`'s entries (dirs, files with holes, hard links, symlinks
  up to 1,018 bytes since 08e15f13, FIFOs, raw byte names) with no deep
  tree, xattrs, flags or device nodes, made by POSIX sh with `printf %b` and `dd`
  (`plant_script()`, `change_script()`, run here under sh and compared with
  `content.plan()` and `content.change()`).  ZFS and HAMMER2 sources draw
  no content; their `--snapshot` cases back the same tree up N times.  The
  recipes change the draws of the UFS and FFS sources: the goldens of
  freebsd, netbsd and openbsd were rewritten (GENERATOR stays 13;
  dragonfly's and every ZFS source's cases are unchanged).
- **Tier 2** on the UEFI ones (alpinebsd, freebsd15-geli,
  freebsd15-geli-ufs): the BSDs' rescuers are BIOS guests and load writes
  no NVRAM entry there, so the restored disks boot twice on one NVRAM
  (`vm-run --uefi-vars R/vars.fd --disk-ports`, Secure Boot off): first at
  the rebuild's end on a throwaway overlay, then the verify's own boot;
  judge.py takes `--nvram-kept --disk-ports`.  alpinebsd's dump lists no ESP (NetBSD
  mounts none): `case._esp_parts()` takes a UEFI dump's GPT ESP-typed
  partitions when its boot lists none, so its cases that move dk0 go to
  tier 2 too (no Linux source's dump lacks the list: unchanged there).
- **freebsd15-geli-ufs** is built: tier 0 gives load `--key-file
  vtbd0p3:1=/bs2-tier0/geli-slot1` (a stand-in path: the plan reads no key;
  60 of 60 cases PASS locally, none without it), and tier 1 takes
  ht1-bsd.sh's own `--key-file vtbd0p3:1=` from the guest's
  `console-passphrase-slot1` (random per guest build, make-freebsd.sh, not
  a repo fixture).
- **The plumbing is Haiku's** (tier1 `ht1-bsd`, 38eb7dfc's bs2-host,
  sources.py, space.py and tier1.py hunks, applied here as they are):
  `sources.no_prep()` (nothing prepared: `bs2-host source` takes the
  corpus dump), `sources.platform()` (the family's name, ht1-bsd.sh's PLAT),
  bs2-host `holt_for()` (no HT_HOLT: ht1-bsd.sh picks HT_HOLT_BIN's or
  holt-bin's PLAT/bko-holt) and `bins(SOURCE)` (the ledger keyed to
  PLAT/bko-holt and PLAT/rustic-bko), `secs()` at 1.0 of HoltTest1's wall
  (measured since 2026-12-21: `sources.MEASURED`).
  The BSDs add bs2-host `bsd-scripts` and tier 0's slot 1 key file.
- **What the dry run couldn't show, the farm proofs did** (2026-12-21): the
  plant scripts under FreeBSD's sh (`ufs-1` on ghostbsd26, hardenedbsd15,
  freebsd15-geli-ufs), NetBSD's (`ffs-1` on netbsd11, alpinebsd) and
  OpenBSD's (openbsd8), mtree agreeing (long symlinks since 08e15f13); the
  read-write mount scripts, `geli attach` included (freebsd15-geli-ufs's
  content cases), and the read-only mount before each backup;
  `--snapshot` on 11 of the 14 (ZFS and HAMMER2 too): rustic-bko's 2 or 3
  snapshots, load given the pick by ID (`@0`, `@1`); freebsd15-geli-ufs's
  load given `--key-file vtbd0p3:1=` from `console-passphrase-slot1` (and
  refusing without it); tier 2's 9 cases (alpinebsd 3, freebsd15-geli 3,
  -geli-ufs 3), two boots on one kept `vars.fd`, judge.py `--nvram-kept
  --disk-ports`, alpinebsd's ESP found by type; DragonFly's HAMMER2 rescuer
  prep on bigger targets (3 cases, up to 1.6 GB more); judge.py `--expect`
  on BSD dumps; the seconds.  freebsd15-mirror's uneven targets and OpenBSD's
  bigger target were not drawn by the proofs' own cases; two tier 0 draws
  were run by hand on 2026-12-21: freebsd15-mirror-2f7888be0a957157 (disks
  of 16 and 17 GiB) PASSed, and openbsd8-495b8c69e4020c85 (+751,828,992
  bytes) FAILed at load partition (bko-holt 057b38a0 fixes it), then at the
  dump (96a04170: the expected label follows the target) and PASSed.

**Farm proofs Bigfoot runs** (as above: its branch head with `origin/main`
and this branch merged in, under its farm claim, from `BS2_WT=bs2all-wt`,
after `bs2all build`; the rescuer guests freebsd15-ufs, netbsd11, openbsd8
and dragonfly6 held on the hosts that run them):
1. One source of each family at tier 1, small: `bs2 BackShot2 ghostbsd26
   netbsd11 openbsd8 freebsd15 dragonfly6 2 --sweep 50`.
2. The UEFI ones at tiers 1 and 2: `bs2 BackShot2 alpinebsd freebsd15-geli
   freebsd15-geli-ufs 2 --sweep 50 --tier2 1`.
3. Then all 14: `bs2 BackShot2 freebsd14 freebsd15 freebsd15-mirror
   freebsd15-geli freebsd15-geli-bios freebsd15-geli-ufs ghostbsd26
   ghostbsd26-zfs hardenedbsd15 hardenedbsd15-zfs alpinebsd netbsd11
   openbsd8 dragonfly6 5 --sweep 200 --tier2 2`; every FAIL gets a fixer.

**Farm proofs, run (Bigfoot, 2026-12-21; bs2a-20261221-1312 to -1829):**
1. 10 of 10 PASS (bs2a-20261221-1312, its FAILs rerun in -1350; the last two
   passed in -1829, which drew them again).
2. 9 of 9 PASS (bs2a-20261221-1707, its FAILs rerun in -1816).
3. 76 of 76 PASS (bs2a-20261221-1829): 69 the first time; 6 ZFS
   `--snapshot` cases' HARNESS (the source's read-only mount) and netbsd11's
   FAIL (load partition) passed when replayed by hand.
- **Harness fixes:** 68f50399 (its judge.py part reverted by 5f696971),
  08e15f13 (`mtree -c` cuts a link at 1,018 bytes), 7296a77c, af732a4a
  (freebsd's golden rewritten; `--nvram-kept` on efibootmgr's text),
  2e6f15fa (each pool's export retried between a `--snapshot` case's
  backups), cbd81eb5 (`HT_HOLT_BIN` forwarded), 96a04170 (an OpenBSD label
  follows a bigger target).  **bko-holt:** 64b473f7 (a bigger GPT target
  keeps the source's tail; the user approved it), 91fbd721 (NetBSD's
  partition record names the kernel's size; no restore output changes),
  057b38a0 (OpenBSD's label gets the target's own `c` and total sectors on a
  bigger target, which always failed before with EBUSY; a restore that
  worked is written as before; reviewed; the user approved it, 2026-12-21).
- **Seconds a case** (`sources.MEASURED`, the PASS cases' mean `wall_s`,
  contended): tier 1 freebsd14 294, freebsd15 261, -mirror 262, -geli 324,
  -geli-bios 311, -geli-ufs 338, ghostbsd26 283, -zfs 269, hardenedbsd15
  318, -zfs 330, alpinebsd 225, netbsd11 258, openbsd8 272, dragonfly6 919;
  tier 2 alpinebsd 252, freebsd15-geli 330, -geli-ufs 328.
- **Limits:** proof 1's dragonfly6 and first-pass cases ran the promoted
  bko-holt of 23441311; proofs 2 and 3 and the reruns ran builds passed by
  `HT_HOLT_BIN` (90641d8a; netbsd11's replay 1c163648; openbsd8's
  ded92e6e): the promoted holt-bin was not replaced.  The replays by hand
  wrote no ledger rows.  The illumos build of 90641d8a needed gcc 15's
  `libgcc_s` (not on OpenIndiana; fixed by d9ffa22c, not run in the farm).
- **Open:** the BSDs' `newfs_msdos` is never given the source's hidden
  sectors (untested: no corpus source records one); NetBSD's scan reads a
  bigger target at the source's label size (no `--fit` there); fit.rs's
  `check_sound` still asserts the old tail formula.

### Redox's tier 1, built (2026-12-20)

Built on the Mac with no farm, host or testbed (unit tests, `bs2-host
apply` on its cases, `BackShot2All plan` with the hosts stood in, and
bs2-offline.sh's refusals run locally); **none of it has run on the farm:
it waits for Bigfoot's proof** (below).  `families/redox.py` has `tier1`
"offline", so `sources.classify()` makes redox built (a HoltTest2 source,
`os.read_offline` in its dump) and `bs2` draws its 20 tier 1 cases; its
draws are unchanged (`tests/golden/redox.json`).
- **The driver** is `bs2-offline.sh`, Sculpt OS's, with a Redox path that
  is ht1-offline.sh's round trip on a case: the source's check boot (root's
  login on its serial console and `uname -s`, `redox/console.py`, under
  SeaBIOS: `vm-run-options`) and its `bko-holt dump --disk` in the rescuer,
  made once per generation (the preparation, `bs2-host source`); the case's
  own backup from a raw throwaway copy, RedoxFS mounted by redoxfs (FUSE,
  `~/backotter-work/tools/redox/bin`, run in the foreground of a job of its
  own and waited for after the unmount, as make-redox.sh does), the
  `--snapshot` case's changes between its backups under umask 022; load
  stage by stage in the rescuer with redoxfs and redoxfs-mkfs installed;
  then fsmeta (`--no-atime`, as ht1-offline.sh: the FUSE driver sets atimes
  on every read), the restored disk's boot to the same login, and its dump
  against the drifted layout (`judge.py --expect`).
- **No tier 2**: the guest is BIOS (its dump's firmware), with no NVRAM to
  keep (`tier2_of()` 0, as Sculpt OS).  The restored disk isn't booted
  under OVMF either: HoltTest1 never booted Redox that way, so it is
  unproven, not a check to add before a by-hand try.
- **No content drift**: content.plan() plants owners, modes (set-uid too),
  hard links, a FIFO and holes on every filesystem, and redoxfs's FUSE side
  lets no chmod through and writes uid 0 (make-redox.sh); a RedoxFS recipe
  needs what that driver keeps found out on a host first (A7's).
- **Room and time (est.)**: `cmp-run.sh --reserve 2 4` a case
  (holttest1d/ram-sizes.tsv's row: the rescuer's overlay, the restored
  disk, the repository and a sparse raw copy, ~1.6 GiB at peak); 120 s a
  case (`sources.secs()`: 0.7 of HoltTest1's 150 s, the floor), 20 cases
  ~40 slot-minutes; tier 0 unchanged (1,000 at ~0.3 s); its preparation on
  /bkoscratch ~0.4 GiB (the backup and records; `space.estimate()` says 0,
  as for sculpt2610: their dumps record no mounts, so no used bytes, until a
  `space-sizes.tsv` row is measured).
- **Not keyed**: a Redox preparation is keyed by `reuse.OFFLINE_DRIVERS`
  (Sculpt OS's: sculpt-check.sh, not redox/console.py or redoxfs), left so
  to re-key no PASS cell (an edit of bs2lib/*.py is in every bs2 cell's
  harness, `ledger.HARNESS_FILES`); a change of console.py doesn't re-make
  a Redox preparation.
- **Needs on a host**: vms/redox (with `root-password` and
  `vm-run-options`), and redoxfs and redoxfs-mkfs in
  `~/backotter-work/tools/redox/bin` (on every host since img-speed.md
  F11); without them bs2-offline.sh refuses (exit 2), a HARNESS row.

**The farm proof** (Bigfoot, as "Farm proofs" above: its branch head with
`origin/main` merged in, under its claim, `BS2_WT=bs2all-wt`):
1. `testvm/backshot2/bs2all build`, then `testvm/backshot2/bs2 BackShot2All
   plan`: redox at 1000 20 0 on the hosts that hold vms/redox, not in the
   SKIPPED lines;
2. `testvm/backshot2/bs2 BackShot2 redox 20 --sweep 200`: its preparation
   (a boot, a dump, a backup), then 20 cases (about 3 of them `--snapshot`);
   every FAIL or HARNESS gets a fixer (a bko-holt finding shrunk into
   `cases/`, a harness one fixed in bs2-offline.sh);
3. `testvm/backshot2/bs2 BackShot2 sculpt2610 5 --sweep 50`: Sculpt OS
   through the edited bs2-offline.sh (its preparation is made again once:
   the script is one of its keys);
4. then the measured figures: the cases' `wall_s` (tier1.jsonl) into
   `sources.MEASURED`, and its preparation's bytes (`bs2-host room`) as a
   `space-sizes.tsv` row.

### Starting it from Bigfoot

Bigfoot (`linux-og`, user m) is the second controller (CLAUDE.md, "Two
controllers"); `bs2` and `bs2all` run there as on the Mac (Linux, ssh to the
hosts; Bigfoot never runs a guest).  Before it: the Mac's commits pushed to
origin (the user), and the user makes sure the Mac has no farm-wide run or
scheduled farm task in the window.  Then on Bigfoot, in its checkout:
1. its branch (`og1/YYYYMMDD` or `og2/YYYYMMDD`, cut from `origin/main`) with
   `origin/main` merged in (clean merges only);
2. `testvm/ottergrind/preflight --owner linux-og`, then
   `testvm/ottergrind/farm-claim take --owner linux-og --purpose 'BackShot2All'`;
3. `testvm/sync-hosts.sh HOST...` (naming the hosts, never a bare call) from
   that head, with no t2 run of its own live;
4. the farm proofs above, then `testvm/backshot2/bs2all run` (BS2_WT
   bs2all-wt: build, `bs2 BackShot2All`, then finish: wait, corpus,
   leftovers, report), refreshing the claim (`farm-claim refresh --owner
   linux-og`) while it runs; `bs2 BackShot2All report RUN` says its verdict;
5. `farm-claim release --owner linux-og`; fixes on its branch, pushed; the
   Mac merges it back.

## The family interface (A1)

Fixed by A1, 2026-11-14. Each later lane is briefed from this section: a
lane adds a family by adding files under `testvm/backshot2/bs2lib/families/`
and its tests, never by editing the generator, the rules or the tables.

**Two kinds of module**, both in `bs2lib/families/`, one file each:
- a **family** (`Family`): exactly one per source. It is the OS and distro:
  Alpine, NixOS, Gentoo, Chimera, generic Linux (the rest of Linux), later
  FreeBSD, OpenBSD, illumos, Haiku and the others.
- a **trait** (`Trait`): any number per source, matched from what the dump
  records. Traits are shared across families: an initramfs generator
  (dracut, mkinitcpio, booster), a loader (systemd-boot, shim, Limine), a
  snapshot tool (snapper), ostree, and A3's storage layers (ZFS, md,
  multi-disk), which Linux, BSD and illumos share.

**The registry** (`families/__init__.py`) is the one table. It imports every
module in the package (pkgutil, sorted by file name), collects each module's
`FAMILY` and `TRAITS`, and refuses at import two modules of the same name,
or two families that both match one corpus dump (a unit test checks the
latter over every `holt/tests/corpus/*/src.json`). Adding a module adds it to
the table: there is no list to edit.
- `family_of(source, dump)`: the matching family with the highest `priority`
  (generic Linux has the lowest), else None.
- `hooks(source, dump)`: a `Hooks`, the family's hooks merged with those of
  every trait that matches. The generator, the rules, tier 0 and the sweep
  call only this; `generate()` makes it once per case.
- `PLANNED`: what isn't built, by the dump's OS (`freebsd: A4`, ...): a
  source with no family is SKIPPED, naming that piece (A9 reads it). A lane
  that adds its family drops its row in the same commit (empty since
  2026-12-17: every OS has a family).

**What a module holds** (each optional; the default does nothing):

| Field | What it is | Merged |
|---|---|---|
| `name`, `piece` | its name, and the piece that built it (`A1`) | |
| `matches(source, dump)` | whether it applies | |
| `priority` | families only: the most specific wins | |
| `tables` | rule 2 rows, as `tables.TABLES`: `(TOOL, LOWEST_VERSION, {FIELD: allowed})` | a module's rows for a tool replace the generic rows for that tool; two modules with rows for one tool is an error |
| `packages` | `{TOOL: (package names in this family's dump)}` | added to `tables.PACKAGES` |
| `versions(dump)` | `{TOOL: version}` where the dump's packages don't say (NixOS, AerynOS) | the family's |
| `quirks` | `Quirk(name, why, check)`: `check(source, drifted, edits)` returns `[(RULE, WHY)]`, run after the three rules on every draw; a quirk is the source's own rule, as Alpine's mkinitfs rule is | all, in order |
| `ops(dump, weights)` | the op weights it allows (drops an op the source can't take) | in turn |
| `draws`, `edits` | new edit ops: `{op: (draw, weight, group)}` and `{op: EditOp}` (as `edits.OPS`), with `rule2_pairs(edit)` | added; an op name taken twice is an error |
| `config_texts(dump)` | rule 3: more of the source's configuration that names devices (Limine's `limine.conf`, NixOS's generated `grub.cfg`, BLS entries) | added to `dumpx.config_texts` |
| `number_patterns(dump, dk, p)` | rule 3: regexes that name partition P by number or path (`hdd(1:2)`, `/dev/ada0p2`, `c0t0d0s0`) | added |
| `names_by_number(dump, dk, p)` | rule 3, for what a regex can't say | added |
| `recipes`, `fs_can`, `content(dump, fstype)` | content drift: recipes added to `content.RECIPES`, what each filesystem can hold, and the recipe this source draws (None: no content drift) | the family's `content`; recipes and `fs_can` added |
| `known`, `steer(dump, drifted, edits, opts)` | its known findings (`{"fail-NNN": why}`) and how its draws steer around them (as `generate.KNOWN`) | all |
| `sweep(dump, opts)` | load's options this source can take (`--removable` where its loader has it) | in turn |
| `grow_only` | load refuses `--fit-largest` for the layout whole: a drawn target is never smaller, the flag never drawn (Sculpt OS) | any |
| `tier0` | `chroot` (dry runs in a chroot of the source's root), `guest` (in one booted source guest, batched: A4-A6), `plan` (load plan and invariants only) | the family's |
| `tier1`, `tier1_why` | tiers 1 and 2's driver: `ht1` (ht1.sh with ht1-bs2.sh), `offline` (bs2-offline.sh), `ht1-bsd` (ht1-bsd.sh's case mode, `ht1-bsd-bs2-PLAT.sh`, no preparation: the BSDs', illumos' and Haiku's since 2026-12-20), None (none yet: the source runs tier 0 only, its tiers 1 and 2 SKIPPED; `tier1_why` says what's missing) (2026-12-17) | the family's |

**Rules for lanes.**
- A lane owns its modules and their tests (`tests/test_family_NAME.py`). The
  shared files (the registry, `generate.KNOWN`, the README, this plan) are
  edited by one lane at a time, in small commits on main.
- Cases stay reproducible: a module draws only from the generator's `rng`,
  and never changes what an existing family draws. Each family has a golden
  test: the case hashes of seeds 0-199 over its corpus dumps, kept in
  `tests/golden/FAMILY.json`, rewritten only on purpose (a new
  `GENERATOR` version).
- Alpine is the first family (`families/alpine.py`); its cases are
  byte-identical to the ones drawn before the interface.

## Decisions (the user, 2026-11-14)

1. **Scope: every OS family** (Linux, BSD, illumos, Haiku, Redox, Sculpt OS).
2. **ZFS, md and multi-disk guests are sources**, with their drift edits.
3. **Haiku, Redox and Sculpt OS are all in.**
4. **Shape changes are phase 2**, not in this version.
5. **Size:** 1,000 tier 0, 20 tier 1 and 5 tier 2 (UEFI) per non-Alpine
   source; Alpine as BackShot2Alpine; 5 Thinkpad cases per round.
6. **A superset of BackShot2Alpine, one tool:** content drift and the option
   sweep on every source.
7. **CarpetBeater runs it every second round,** in BackShot2Alpine's place.
8. **The word runs early** (changed 2026-11-14; it first waited for all
   families): it runs what is built, lists unbuilt families as SKIPPED, and
   reports PARTIAL PASS until every family is in.
9. **Build in parallel lanes** after A0 and A1 (2026-11-14).

## Open

- A resumed `t2 batch` bs2 entry (`testvm/test2/t2lib/batchkinds.py`) restarts host queues with `BS2_WORD` (e754e95) but without `BS2_HOLT` or the reuse variables (`BS2_REUSE_*`, `BS2_REPO_BIND`), which the first start passes (found 2026-11-25, not fixed).
- Found by the first run (2026-11-25), each in its own session: anduinos2's
  snapshot-id finding (fixed in 798d7a3, proved 2026-11-25:
  testvm/backshot2/README.md); the bko-cache cap.
  Resolved: Slackware's `slim-sizes.tsv` rows, re-measured on PASS cases
  after load's LILO and mkinitrd fixes (98b0759, 7253fee).  Resolved: zorin18's used space only seemed to grow when slimmed
  (7998 -> 8102 MiB): its root is nilfs2, whose df counts unreclaimed
  checkpoints; the slim step measures nilfs2 by du now (cec55d0), re-measured
  7568 -> 5247 MiB (6c5a11c).
- **The cargo umask 002 failure: resolved (907120c).**  plan_json's fake key
  files took the umask's mode, so under cmp-run.sh's umask 002 the blessed
  plans' key refusal read "mode 664"; the fixture pins them to 0644.
  bko-holt's check is unchanged.
- **The XFS-log fixer's ledger rows: left as they are (2026-11-25).**  chopin's
  ledger has 400 rows of run `fix-xfslog-chopin`.  All are tier 0 HARNESS for
  slackware15-uefi, written 14:20:39Z, with word BackShot2Alpine (the
  hand-run default; no `BS2_WORD`).  They are inert by design:
  - HARNESS never decides a cell (`bko.DECISIVE`, `plan.DECISIVE_VERDICTS`).
  - bs2's `done()` skips only on a PASS at the key.
  - `verdict_flips()` takes only another run's decisive rows as earlier ones.
  - Reports and the harness stop count only their own run's rows.
  - Walls come only from PASS and FAIL rows.
  - Their harness hashes predate later changes to bs2's files, so their keys
    can't recur.

  The ledger is append-only, with no way to retire a row.  Deleting the rows
  from chopin's file wouldn't remove them: the Mac's next pull keeps a row a
  host's file has lost in `chopin.lost.jsonl`, merges it into the view and
  warns about the loss (`ledger.pull_one()`).  So nothing was rewritten.
  Prevention landed in e754e95: bs2 writes rows only while a BackShot2 word
  runs (`BS2_WORD`) or with `BS2_LEDGER=1`, and says so on stderr otherwise.

- Whether ~15-16 h is acceptable for an every-second-CarpetBeater run, or
  whether non-Linux sources should draw fewer tier 1 cases (10) to keep it to
  one night. To decide after A0's and A2's measured times.
- Phase 2's shape changes: a spec of their own, after the first BackShot2All
  passes.
- Left by 2026-12-17's build ("A3-A6, built"): tiers 1 and 2 of A4-A6 (a
  BackShot2 case in ht1-bsd.sh, outside BackShot2's files; Redox in
  bs2-offline.sh); A3's own drift (a new GENERATOR); content recipes for
  ZFS, UFS/FFS, HAMMER2, BFS, RedoxFS; tier 0 dry runs in a booted guest;
  freebsd15-geli-ufs's GELI key file; A8.  2026-12-20 built, each with its
  farm proof waiting (Haiku's tier 1, "Haiku's tier 1, built", passed it on
  2026-12-22): illumos'
  tiers 1 and 2 for HoltTest2's four guests ("illumos at tiers 1 and 2,
  built"), A4's tiers 1 and 2 with UFS/FFS content and the GELI key file
  ("A4's tiers 1 and 2, built") and Redox's tier 1 in bs2-offline.sh
  ("Redox's tier 1, built").  Still left: omnios58's two at tiers 1 and 2
  (not HoltTest2 sources); HAMMER2, ZFS, BFS and RedoxFS content; the BSD
  families' own drift (disklabel, newfs and HAMMER2 geometry); tier 0 in a
  booted guest; A8.
