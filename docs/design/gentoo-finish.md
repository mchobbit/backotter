# Gentoo support: the finishing plan

2026-12-01. Approved by the user on 2026-12-02 with every recommended
decision (the last section); the user's go-ahead came on 2026-12-03:
building starts on Sunday 2026-12-13 at 04:00 (moved by the user on
2026-12-06 and again on 2026-12-07).
docs/design/gentoo.md (approved 2026-11-12)
built G1-G7, and BackShot1 has since passed twice on the A100: systemd with
LVM on LUKS2, run `gentoo-2.18-20261127-203852`, and OpenRC on btrfs, run
`gentoo-2.18-20261201-140722`. This plan covers what that spec left out or
left untested, ranked by what Gentoo users actually run and by the risk to
restore fidelity ([[restore-fidelity-first]]). It also fixes the
bookkeeping that has gone stale.

**Conventions.** est. marks an estimate. *Check* marks a fact to settle
before the code that depends on it. Code references are to local `main` at
8172f8fe. "Refused" means `load` stops with a message naming the setup.
"Untested" means it is claimed, but only a unit test or scenario covers it.
"Missing" means there is no refusal and no test: the generic path runs
silently. GF1-GF11 are the milestones and D1-D12 the decisions. The
estimates use gentoo.md's scale: its 4.75 d (est.) of G1-G7 were all done
on 2026-11-12, so a day here is a unit of work, not a calendar day.

## Status 2026-12-26

GF1-GF8 are code on `main`, merged from `og1/20261211`. The five new guests
are built, each on two hosts, and tested by hand from the second controller
(Bigfoot, `linux-og`). They are not published, have no corpus dump and stay
held in `testvm/test2/holds.json`. The user settled the four decisions
these runs raised on 2026-12-27 ("Open" below). "Where it stands" and "What's left" further down describe
2026-12-01, before the code.

The first table is the one of 2026-12-13: the code, and what each piece
still needed then. The second says what the farm runs of 2026-12-26 gave.

