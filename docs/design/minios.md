# MiniOS: should bko-holt support it?

2026-12-28. A study only: no code was changed, no image was downloaded and
nothing ran on a farm host or a test laptop. The user hasn't decided whether to
support MiniOS.

## In short

**Recommendation: refuse MiniOS clearly in `dump`, both kinds of install, and
do that soon. Don't support it now. Look at the native install again in about
six months, if someone needs it.**

- **bko-holt accepts MiniOS today, by accident.** MiniOS very probably keeps
  Debian 13's os-release, so both kinds of install pass as "Debian 13".
- **`dump` then succeeds without a warning, and `load` refuses to restore.** We
  tried this on four mock systems (section 2). The user learns that the backup
  can't be restored only when they need it, perhaps after the disk is gone.
- The first idea was "support the native install, refuse the stick-style one".
  It is half right. The stick style should be refused. But the native install
  **isn't ordinary Debian** in the two places a restore depends on: the
  initramfs tool and, on UEFI, the boot loader.
- A clear refusal costs about 0.5 day. Native support costs about 2.5 days more,
  plus upkeep for a project that is in effect one person's and that made six
  releases in ten days this month.
- The best part of the fix isn't about MiniOS. One general rule, "refuse when
  `/` isn't on a disk", should also catch other live systems that use a parent's
  os-release.

## How sure each fact is

- **Read:** read in the project's source, documentation or package index on
  2026-12-28. "Sources" lists them, with their commits.
- **Tested:** seen by running bko-holt on a mock system (section 2).
- **Inferred:** follows from what was read, but not seen on a real MiniOS.
- **Not confirmed:** we don't know.
- **est.:** an estimate.

## 1. Facts

### The project