| # | Done as code | What it still needed on the farm (2026-12-13) |
|---|---|---|
| GF1 | (a)-(g) and the review: cee883b5, 3260189c, beba7297, 9e621458, 21da1f35, 5a961bea, fb1e5d0e, 37d61d47. judge.py's Gentoo mode excuse is gone; `gentoo` and `gentoo-systemd`'s golden plans re-blessed | HoltTest1 1G on `gentoo` and `gentoo-systemd` on two hosts, with the excuse gone: not run since. The Secure Boot refusal stays scenario-only (Risks) |
| GF2 | the scenario `gentoo_btrfs_subvolumes`, after run `gentoo-2.18-20261201-140722` (06840e34) | the corpus rows and re-dumps: open (below) |
| GF3 | `phase1 --detach`, `cycle --phase1`, bs1-qemu.py's `--detach` and `--ssh-drop`, the btrfs subvolume record and check (a6a285c5); its commit has test_bs1_*.py passing (1059) | every `bs1-qemu.py` rehearsal in its "Done when" |
| GF4 | `gentoo-btrfs`'s build, `LAYOUT=efi-btrfs` (5fa9330a); registered (09514efd); `stictest1/gentoo-btrfs` (2dc64295) | the build on one host and its match on a second, `vm-update --try`, publish, the corpus dump, SticTest1 (written, never run) and HoltTest1 1G on two hosts, bs1-qemu with GF3's check |
| GF5 | dump's `boot.gentoo.bls`, load's `bls` arm (`load/gentoo_bls.rs`) and `gentoo-sdboot` registered (92aa797e); its build (5fa9330a); review 57dbc734 (only this machine's token's entries remade, `BOOTCTL_KEEP_ETC`) | as GF4 without SticTest1 and bs1-qemu; GuestTest2's K-gentoo must read the ESP's kernels first (holds.json) |
| GF6a | dump's `storage.dmcrypt`, load's checks and keyslots (b0b70e0b); the dump records which keyslot dmcrypt's key file opens, so it and the passphrase keep their slots' numbers and costs (2026-12-26, after `gentoo-luks`'s HoltTest1 found the two costs swapped; holt-json.md, "The key slot of crypttab's key file"); `gentoo-luks`'s build (1b4a0f2d, 233d9076); registered (7d9d86ae) | as GF5 |
| GF6b | BackShot1 family R (ec01d665): `bs1-luks`, `bs1-unlock-key --dracut-done`, test_bs1_luks.py's cases | `bs1-qemu.py --luks-typed --strip-embedded-key` on `gentoo-luks`, once it is built |
| GF7 | dump's `boot.initramfs.ugrd`, load's `UGRD_ONE_IMAGE` (3032d8c9); `gentoo-ugrd`'s build (1b4a0f2d); registered (7d9d86ae). The *check* was settled from ugrd's docs and source only | as GF5; whether ugrd's validation passes in the rescue chroot is for HoltTest1 to show (the plan notes it as untested) |
| GF8 | the prebuilt `generic-uki` kept, `gentoo-uki` registered (ffd8b832); its build (5fa9330a) | as GF5; GuestTest2's K-gentoo must read the ESP's `EFI/Linux` UKIs first (holds.json) |

All builds of 2026-12-26 use the stage3 `20261108T170107Z` and the Portage
tree of 2026-12-26 00:45 UTC. Two builds of a guest never have the same
SHA-256, because each has its own disk IDs, keys and LUKS salts. So "the same
on both hosts" means the same stage3, tree and package plan, and it holds for
all five. Peaks are HoltTest1's RAM-disk peaks.

| # | Run on 2026-12-26 | Left |
|---|---|---|
| GF1 | HoltTest1 1G with the excuse gone: `gentoo` PASS on cage and czerny (4.3 GiB), `gentoo-systemd` PASS on cage and clementi (4.5 GiB) | nothing; the Secure Boot refusal stays scenario-only (Risks) |
| GF2 | nothing | the corpus rows and the re-dumps (below) |
| GF3 | bs1-qemu rehearsals PASS: `gentoo` and `ubuntu26-uefi` with `--detach --ssh-drop`, `fedora44-uefi` with `--detach` and the subvolume check | nothing; that a missing subvolume fails verify is covered by a unit test only |
| GF4 | `gentoo-btrfs` on cage and copland: HoltTest1 PASS on both (6.1 GiB); `vm-update --try` ok on copland; bs1-qemu `--detach` with the subvolume check PASS on cage (3 subvolumes, the same); SticTest1 on both: 33 PASS, 4 LIMIT, 1 FAIL | the FAIL is a known limit since 2026-12-27; publish, corpus dump, GuestTest2 |
| GF5 | `gentoo-sdboot` on czerny and clementi, rebuilt with `DNSSEC=no` (9426633cc): `--try` ok on both; HoltTest1 FAIL on both, on one field only (4.7 GiB). HoltTest1 of 2026-12-27, with the judge rule and `main`'s bko-holt: PASS on both | K-gentoo; publish, corpus dump, GuestTest2 |
| GF6a | `gentoo-luks` on cage and copland, with 4 GiB of memory (71cea7195): `--try` ok on both. HoltTest1 with main's bko-holt: PASS on cage, FAIL on copland; with the branch `fix/dmcrypt-key-slot`: PASS on both (5.0 GiB) | that branch is in `main` since 2026-12-27; publish, corpus dump, GuestTest2 |
| GF6b | `bs1-qemu.py --luks-typed --strip-embedded-key` on `gentoo-luks` PASS | nothing |
| GF7 | `gentoo-ugrd` on cage and copland: HoltTest1 PASS (4.9 GiB) and `--try` ok on both. ugrd's own validation passes in the rescue chroot, which answers GF7's *check*; the plan's note says so since 2026-12-30 | publish, corpus dump, GuestTest2 |
| GF8 | `gentoo-uki` on czerny and clementi, rebuilt as `gentoo-sdboot` was: `--try` ok on both. HoltTest1 with main's bko-holt: load refuses it (`/lib/modules/K/initrd`); with the branch `fix/gentoo-uki-initrd`: PASS on both (5.0 GiB), the UKI's SHA-256 unchanged | that branch is in `main` since 2026-12-27; K-gentoo; publish, corpus dump, GuestTest2 |

Open, and why:

- **Four decisions, settled by the user on 2026-12-27.**
  - `gentoo-btrfs`, SticTest1's FAIL: accepted as a known limit. Files
    compressed one by one (`chattr +c` or `btrfs.compression`), on a file
    system mounted without `compress=`, come back uncompressed on disk. Their
    contents, flags and property are right. Both tools write the data first
    and set the flags last. The check now has a row of its own for this,
    classed in `testvm/test2/stic/limits.json`. Wrong contents, flags or
    property still fail in their own rows. So does a file that comes back
    uncompressed on a target mounted with `compress=`. On the logs of
    2026-12-26 from cage and copland, the new judge gives 33 PASS, 5 LIMIT
    and no FAIL.
  - `gentoo-sdboot`, HoltTest1's FAIL: accepted with a narrow judge rule. The
    one field is `boot.gentoo.bls.kernels.0.initrd_bytes`: the remade initrd
    is about 65 KB larger, mostly `dm-multipath.ko` and `binfmt_misc.ko`,
    which the rescue machine had loaded. The restored system boots to
    "running" with 0 file differences. The rule (`gentoo_bls_initrd_why` in
    `testvm/holttest1d/judge.py`) covers only the entries that load remakes,
    and only where the rest of `boot.gentoo.bls` is the same. A missing size
    still fails, and so does one under three quarters of the source's. On the
    dumps of 2026-12-26 from czerny and clementi, the judge now finds 0
    differences. HoltTest1 with the rule and the merged bko-holt passes on both
    hosts (runs gfm-a and gfm-b, 2026-12-27).
  - `gentoo-luks`: `fix/dmcrypt-key-slot` is approved, and merged into
    `main`. On copland the two key slots' costs, 10 and 9, came back as
    9 and 10. On cage both cost 9, which hides the fault.
  - `gentoo-uki`: `fix/gentoo-uki-initrd` is approved, and merged into
    `main`.
- **Publishing the five guests.** The main machine's: a second controller
  publishes nothing. The builds are in
  `/bkoscratch/gentoofin-wt/GUEST/vms/GUEST` on the hosts named above.
  `janitor-rules.tsv` archives and then deletes `/bkoscratch/*-wt` 21 days
  after their last change, so publish before mid-January 2027, or build
  again.
- **The five corpus dumps**, after the publish. Until then golden_plans.rs
  would fail without the holds.
- **GuestTest2.** The five guests have run only `vm-update --try` by hand.
  For `gentoo-sdboot` and `gentoo-uki`, K-gentoo must first read the ESP:
  `testvm/test2/guest/check-image.sh` lists only `/boot/vmlinuz-*` and
  `/boot/kernel-*`, and their kernels are `ESP/MACHINE-ID/KV/linux` and
  `ESP/EFI/Linux/MACHINE-ID-KV.efi`. That edit re-keys every GuestTest2
  cell, so it waits until another change re-keys them anyway (the user,
  2026-12-27).
- **GF2's corpus rows.** `bs1-gentoo-btrfs` and `bs1-gentoo-luks` need the
  two A100 runs' dumps. Both runs are on Bigfoot, in its copy of mybig512
  (`mybig512-20261213/tree/backshot1/runs`). The dump isn't beside the
  repository there, so look for it inside the backup (GF2's *check*).
  `gentoo` and `gentoo-systemd` still have their holt-0.2.4 dumps in
  index.tsv; re-dumping them needs the guests booted on the farm.
- **GF9.** Both rows are in BackShot1All's `rows.json`
  (`lib-gentoo-systemd-luks`, `lib-gentoo-openrc-btrfs`), 30 min each (est.),
  and both backups are imported on Bigfoot. `--detach` is rehearsed (GF3).
  Neither row has run: that takes a BackShot1All on the A100, with the user.
- **GF10.**
  - Done: the five guests' rows in `ram-sizes.tsv` and `estimates.tsv` are
    measured (2026-12-26), and `holttest1all.batch` has all seven guests.
  - BackShot2's results are in Bigfoot's copy of the ledger, but not yet in
    bs2-all.md. `gentoo` and `gentoo-systemd` have only PASS rows, in
    `bs2all-20261128-101037` and in `bs2all-20261201-141303`. The later run
    has 14 tier 1 and 4 tier 2 rows for each, and 1032 and 1036 at tier 0.
  - GuestTest2 isn't solid for the two older guests. Their last runs, on
    2026-12-25, were a FAIL on log lines not yet accepted (`gentoo`), and a
    failed update and then a HARNESS stop because `emerge --sync` couldn't
    refresh its keys (`gentoo-systemd`). `DNSSEC=no` cured the same stop on
    `gentoo-sdboot`, but `gentoo-systemd` gets it only when rebuilt.
  - Image-state: only Chopin's `gentoo-systemd` has had a real update (one,
    not on the other hosts). `gentoo` has had none. No record says what
    `ping`'s file capability is after a real update.
  - The new guests join BackShot2 once they have corpus rows.
  - backshot1/README.md still says that GF3's rehearsals haven't run.
  - D12's monthly rehearsals aren't in `carpetbeater.batch`.

GF11 is done in the repo, apart from the README line just named. Memory
`gentoo-support.md` is on the Mac and not updated from here.

## Summary

- **First, four ways a Gentoo restore can come back wrong without failing.**
  - The initramfs comes back 0600 where the source had 0644. That is excused
    in the judges, not fixed.
  - The no-install.conf fallback picks dracut without checking that dracut
    is installed.
  - Secure Boot with the owner's own keys gets an unsigned GRUB and no word
    about it.
  - The ESP falls back to `/boot/efi` on a system whose fstab says `/efi`,
    when /efi wasn't mounted at the dump (only a warning today).

  Each becomes a fix or a refusal (GF1).
- **Then the boot setups the handbook teaches that bko-holt refuses, or
  has never run:**
  - systemd-boot (`layout=bls`), the handbook's Alternative 1 (GF5);
  - OpenRC with LUKS, the common hand-encrypted install: not refused, but
    non-systemd dracut over LUKS has no guest anywhere (GF6a), and BackShot1
    can only run it attended (GF6b);
  - ugrd, the other generator that satisfies the dist-kernel's `+initramfs`
    (GF7);
  - the prebuilt `generic-uki`, which needs no rebuild at all (GF8).

  Each one gets a guest, joins HoltTest1 1G, and gets a SticTest1 entry.
- **Close the coverage hole of the 2026-12-01 run.** OpenRC on btrfs exists
  only as that one A100 run. It gets a golden corpus row from the run's own
  dump (GF2) and a `gentoo-btrfs` guest (GF4). The guest also carries what
  every long-lived Gentoo has and no guest has: several kernels, installkernel's
  `.old` copies, `intel-microcode`'s early image, and the default `compat`
  layout. The first Thinkpad had the `.old` copies and microcode when it
  passed on 2026-11-12, but that machine is gone.
- **BackShot1's hand-run workaround becomes a feature.** The detached
  phase 1 becomes `phase1 --detach`, and the btrfs subvolume set gets
  checked (GF3). The two A100 backups rejoin BackShot1All (GF9).
- **Out of scope, as before:** ZFS, shim, genkernel, efistub, split-usr,
  `ID_LIKE=gentoo`, and dracut-built UKIs. ZFS and split-usr are now refused
  at plan time instead of failing silently or at run time (D4).
- ~9.25 d in all (est.), with ~5 d of it a core set (D1). The user's
  hands are needed only for GF9's BackShot1All rows and the optional A100
  installs (D8).

## Where it stands

| Variant | Real boot covered by | Status |
|---|---|---|
| OpenRC, LVM (ext4 / + XFS /home), ESP /efi, dracut, `gentoo-kernel-bin`, installkernel `grub` | guest `gentoo` (1G, SticTest1, corpus, GuestTest2, BS2); first Thinkpad 2026-11-12 | tested |
| systemd, LUKS2 > LVM, ESP as /boot, `kernel-KV` names | guest `gentoo-systemd` (same families); A100 2026-11-27 | tested; the A100 run is recorded only in memory |
| OpenRC, btrfs `@`/`@home`, ESP /efi | A100 2026-12-01 and its QEMU rehearsal only | no guest, no 1G, no SticTest1, no corpus row |
| `.old` copies, `*-uc.img` microcode | the first Thinkpad's BackShot1 only (`gentoo-2.18-20261112-185749`; gentoo.md:250-251, 263), a machine since gone; scenario tree scenarios.rs:3649-3654, 3825 | real boot once; no regression guest |
| `compat` layout; no install.conf; several kernels; a kernel with no `/lib/modules`; `kernel-KV.old`; `none` | scenarios only (scenarios.rs:3864-3906, 3939-4160) | untested |
| `gentoo-kernel` (source-built), `gentoo-sources`, OpenRC+LUKS (non-systemd dracut's `crypt`: no guest of any distribution has it), BIOS GRUB | nothing | missing |
| systemd-boot `bls`, ugrd, UKIs, shim, genkernel, `/lib/modules/K/initrd` | load refusals, asserted at scenarios.rs:3839-3888 | refused (since then: `bls`, ugrd and the prebuilt `generic-uki` are planned, the last with its own `/lib/modules/K/initrd`) |
| ZFS root, musl, split-usr | nothing refuses them | out of scope by the spec, but not enforced |

## What's left

### Restore fidelity: things load gets wrong quietly

1. **The initramfs mode.**
   - `DRACUT_ONE_IMAGE` (holt/src/load/commands.rs:1015-1023) runs
     `dracut --force` with dracut's umask 077, so the image comes back 0600
     where installkernel left 0644. Nothing records or puts back the old
     mode or owner.
   - It is excused instead of fixed: `testvm/holttest1d/judge.py:283-285`
     allows it by the regex `^boot/initramfs-[^/]*-gentoo[^/]*\.img$`
     (judge-test.py's `FsGentoo`, :1427-1440, pins it), and
     BackShot1's `bs1-manifest:74` already treats every `boot/initramfs-*`
     as expected to change.
   - So a hand-built kernel whose LOCALVERSION lacks `-gentoo` would show
     up as an fsmeta FAIL.
2. **The dracut fallback doesn't check for dracut.** With no install.conf,
   initramfs-* in /boot and no genkernel, dump says `dracut`
   (holt/src/boot.rs:1005-1007). Then:
   - if dracut is installed but the image came from something else (a
     hand-made cpio, better-initramfs, ugrd without installkernel), load
     replaces the owner's image with a host-only dracut one
     (commands.rs:7863-7882);
   - if dracut isn't installed, the boot stage fails at run time.
3. **Secure Boot without shim.**
   - The Gentoo Secure Boot wiki leads with the owner's own keys (sbctl,
     `SECUREBOOT_SIGN_KEY`). *Check* the wiki's current order before D3.
   - `firmware.secure_boot` is read (holt/src/efi.rs:336), but nothing in
     holt/src/load/ reads it.
   - Such a system gets an unsigned `grub-install` with no refusal and no
     note, and won't boot under Secure Boot. Only `via_shim` is refused
     (commands.rs:6559-6561).
   - The same holds for every other Linux whose dump has `secure_boot` true
     and no shim (Arch with sbctl, say): a generic gap that GF1 closes on
     Gentoo only, unless D3 says otherwise.
4. **The ESP fallback.**
   - With no ESP in the dump (only warned at report.rs:1427), the UEFI GRUB
     arm falls back to `--efi-directory=/boot/efi` (commands.rs:6717-6723),
     whatever fstab says.
   - On a Gentoo whose fstab says `/efi`, the plan names the wrong place and
     the backup lacks the ESP's files.
   - The dump warning at report.rs:1421-1433 doesn't cover an unmounted
     vfat `/boot`, which is `gentoo-systemd`'s layout.
5. **A false note.** `initrd_generator=none` notes that "the kernels boot
   without one" (commands.rs:7887) even when /boot still has initramfs-*
   images that grub.cfg names.
6. **Out of scope, but not enforced.**
   - A ZFS root on Gentoo plans dracut plus the generic ZFS path; no Gentoo
     arm refuses it.
   - split-usr fails at run time at the os-prober bind (gentoo.md:658).
   - musl has no marker in the plan at all.
7. **genkernel leftovers.** `kernel-genkernel-x86_64-K` and
   `initramfs-genkernel-x86_64-K` match `kernels_json`'s prefixes
   (boot.rs:766-797) and parse as a kernel `genkernel-x86_64-K`. Low
   severity; this goes into GF1 only if it is a one-line skip.

### Coverage: claimed, but never on a real boot

8. **OpenRC on btrfs.**
   - `gentoo.sh:100-114` lets only `GENTOO_METAL=yes` take `efi-btrfs`, and
     no make-bootstrap case or `rebuild-one.sh` line has it.
   - Nothing in Test2 regresses grub.cfg's `/@/boot/vmlinuz-K` with
     `rootflags=subvol=@`, the initramfs's `btrfs` module, or the missing
     OpenRC `lvm` service.
9. **What a long-lived Gentoo carries.**
   - Several kernels: the dist-kernel keeps old slots until depclean.
   - `.old` copies. The first Thinkpad had them (`emerge --config`,
     gentoo.md:250-251) and its BackShot1 passed, but that machine is gone,
     and neither A100 install nor any guest has them.
   - `intel-uc.img` and `amd-uc.img`. The first Thinkpad had microcode too
     (gentoo.md:263). They are in the scenario tree
     (scenarios.rs:3649-3654) but nothing asserts on them, and the guests
     and the metal path leave microcode out (`testvm/bootstrap/gentoo.sh:90`,
     :110).
   - The `compat` layout, which a bare `installkernel` writes (70-r1: no USE
     flag on by default).
   - No install.conf.

   Both guests are fresh installs with one kernel and installkernel `grub`.
10. **Kernels other than `gentoo-kernel-bin`.** `gentoo-kernel` and
    `gentoo-sources` have never been on a guest. `gentoo-sources` gets no
    USE clue (boot.rs:1017), which is only evidence text. `gentoo-kernel`
    installs the same files through the same installkernel as `-bin`; a
    hand-built `gentoo-sources` kernel (`make install`) with dracut is the
    handbook's manual path and differs only in its KV (`-gentoo`, no
    `-dist`) and its modules. Neither gets a milestone: D11 decides.
11. **OpenRC with LUKS.**
    - Missing in holt: no guest, and no reader for `/etc/conf.d/dmcrypt`.
      No guest of any distribution has dracut's non-systemd `crypt` module
      over a LUKS root (Void's are plain or ZFS), so load's host-only
      dracut in a chroot over LUKS is untested on that path everywhere.
    - Missing in BackShot1: dracut without its systemd module is family A,
      attended (`bs1-luks`:1446-1453; bs1-luks-unattended.md:80), and
      `gentoo-bootstrap.sh:184-188` refuses OpenRC with LUKS.
    - The only plan for it is the contingency `rd.luks.key=PATH:LABEL=…` in
      /etc/default/grub (bs1-luks-unattended.md:356-358), which would serve
      Void too.

### Refused, though the handbook teaches them

12. **systemd-boot, `layout=bls`** (commands.rs:7846-7850).
    - The generic `bootctl install --no-variables` arm exists
      (commands.rs:6826-6836), and EndeavourOS runs it.
    - Built already: dump reads loader.conf and the entries
      (`systemd_boot_json`, boot.rs:458-470) and lists the kernels and
      initrds the entries name under `/MACHINE-ID/KVER/` (`esp_inventory`,
      boot.rs:308-350), as Aeon's and EndeavourOS's need.
    - Missing: the kernels there aren't in `boot.kernels.installed`, which
      `gentoo_initramfs`'s dracut loop walks (commands.rs:7870-7882), and no
      arm writes dracut's image to `ESP/MACHINE-ID/K/initrd`.
13. **ugrd** (commands.rs:7888). It is stable on amd64 (2.2.0; *check*
    the tree's version on GF7's guest), one of the
    two generators that satisfy the dist-kernel's `+initramfs`, and built
    for LUKS and btrfs. It is detected (boot.rs:950-1006) and named in
    `PACKAGES` (holt/src/boot/packages.rs:547), but has never been run.
14. **UKIs** (commands.rs:7842-7845).
    - `generic-uki` is pre-signed and host-agnostic: keeping the restored
      UKI and making the entry is enough, which is KDE Linux's shape
      (holt/src/load/kdelinux.rs:175-213). That arm is built but KDE Linux's
      guest still waits for its K1 rebuild, so it is no proven precedent yet.
    - dracut- and ukify-built UKIs are host-only, but host-only UKIs are not
      new: Arch's mkinitcpio UKIs (command line from `/etc/kernel/cmdline`)
      are remade by load's mkinitcpio arm and passed BackShot1 on the A100
      2026-11-18 (memory arch-backshot1).

### Bookkeeping that has gone stale

15. **Run records.**
    - The A100's systemd PASS (`gentoo-2.18-20261127-203852`) isn't in the
      repo: backshot1/README.md:800 still says "Not yet run on the A100",
      and gentoo.md's "Gentoo on the A100" (:419-516) has only the
      rehearsal. gentoo.md:583-584 says the same of OpenRC on btrfs, stale
      since its 2026-12-01 PASS (README.md:867-870 has it).
    - gentoo.md:3-8 and 40-41, Decision 7 and holt/README.md:126-128 still
      say "the Thinkpad runs it". The A100 now runs Vanilla OS.
    - Memory `gentoo-support.md` is stale the same way.
16. **BackShot2.** gentoo.md:660 says BackShot2 on Gentoo comes "later", but
    bs2-all.md:69 lists `gentoo` and `gentoo-systemd`, and
    `bs2all-20261128-101037` ran their tier 1 and 2 cases. *Check* their
    results from the run's own report (not found under ~/backotter-work on
    the Mac); that run's fixes are paused and a full rerun is approved
    (memory img-speedups), so the write-up should take the rerun's.
17. **BackShot1All.** bs1-all.md:264-270 still lists Gentoo as a dropped row.
    mybig512 now holds both A100 backups.
18. **Test2.**
    - `testvm/test2/estimates.tsv:126,128` (holt) and :187-188 (guest) are
      G2b-era placeholders.
    - The corpus rows (`holt/tests/corpus/index.tsv:39-40`) are holt-0.2.4
      dumps.
    - Neither guest has a recorded image-state.
    - Whether `ping` gained its file capability after the first real update
      (gentoo.md:318-320) is unchecked.
19. **BackShot1 tooling.**
    - Phase 1 on the A100 had to be run by hand (`systemd-run`, or `setsid
      nohup` on OpenRC) because the controller runs it in the foreground
      over SSH (`backshot1:262-264`).
    - The first OpenRC try failed because its ad-hoc log was in /root
      (README.md:870-872).
    - Nothing compares btrfs subvolume sets. bs1-verify's only btrfs check,
      space (bs1-verify:402), runs inside its ostree branch, so a plain
      btrfs system gets none; the 2026-12-01 run's notes flag a nested
      `/srv` subvolume nothing checked (memory gentoo-a100-backshot1).
    - `gentoo-bootstrap-qemu.sh`'s two rehearsals run only on demand. The
      binhost moves daily (gentoo.md's Risks), so the metal path can break
      between A100 installs with nothing to say so.

## Pieces to build (ordered, est.)

Changes to bko-holt source go through High subagents, one per milestone
([[effort-max-when-it-pays]]). Every run goes through `testvm/pick-host`.

| # | Piece | Done when | Effort |
|---|---|---|---|
| GF1 | **bko-holt fidelity fixes.** (a) `DRACUT_ONE_IMAGE` reads the image's mode and owner (`stat -c '%a %u:%g'`) before dracut and puts them back after, then the judge.py:283-285 rule and its judge-test.py:1427-1440 cases go (D2). (b) The fallback says `dracut` only if dracut is installed (`has("dracut")`), else `unknown` and a refusal naming it. (c) A Gentoo dump with `firmware.secure_boot` true and not `via_shim` is refused (D3). (d) On Gentoo, a missing ESP whose fstab names one is a problem, not a fallback to /boot/efi; the dump warning also covers an unmounted vfat `/boot`. (e) The `none` note says what it saw when /boot still has images. (f) Plan-time refusals on Gentoo for a ZFS root and for split-usr (`/bin` not a link into /usr); a musl CHOST gets a note "untested" (D4). Scenario tests for each; re-bless `gentoo` and `gentoo-systemd`'s golden plans | `cargo test` passes; the scenario's plan chmods back to the source's mode; HoltTest1 1G (`gentoo`, `gentoo-systemd`) PASSes on two hosts with the judge rule gone and 0 fsmeta differences; no other system's golden plan changes | 0.75 d |
| GF2 | **Corpus and scenarios from the A100 runs.** `bs1-gentoo-btrfs` and `bs1-gentoo-luks` corpus rows from the two runs' bs1-backup dumps, as `bs1-slackware-current` was (corpus README:590-611). A btrfs-subvolume Gentoo scenario in scenarios.rs (`kernel-KV` already has one, scenarios.rs:4010-4033). Re-dump `gentoo` and `gentoo-systemd` at the current holt. *Check* whether the run directories on the Mac hold the dumps, or whether mybig512 must be read | two corpus builds give the same sha256; leak scans are 0 on both hosts and the Mac; the btrfs plan has `/@/boot` and `rootflags=subvol=@` through grub-mkconfig, dracut's `btrfs` module and the `/efi` grub-install | 0.3 d |
| GF3 | **BackShot1 tooling.** `phase1 --detach` in `backshot1` and `bs1-backup`, on bs1-restore's pattern (:60-76: `setsid -f`, or `daemon` on FreeBSD; output and exit file in `/run/backotter/`), polled by the controller, which prints `RUN=`; then `cycle` uses it. bs1-backup records `btrfs subvolume list -a /` (nested ones too) and bs1-verify compares the set (paths and read-only flags, not IDs) outside the ostree branch, and skips it when the baseline has no record (every backup on mybig512 predates it). This changes verify for every btrfs BackShot1, not only Gentoo's. README notes beside phase 2's. *Check* whether `bs1-qemu.py` drives phase 1 through `backshot1` or calls bs1-backup itself | `test_bs1_*.py` pass, with a case for a baseline without the record; `bs1-qemu.py` on `gentoo` (OpenRC) and `ubuntu26-uefi` (systemd) PASS with `--detach` and an SSH drop forced mid-phase 1; one on a btrfs guest (`fedora44-uefi`; *check* its layout) PASSes with the subvolume check, and a deliberately missing subvolume fails verify | 0.6 d |
| GF4 | **`gentoo-btrfs` guest** (D5). OpenRC, `efi-btrfs` (open gentoo.sh:100-114's gate to `GENTOO_METAL=no`, plus the layout in `bootstrap/common.sh`), installkernel with `dracut` only, so `layout=compat` with grub-mkconfig run by the build; two `gentoo-kernel-bin` slots (*check* that the pinned tree has two versions with binary packages); `emerge --config` for `.old` copies; `sys-firmware/intel-microcode[initramfs]`. `make-bootstrap.sh` case, `rebuild-one.sh`, rebuild-inputs, `classes.json` (G, uefi), `holt/spec.json`, `guest/spec.json`, `ram-sizes.tsv`, `estimates.tsv`, golden corpus, `stictest1/gentoo-btrfs` with a btrfs fixture (`stic/manifests.json`, `limits.json`, check-manifests' count), the vm-store, a GuestTest1 grade | built on two hosts from the same stage3, tree and package plan (not the same SHA-256: "Status 2026-12-26"); boots alone; `vm-update --try` ok; SticTest1 0 FAIL on two hosts for both archivers; HoltTest1 1G PASS on two hosts, with both kernels' images remade, the `.old` note, `intel-uc.img` unchanged and listed by the restored grub.cfg; `bs1-qemu.py` PASS with GF3's subvolume check | 1.25 d |
| GF5 | **systemd-boot (`layout=bls`).** dump: the entries and the `/MACHINE-ID/KVER/` files they name are read already (boot.rs:308-350, 458-470); what is new is Gentoo's kernel list from them (version, `modules_installed`, the initrd's path), so `gentoo_initramfs` can walk it. load: a `bls` arm in `gentoo_initramfs` that runs `DRACUT_ONE_IMAGE` onto `ESP/MACHINE-ID/K/initrd`, then the generic `bootctl install --no-variables` (commands.rs:6826-6836) and the NVRAM entry; a source whose `/etc/machine-id` isn't the ESP directory's name is refused; `grub` stays as now. Guest **`gentoo-sdboot`**: systemd, `installkernel[dracut,systemd,systemd-boot]`, ESP at /efi, ext4 root, no LVM. The same registrations as GF4 | as GF4 (no bs1-qemu); the restored ESP's entries and images have the source's names; firmware boots `systemd-bootx64.efi`; the machine-id refusal has a scenario | 1.25 d |
| GF6a | **OpenRC with LUKS, by dracut: holt and the guest.** Guest **`gentoo-luks`**: OpenRC, LUKS2 holding vg0 (ext4 /, XFS /home), ESP /efi, dracut's `crypt` without systemd, `rd.luks.uuid` in /etc/default/grub, key file in the initramfs, plus a second LUKS volume opened by OpenRC's `dmcrypt` from `/etc/conf.d/dmcrypt` (its key file on /). holt: a dump reader for `/etc/conf.d/dmcrypt`, so load checks that every device and key file it names is in the restored layout and backup | as GF4; after HoltTest1's restore the remade image has dracut's `crypt` module and no `systemd`, unlocks / by its key file, and OpenRC's `dmcrypt` opens the second volume; a scenario refuses a dmcrypt line naming a device the layout lacks | 1 d |
| GF6b | **OpenRC with LUKS: BackShot1.** A non-systemd dracut drive-unlock family in `bs1-luks` (`rd.luks.key=PATH:LABEL=mybig512` through /etc/default/grub and grub-mkconfig, for Void too; bs1-luks-unattended.md's contingency). *Check* first how verify can tell the drive's key opened it: OpenRC has no journal, so likely a dracut hook writing `/run/backshot1-unlock`, as families D and E do. `gentoo-bootstrap.sh --layout luks-efi` and its rehearsal only with D8's second option (+0.25 d) | `test_bs1_luks.py` cases for the family; `bs1-qemu.py --luks-typed --strip-embedded-key` on `gentoo-luks` PASS, the restored system opened by the drive and asking without it; bs1-adopt run twice changes nothing | 0.75 d |
| GF7 | **ugrd.** A load arm in the chroot, once per kernel: `ugrd --kver K /boot/initramfs-K.img`. *Check* first, on the guest, how ugrd validates against the running system from a rescue chroot (its host-only checks read mounts and `/proc/cmdline`), and which of its options keep the source's config. Guest **`gentoo-ugrd`** (D6): OpenRC, LUKS2 holding btrfs `@`/`@home`, ESP /efi, installkernel `[ugrd,grub]` | as GF4; the image that ugrd remade unlocks the restored LUKS by key file and mounts `@` | 1.5 d |
| GF8 | **UKIs** (D7). The `uki` layout with `uki_generator=none` and `gentoo-kernel-bin[generic-uki]`: keep the restored `ESP/EFI/Linux/*.efi` and make the NVRAM or systemd-boot entry, as KDE Linux's load does; `dracut` and `ukify` stay refused. Guest **`gentoo-uki`** (systemd-boot + generic-uki), built from GF5's build with a different USE | as GF5; the UKI is byte-identical after the restore, no `bootctl install` or `grub-install` is planned over it unless the source had that loader, and the firmware boots it by the restored entry | 1 d |
| GF9 | **BackShot1 rows.** Two Gentoo rows rejoin bs1-all.md, restoring the A100 backups `20261127-203852` (family S) and `20261201-140722` (OpenRC/btrfs) in the next BackShot1All. New A100 installs only per D8 | the rows are in bs1-all.md with estimates; both PASS in the next BackShot1All | 0.25 d |
| GF10 | **Test2 bookkeeping.** `testvm/test2/estimates.tsv` (holt and guest rows) from measured runs; the GuestTest2 image-state of every Gentoo guest and ping's capability after the first real update; Gentoo's BackShot2 results written into bs2-all.md, from `bs2all-20261128-101037` or its approved rerun, and the new guests as BS2 sources in its "Other Linux" lane once they have corpus rows; `holttest1all.batch` (h1g, :22) and README's 1G row; `gentoo-bootstrap-qemu.sh`'s two rehearsals made recurring per D12 | `t2` estimates match runs within 25%; GuestTest2 solid for every Gentoo guest; bs2-all.md has Gentoo results; both rehearsals PASS once from where D12 puts them | 0.4 d |
| GF11 | **Docs and memory.** gentoo.md: a variant status table, the A100 systemd run in "Gentoo on the A100", fix :583-584, Out of scope's BS2 line, a pointer here; the A100 run in backshot1/README.md:800; holt/README.md:126-128; layload.md's Gentoo arms (bls, ugrd, UKI, mode); memory `gentoo-support.md` and the HoltTest1 1G line | each reference names the guests and runs that test it | 0.2 d |
| | *≈ 9.25 d in all; the core (GF1-GF5, GF9-GF11) ≈ 5 d* | | |

Order: GF1 and GF3 in parallel, then GF2. GF4 needs GF1, and needs GF3 for
its rehearsal. GF5 comes next, and GF8 needs GF5's kernel list and guest
build. GF6a and GF7 are independent of GF5; GF6b needs GF6a's guest and
GF3. GF9 needs GF3, GF10 comes after the guests, and GF11
comes last. GF1-GF8's code is on `main` and pushed (2026-12-26). What is
left goes in this order: the publish, the corpus dumps, then GuestTest2
("Status 2026-12-26").

## Costs (est.)

| # | Host time | Disk | The user's time |
|---|---|---|---|
| GF1, GF2 | HoltTest1 1G on two hosts, ~1 h of queue a host | none | none |
| GF3, GF6b | three `bs1-qemu.py` rehearsals for GF3, one or two for GF6b, ~15 min each | none | none |
| GF4-GF8 | a build of 10-20 min each (579-707 s measured for the first two); source builds of dracut, grub, installkernel and the kernel package; systemd with USE=cryptsetup for GF5/GF8; ugrd's Python deps for GF7. Per guest: SticTest1 ~5 min and HoltTest1 ~5 min a host, then GuestTest2 nightly | ~7 GiB qcow2 a guest, 4-5 new guests: ~35 GiB of masters in the Bigfoot vm-store plus a cached copy on each host that runs them; stage3 inputs ~0.3 GiB a guest in rebuild-inputs | none |
| GF9 | two rows in BackShot1All, ~25-30 min each on the A100 (bs1-all.md's average row; the 2026-12-01 round itself took 5 min) | the backups already on mybig512 | BackShot1All's usual (the stick, Done clicks) |
| D8's optional A100 installs | `gentoo-bootstrap.sh` ~20 min each, then a cycle | a backup each on mybig512 (~6 GiB) | F12 to the stick, about 10 min each; the first boot of a LUKS install asks for the passphrase on screen |

## Risks

- **ugrd in a rescue chroot.** It is host-only by default and checks the
  system it builds on. In a chroot from the rescue stick it may read the
  stick's mounts and command line, and refuse or build the wrong image.
  GF7's *check* comes before any code. The fallback is to keep the restored
  image with a note, which is D6's alternative.
- **The binhost moves.** Each new guest adds source builds (systemd-boot's
  USE, ugrd, microcode) and can stop on a package the allowlist lacks. That
  stops by name, as gentoo.md's Risks describe; `SOURCE_OK` grows.
- **GF1 changes plans.** The mode fix and the refusals change only Gentoo's
  golden plans if they stay in `gentoo_initramfs`. Moving the mode fix into
  the generic dracut loop (D2's alternative) would re-bless Fedora's,
  Void's and others' plans and needs their HoltTest1 runs again.
- **The Secure Boot refusal can't be tried on a real boot.** The A100's
  Secure Boot stays off ([[a100-secure-boot-off]]), and a Gentoo guest
  booted under OVMF with Secure Boot on would need the owner's keys
  enrolled and a signed GRUB, which is D10's guest. So the refusal is
  tested by a scenario only (`firmware.secure_boot` set in the dump), and
  says so.
- **systemd-boot's machine-id.** The `bls` arm depends on the restored
  `/etc/machine-id` matching the ESP's directory name. A source whose two
  differ (a reinstalled ESP) must be refused, not given a fresh directory.
- **An XBOOTLDR at /boot is tested by scenarios only.** With the ESP at /efi
  and the kernels and entries on an XBOOTLDR /boot, `boot.gentoo.bls.esp` is
  /boot, and load remakes each initramfs there with its mode and owner kept
  (code review of 2026-12-31, issue 13). No guest has that layout. The `uki`
  layout's UKIs are still taken from an ESP alone.
- **Four or five new guests add to the nightly queue.** GuestTest2 grows by
  about 20 min a night (est.).
- **GF3's subvolume check reaches every btrfs BackShot1.** CachyOS, NixOS,
  Void, Leap and the rest gain a check they have never had; a source with
  a snapshotter that makes subvolumes between phase 1 and verify would
  fail it. Snapper's and the other `SNAPSHOTTERS` (bs1-common:198) are
  held during a run, but the check must ignore what they own
  (`.snapshots/*`) or GF3 re-runs those rows' rehearsals first.
- **GF8 leans on an unproven arm.** KDE Linux's keep-the-UKI load is built
  but its guest still waits for a rebuild (memory kde-linux-support), so
  `gentoo-uki` may be the first real boot of that shape.

## Out of scope

- **ZFS root:** not on the binhost (a ~15 min source build on every rebuild
  and update), and no user setup asks for it. GF1 refuses it on Gentoo
  instead of planning blind. A `gentoo-zfs` with ZFSBootMenu stays its own
  piece (D9).
- **shim:** Gentoo ships no signed GRUB; the owner signs it with a MOK.
  Refused as now (D10). GF1 adds the own-keys refusal beside it.
- **genkernel:** upstream calls it unmaintained. Refused, no guest.
- **efistub:** experimental by installkernel's own account (*check* its
  current status before D1). Refused by the layout refusal
  (commands.rs:7846-7850).
- **dracut- and ukify-built UKIs:** host-only images with the command line
  baked in. Refused (D7).
- **`/lib/modules/K/initrd`:** refused, except the prebuilt
  `generic-uki`'s own (2026-12-26, found by HoltTest1 of `gentoo-uki`).
  Portage's `kernel-install.eclass` (`kernel-install_install_all`) takes
  the UKI's `.initrd` section out into `/usr/src/linux-K` on every install
  and links `/lib/modules/K/initrd` to it. The backup's copy is right as it
  is and nothing remakes it, so load plans it with a note where it keeps the
  UKI: the `uki` layout, no generator, systemd-boot, K's UKI in the ESP's
  `EFI/Linux`. `boot.gentoo.generic_uki` doesn't name the kernel, so K must
  be the only installed distribution kernel's version. With two installed,
  the dump can't tell whose UKI is the generic one, and load still refuses,
  naming them and the way out. Only that one kernel's UKI is called generic
  in the plan's notes; any other in `EFI/Linux`, and kernels an earlier
  `bls` layout left, are kept with a note that they may not boot on other
  hardware.
- **split-usr:** 23.0 profiles are merged-usr. Refused at plan time by GF1.
- **musl:** the wiki still calls the profiles experimental, and Void and
  Chimera cover musl. A note, no guest.
- **`ID_LIKE=gentoo` (Funtoo, Calculate):** refused (osrel.rs:609-628).
- **BIOS GRUB on Gentoo:** the generic BIOS arm, run by other guests. No
  Gentoo guest.
- **Hand-built kernels with no initramfs (`none`):** still a scenario only
  (D11). The note says "untested on a real boot".
- **The +img panel:** no Gentoo guest (classes.json `holt.img_panel`).
  Its dracut sources are `rocky10-raid5` and `aerynos`; `guix15-luks`
  covers LUKS from the stick but not dracut (Guix's initrd is its own).
  Adding a Gentoo cell costs every image round.
- **`gentoo-kernel` (source-built dist-kernel):** the same files and
  installkernel path as `-bin`, only built locally; a guest would add a
  kernel build of an hour or more to every rebuild and update. No guest.
- **ARM64 Gentoo:** not in docs/design/arm64.md's set; no guest.

## Decisions for the user

1. **Scope.** All of GF1-GF11, ~9.25 d (recommended: the handbook's
   setups, OpenRC+LUKS among them, are what Gentoo users run, and each
   comes with a guest). Or the core only (GF1-GF5, GF9-GF11, ~5 d), with
   OpenRC+LUKS still untested and attended, and ugrd and UKIs still
   refused. Or GF1-GF3 and the
   bookkeeping (GF9-GF11) only, ~2.5 d: the fidelity fixes and btrfs
   coverage through the corpus row alone, with no new guests and no
   new boot setups.
2. **The initramfs mode fix.** Only in `DRACUT_ONE_IMAGE`, Gentoo's arm
   (recommended: the only arm with a judge excuse; changes only Gentoo's
   plans). Or in every dracut arm too, which is safer for later sources but
   re-blesses every dracut system's golden plan and reruns their HoltTest1
   groups (+0.5 d).
3. **Secure Boot with own keys (no shim).** A refusal on Gentoo
   (recommended: a restore that won't boot under Secure Boot shouldn't
   plan). Or a note only, so the owner re-signs after the restore. Or a
   refusal on every Linux, which is broader and checks every UEFI golden
   plan (+0.25 d). Or skip `grub-install` and keep the restored, owner-signed
   `grubx64.efi`, as Solus and AnduinOS keep theirs: it boots if its
   embedded prefix still resolves (lvmid and filesystem UUIDs are kept),
   but untested without D10's guest (+0.5 d with it).
4. **Out-of-scope enforcement.** Refuse a ZFS root and split-usr on Gentoo
   at plan time, with a musl note (recommended: no silent unclaimed
   paths). Or leave them silent, as now.
5. **`gentoo-btrfs`'s shape.** `compat` layout, two kernels, `.old` copies
   and microcode, on the A100 run's btrfs layout (recommended: one guest
   covers five untested paths, and GF2's corpus row pins the A100's exact
   `grub` layout). Or an exact copy of the A100 install, which leaves
   `compat`, `.old` and microcode untested.
6. **ugrd.** Supported, with a guest on LUKS and btrfs, ugrd's main use
   (recommended). Or keep the restored ugrd image with a note and no guest
   (0.25 d, untested). Or keep refusing it.
7. **UKIs.** Keep the restored `generic-uki` and make its entry
   (recommended: no rebuild, the same shape as KDE Linux). Or also remake
   dracut-built UKIs with `dracut --uefi` in the chroot (+0.5 d, host-only,
   with the command line read from `/etc/kernel/cmdline`, as load already
   does for Arch's mkinitcpio UKIs, which passed BackShot1 on the A100).
   Or keep refusing all UKIs (−1 d).
8. **The A100.** Only GF9's two rows, restoring backups already on mybig512
   (recommended: no reinstall and no hands beyond BackShot1All's). Or also
   install and run `gentoo-luks` (OpenRC, drive unlock) and `gentoo-sdboot`
   on the A100 after their rehearsals, about 1 h of the user's time and
   ~1 d: `gentoo-bootstrap.sh` gains `--layout luks-efi` and an sdboot
   layout, each with a `gentoo-bootstrap-qemu.sh` rehearsal (0.25 d each),
   then the two runs. The A100 currently runs Vanilla OS, so it would
   first need a backup of that.
9. **ZFS.** Stays out (recommended). Or a `gentoo-zfs` guest with dracut
   and ZFSBootMenu, reusing the void-zbm load arm (+1 d, and a zfs source
   build on every update).
10. **shim.** Stays refused (recommended: untestable on the A100 with
    Secure Boot off, and rare on Gentoo). Or keep the restored MOK-signed
    `grubx64.efi` and skip grub-install, as Solus and AnduinOS do (+0.5 d,
    a guest with OVMF Secure Boot and an enrolled MOK).
11. **Hand-built kernels.** `none` stays a scenario, with the note saying
    it is untested, and a hand-built kernel with dracut rides on the
    dist-kernel's path untested (recommended). Or a `gentoo-handbuilt`
    guest with `gentoo-sources`, `make install` through
    `installkernel[dracut,grub]` for one kernel and a second with virtio
    and ext4 built in and no initramfs, which covers both arms and the
    `-gentoo` KV that the judge's mode excuse keyed on (+0.75 d, plus a
    ~20-30 min kernel build on each rebuild and update).
12. **The metal-path rehearsals.** `gentoo-bootstrap-qemu.sh` (systemd and
    `--openrc`) monthly in CarpetBeater (recommended: the binhost moves,
    and a broken metal path otherwise shows only at the next A100 install;
    ~40 min of host time a month). Or on demand before an A100 install, as
    now.