| What | Finding | How sure, source |
|---|---|---|
| Base | Published images: Debian 13 "trixie". The build scripts can also use other Debian, Ubuntu and Devuan releases | Read: [L] |
| Maker | In effect one person: 950 commits in the main repository, and 1 each from two others | Read: [G] |
| Age and interest | Repository made on 2021-12-03; 921 stars, 68 forks, 10 open issues | Read: [G] |
| Users | Downloads from GitHub: 5.1.1 Standard (64-bit) 134,210 and Ultra 59,267; 6.0.5 Standard 4,675 in its first two weeks. Copies on SourceForge aren't counted | Read: [G] |
| DistroWatch rank | We were told it is in the top 100. The site refuses automated reading | Not confirmed |
| Editions | Standard, Toolbox and Ultra (Xfce); Flux (Fluxbox). 64-bit, and 32-bit for Standard and Flux | Read: [G] |
| Releases | 5.0.0 on 2025-08-22, 5.1.0 on 2025-11-29, 5.1.1 on 2026-01-07. Then 6.0.0 on 2026-12-05 and 6.0.1 to 6.0.5 by 2026-12-14 | Read: [G] |
| Release model | Fixed releases. "Upgrading an existing MiniOS installation is not supported" (6.0.0's notes) | Read: [G] |
| Trust | SHA-256 files only, no signature on the images. The apt repository is signed, but the build fetches its key over plain HTTP | Read: [D], [L] |

### The system

| What | Finding | How sure, source |
|---|---|---|
| os-release | Nothing in the build or the installer writes `/etc/os-release`, and MiniOS's repository has no `base-files` package. So **both kinds** should have Debian's: `ID=debian`, `VERSION_ID="13"` | Inferred: [L], [I], [P] |
| Its own marker | `/etc/minios-release`, with `NAME="MiniOS Linux"`, `VERSION` (such as `6.0.5`) and `EDITION`. The native installer doesn't remove it, so both kinds should have it | Read: [L]; on an installed system, inferred |
| Init | systemd (sysvinit on a Devuan base) | Read: [L] |
| Packages | apt and dpkg, from Debian (backports on) and `deb.minios.dev` | Read: [L] |
| Kernel | Debian's on 64-bit, MiniOS's own on 32-bit | Read: [L] |
| Installer | `minios-installer` (graphical) and `minios-deploy` (command line). Both make both kinds of install | Read: [I] |

### The two kinds of install

MiniOS calls them **Classic** (native) and **Modular** (stick style).

| | Native ("Classic") | Stick style ("Modular") |
|---|---|---|
| What is on the disk | An unpacked Debian system | A `/minios` directory: read-only squashfs modules (`*.sb`), `boot/` and `changes/` |
| `/` when running | ext4 (default), ext2 or btrfs; other types if the user made them first | A union of the modules and one writable layer: AUFS, or OverlayFS when AUFS can't load or Secure Boot is on |
| Where changes go | On `/` | In a numbered session under `changes/`: plain files, or a container (`dynfilefs`, `dynblk`, VMDK, raw ext4 image, or a squashfs written at shutdown). Without persistence, only in RAM |
| Partitions, UEFI | GPT: 100 MiB FAT32 ESP at `/boot/efi`, root, optional swap | MBR even on UEFI: root first, a 100 MiB ESP last. With a FAT32 root, one partition |
| Partitions, BIOS | MBR: root, optional swap | The same disk, started by SYSLINUX |
| Other ways to install | Free space; beside another system; by hand | Inside an existing partition's `/minios`; written to a stick with dd, Rufus or Ventoy |
| Encryption | None | LUKS2, for some session containers only |
| LVM, RAID, ZFS, btrfs subvolumes | None | None |
| Loader, UEFI | Debian's signed shim and GRUB, **copied from the live medium** to `EFI/boot`, with no boot entry. On an ESP shared with another system: `EFI/minios` and an entry named "MiniOS" | The same signed files, on the medium |
| Loader, BIOS | GRUB from `grub-pc`; without a network, EXTLINUX | SYSLINUX |
| Initramfs | `dracut-core`, driven by MiniOS's own package `minios-native-dracut`, which conflicts with `dracut` and `initramfs-tools` | A live initramfs, `dracut-mos` or `livekit-mos` |
| `/etc/fstab` | By UUID | Written at each boot: `overlay / overlay …` or `aufs / aufs …` |

All read in [I] and [D]. Nobody has seen either on a disk of ours.

Three more points about the native install:

- **On UEFI it has no `grub-install`.** The installer adds
  `grub-common` and `efibootmgr`, but not `grub2-common`, `grub-efi-amd64` or
  `shim-signed`. So apt never updates the loader either (read: [I]).
- **It is new.** 6.0.0 was the first release to offer it as "Classic
  installation", and 6.0.1, 6.0.2 and 6.0.4 each repaired it (read: [G]).
- Its copy step keeps ACLs but not other extended attributes, so files such as
  `ping` may lose their capabilities at install time (inferred from [I]). That
  is MiniOS's own fault. We would restore what is there.

Secure Boot should work on 64-bit, since the shim, GRUB and kernel are Debian's
(inferred).

### How to tell the two apart

| Sign | Native | Stick style |
|---|---|---|
| `/etc/minios-release` | present | present |
| `/` in `/proc/self/mountinfo` | on a block device | type `aufs` or `overlay` |
| Kernel command line | no `boot=live` | has `boot=live` |
| `/run/initramfs/minios-data-path` | absent | present |
| Package `minios-native-dracut` with `/var/lib/minios-native-dracut/enabled` | present; the file marks a native install | the package may be there, the file isn't |

**The reliable test is the first two rows.** `/etc/minios-release` says it is
MiniOS. The file system of `/` says which kind. Both hold at the moment of the
dump and need no version number. A sign from Debian's own files wouldn't do:
those are the same on both.

From a rescue stick, a stick-style disk has no `/etc/os-release` on any
partition, only `minios/*.sb`. `check_supported()` refuses a system without
one (read in our code; not tried).

## 2. What bko-holt does today

### The test

We built bko-holt at `ecca605e5` on the Mac and made four mock systems from
what the sources say: os-release, mounts, fstab, package list, disk and
partitions. `dump` ran as if it were root. `load` made its plan on a fake
rescue system with a blank disk of the same size, by the same code as the
golden-plan tests. No test was added to the repository.

| Mock system | `dump` | What it lists to back up | `load`'s plan |
|---|---|---|---|
| Stick style, `/` on OverlayFS | succeeds, **no warning** | only the medium, at `/run/initramfs/memory/data`; no `/` | refused, 3 problems |
| Stick style, `/` on AUFS | succeeds, **no warning** | `/` with no device, and the medium | refused, the same 3 |
| Native, UEFI | succeeds; no warning about the system | `/` and `/boot/efi` | refused, 1 problem |
| Native, BIOS with GRUB | succeeds, **no warning** | `/` | refused, 1 problem |

(The native UEFI dump did warn that it saw no UEFI variables. The mock has
none; a real machine does.)

`load`'s problems, shortened:

- Stick style: "nothing in fstab … mounts /"; no initramfs generator that load
  knows; "boot loader unknown (BIOS)".
- Native: "no initramfs generator bko-holt load knows (the dump found none) …
  the initramfs can't be made again".

**Limits of the test.** The mocks hold what we expect on a real MiniOS, not
what we have seen there. If the real os-release says something else, `dump`
refuses already.

### Why

- `check_supported()` (`holt/src/osrel.rs`) looks at `ID` and the major version
  only. Nothing looks at `/etc/minios-release`.
- `mounts.rs` drops `overlay` as a file system that says nothing about the disk.
  It doesn't know `aufs`, so that one stays, without a device. Neither case
  makes `dump` ask where `/` is.
- `boot.rs` finds dracut on a Debian system by the package `dracut`. A native
  MiniOS has `dracut-core` and `minios-native-dracut` instead, so the generator
  is recorded as none.

### Could a dump succeed and leave data out?

**Yes, on the stick style.** The layout names the medium, not `/`. What the
backup holds then depends on how it is made:

- **It follows the list on OverlayFS:** it holds the medium's files. The current
  session is among them, copied while it is being written. For a container
  session that means one large image file, changing during the copy. The ESP
  isn't listed, as nothing mounts it.
- **It takes `/` and stays on one file system:** it holds the merged view, which
  isn't what the machine starts from.
- **MiniOS runs from RAM or without persistence:** changes are in no file on a
  disk, and nothing says so.

In every case `load` refuses. So the loss isn't a wrong restore. It is a backup
that looks good and can't be used by bko-holt.

**On the native install, no data is left out,** as far as the mocks show. The
files are all in the backup, and could be recovered by hand.

### What would break if we only taught it about dracut

We changed the recorded generator to `dracut` in both native dumps and planned
again. Both plans were accepted.

- **BIOS with GRUB:** the plan is ordinary Debian's. It should work.
- **UEFI:** the plan runs `grub-install --target=x86_64-efi
  --bootloader-id=debian`, then `update-grub`. **The restored system has neither
  tool, nor GRUB's UEFI modules.** The boot stage would stop after the files are
  restored. If the user had installed those packages, it would add an
  `EFI/debian` loader that the source didn't have.

So a one-line fix would replace a refusal before the restore with a failure
after it. The two parts must be done together.

Also to check on a real system: that plain `dracut --force --kver V`, which
`load` runs, writes to `/boot/initrd.img-V`. MiniOS's own hook names that file
explicitly.

## 3. Benefits and drawbacks

**Benefits of support**

- Real users: well over 100,000 downloads of one release.
- The native install would test two unusual cases: a Debian with `dracut-core` but
  not `dracut`, and a signed loader that no installed package owns.
- Finding the accidental acceptance was the most useful result, and we have it
  now without supporting MiniOS.

**Drawbacks of support**

- **Most users probably don't have the kind we could support** (inferred). MiniOS
  is made to run from a stick, and the native install is three weeks old in its
  present form. How many people use it is unknown.
- **Stick-style users don't need us much.** Their system is a few files. MiniOS
  documents its own backup: export a session, copy the modules and
  configuration, or copy the whole device while it is off.
- **One maintainer**, and fast change: the installer is still being repaired.
- **No upgrade between releases**, so every new major version is a new install
  with, perhaps, a new layout.
- **Weak proof of origin:** checksums, no signatures. We would pin one image.
- A native MiniOS user loses little by installing Debian 13 with Xfce, which we
  support.

## 4. Costs

All est. "Day" is a working day as in the other design documents.

| Piece | Refusal only | Native only | Both kinds |
|---|---|---|---|
| Code, unit tests, review | 0.5 d | 0.5 + 1.25 d | 0.5 + 1.25 + 3 d or more |
| Guest build script and guests | none | 0.75 d | 1.5 d |
| Restore tests, comparison, fixes | none | 0.5 d | 1.5 d |
| BackShot1 on a testbed | none | 0.5 d, optional | 1 d, optional |
| **Total** | **0.5 d** | **3 d, or 3.5 d** | **7.75 d, or 8.75 d** |
| Guests | 0 | 2 (UEFI, BIOS) | 4 or more |
| Farm disk, for each host | 0 | about 10 GiB, and 0.9 GB for the image | about 20 GiB |
| Farm time for each full round | 0 | about 30 min | about 1 h or more |
| Upkeep each year | almost none | 1 to 2 d | 4 d or more |

What the estimates rest on:

- **Native:** `kali.md` planned 1.75 d and `kde-neon.md` 1 to 1.5 d for systems
  that behave like their parent. MiniOS needs more: two boot changes. The upper
  mark is `nitrux.md`, about 5 d, for a system that is far from its parent.
  Kali's guest takes 4.0 GiB on each host, and needed 5 GiB of RAM disk and
  4 GiB of memory for a HoltTest. LMDE's HoltTest took about 6 minutes
  (`lmde.md`).
- **The loader change** has a model: `holt/src/load/peppermint.rs` (316 lines)
  handles a loader at the removable path only. AnduinOS's rule, "keep the
  restored signed loader, remake only grub.cfg", is the behaviour we would need.
- **Stick style:** `tinyhat.md` planned 4.75 d for one fixed layout. Its code is
  about 2,200 lines, Puppy's 1,900 and EasyOS's 2,700.

### Compared with the stick systems we do support

| | Tiny Hat | Puppy | EasyOS | MiniOS, stick style |
|---|---|---|---|---|
| Layouts to handle | One | One mode only (12) | One; some modes refused | Many: 5 file systems, own disk or a shared partition, several ways to write a stick |
| Where changes are kept | One data partition | One save directory | One working partition | 6 session types, some encrypted, several sessions side by side |
| Own identity to test for | `ID=tinyhat` | Its own state file | Its own state file | `ID=debian`, and a marker file |

Each of the three works because we could name one layout and refuse the rest.
MiniOS has no single main layout to name.

## 5. Approaches

| | A. Refuse both, clearly | B. Native only | C. Both kinds | D. Do nothing |
|---|---|---|---|---|
| What changes | `dump` refuses, and says why | A for the stick style; native restores | Everything restores | Nothing |
| Stops the "good backup, no restore" trap | yes | yes | yes | **no** |
| Cost | 0.5 d | 3 d | about 8 d | 0 |
| Upkeep | almost none | 1 to 2 d a year | 4 d a year or more | 0 |
| Needs an image | only to confirm the text (855 MB) | yes | yes | no |
| Main risk | Refuses a native user whose files could be saved | The installer changes again soon | Many layouts, few testers | A user finds out after losing the disk |

"Don't support it" is A or D. They aren't the same: with D, bko-holt goes on
accepting MiniOS.

### Recommendation: A

- **It fixes the real fault.** The user's rule is that silent data loss is the
  worst fault, and that a rare setup is refused with an explanation, not
  guessed at. Today's behaviour breaks both.
- **It takes nothing away.** `load` refuses these dumps already. A only says so
  in time, while the system still runs and another backup can be made.
- **B is possible, but early.** It isn't "ordinary Debian for free", the
  installer was repaired three times this month, and nobody has asked for it.
- **C isn't worth it.** It costs over half as much again as
  Tiny Hat did, for users who have simpler means.

### Steps, in order

1. **A general refusal** (High-effort Opus writer, separate review). `dump`
   refuses when no file system on a disk is mounted at `/`, except for the
   systems whose backup is their own partitions (`report::has_own_tree`).
   Suggested text: "`/` is a live system's (overlay), not a file system on a
   disk: this looks like a system started from a stick or an image file, which
   bko-holt can't restore."
   - We checked the rule against the 61 dumps in `holt/tests/corpus`. Only three
     have no `/`: Tiny Hat's one and Ubuntu Core's two. Both systems are exempt.
     For ZFS the rule must accept a dataset, as those have no device name.
   - Before the rule goes in, check systems that aren't among the 61, above all
     those with an overlay or image as `/`.
2. **A MiniOS refusal**, in `dump_with()` before `check_supported()`, beside Tiny
   Hat's. It tests for `/etc/minios-release` and has two texts:
   - stick style: "use MiniOS's own session export, or copy the whole device
     while MiniOS isn't running";
   - native: "MiniOS's own initramfs tool and boot loader aren't supported yet;
     back up your files another way".
3. **Unit tests:** both kinds refused; a real Debian 13 still accepted; every
   corpus plan unchanged.
4. **One line in `holt/README.md`** saying that MiniOS is refused, and why.
5. **Confirm on a real image,** if the user agrees to the download: read
   os-release and minios-release, and correct this document.
6. **Look again in mid-2027.** Go on to B if the installer has been stable for
   some months and someone wants it.

### If the user chooses B instead

Do steps 1 to 5 first, with the native text left out at the end. Then:

1. Record `dracut-core` and `minios-native-dracut`, and take the latter as
   dracut, with the image name given.
2. On UEFI, keep the restored signed loader and its small `grub.cfg` files, and
   remake only `/boot/grub/grub.cfg` with `grub-mkconfig`. Make the "MiniOS"
   boot entry only if the source had one.
3. Refuse the EXTLINUX variant, and any major version but 6.
4. Build two guests, run HoltTest and SticTest, then the gate in
   `docs/os-branches.md`, on a branch `os/minios`.

## 6. Decisions for the user

1. **A, B, C or D?** Recommended: A.
2. **The general refusal (step 1).** It touches every Linux dump. Recommended:
   yes, as a refusal. A warning is the milder choice, but is easy to miss.
3. **May we download one image to confirm the os-release text?** Not needed for
   step 1. Recommended for step 2.
   - Name: `minios-trixie-xfce-standard-amd64-6.0.5.iso`, 855,060,480 bytes
   - Source: `https://github.com/minios-linux/minios-live/releases/tag/v6.0.5`
   - Check: SHA-256
     `2758b1c735f8e101334fe557e8392078631b27e472ca0767e542db781ef4180a`, from
     the `.sha256` file beside it. There is no signature, so this proves a
     complete download, not who made it.
4. **Only for B:** a testbed run, and which testbed.

## 7. What we couldn't confirm

- The text of `/etc/os-release` on either kind of install.
- That `/etc/minios-release` is still there after a native install.
- That a native install starts with Secure Boot on.
- How many people use the native install, and the DistroWatch rank.
- What `bko-holt dump --disk` and the rescue stick's own backup do with a
  stick-style disk. Our code says they refuse, for want of an os-release.
- Whether other live systems with a parent's os-release behave as the mocks did.
  The code gives no reason why they wouldn't.

## Sources

All read on 2026-12-28.

- [L] `github.com/minios-linux/minios-live` at `6d514e7`; also
  `minios-live-config` at `884bbc2` and `minios-tools` at `bba08e0`.
- [I] `github.com/minios-linux/minios-installer` at `cd7d857` (3.11.0), above all
  `lib/native_deploy.py`, `lib/partition_planner.py` and
  `lib/package_preflight.py`; its package `minios-native-dracut` is made there
  too. Also `minios-dracut` at `700a785`, for the live initramfs.
- [D] MiniOS's documentation at `01da27a`: `MiniOS-Installer.md`,
  `System-Architecture.md`, `Persistence-Internals.md`, `Backing-Up-MiniOS.md`
  and `Verifying-Downloads.md`.
- [G] GitHub's release pages, release notes and figures for the project.
- [P] The package index of `deb.minios.dev`.
- BackOtter at `ecca605e5`: `holt/src/lib.rs`, `osrel.rs`, `mounts.rs`,
  `boot.rs`, `report.rs`, `load/commands.rs`, `load/peppermint.rs`; and in
  `docs/design/`: `tinyhat.md`, `puppy.md`, `easyos.md`, `peppermint.md`,
  `anduinos.md`, `kali.md`, `kde-neon.md`, `lmde.md`, `nitrux.md`.
