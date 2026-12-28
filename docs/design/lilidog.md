# Lilidog Linux in bko-holt

**The user decided on 2026-12-28 to support Lilidog, all four editions**, each
by its own ID, on branch `os/lilidog` cut from `origin/main`
(docs/os-branches.md). The user also approved the download of the four images.
"Status" says how far the work is. The sections after it are the study of the
same day that led to the decision; it recommended Lilidog alone.

## Status

| Gate step | State |
|---|---|
| Design document | This file |
| Images | Four, release 26.12.08, on Cinqcent in `/bkoscratch/rebuild-inputs/lilidog-26.12.08`. See "The images" |
| `bko-holt`'s rows, tests and scenario; review | Done 2026-12-28. Two review findings, both fixed. The full test suites of holt and mondo pass. See "The code" |
| Guest builder `testvm/make-lilidog.sh`; review | Done 2026-12-28. Its own test passes |
| Private guests (the rehearsal) | Done 2026-12-28. Five, on Cinqcent in `/bkoscratch/lilidog-wt/vms`. See "The guests" |
| HoltTest1 | PASS on all five, 2026-12-28, run `lili1` (`bko-holt` 0007c897ae9d) |
| Restore comparison | Done. Waits for the user's approval. See "HoltTest1" |
| BackShot1 on a laptop | Not started. Needs the user's word and a named laptop |
| Row in bs1-all.md, memory note | Not started |

### The images

They come from https://sourceforge.net/projects/lilidog/files/Releases/. There
is no signature. The MD5 sums are the ones in SourceForge's RSS feed for that
folder: they show that a download is intact, not who made the image. All four
downloads match them. The SHA-256 sums are our own, and `make-lilidog.sh` checks
them before each build.

| Image | Bytes | MD5 | SHA-256 |
|---|---|---|---|
| `Lilidog-Trixie-26.12.08-amd64.hybrid.iso` | 2174648320 | `5f1e9677d8aa8dba03d1b07ff143b544` | `c8a00c425f493a726182c98d5680b6f3671a43e09d493976b75655bf638b6d95` |
| `Beardog-Trixie-26.12.08-amd64.hybrid.iso` | 1884717056 | `1f6cc6ff574426cf8db83f22d521bc60` | `7686f021384734f577aa91c12fd136032868fa05977817f00db4211b97058ff5` |
| `Waydog-Trixie-26.12.08-amd64.hybrid.iso` | 1942355968 | `4c4934ac6565d72dc3582e3b3a3b80bb` | `1f90d92aa87f7ac53d545a873fbdc446b7dc7cd41b20f042fb8a5fc1c437edd3` |
| `Waydog-Trixie-Noctalia-26.12.08-amd64.hybrid.iso` | 1962934272 | `06e5e53177ff43cc2fcd9ae5b748b0ab` | `ae3c37961d6226bb0ea60a44257b433598036f863eb9b3044ec29e91d1b48c8f` |

Read from the images' own files, without starting them (2026-12-28):

- **os-release** is `/usr/lib/os-release`, with Debian's moved aside to
  `/usr/lib/os-release.debian` by `dpkg-divert`. So the build hook works,
  despite its wrong first line.

  | Edition | `ID` | `NAME` | `VERSION_ID` |
  |---|---|---|---|
  | Lilidog | `Lilidog` | `Lilidog GNU/Linux` | 13 |
  | Beardog | `Beardog` | `Beardog GNU/Linux` | 13 |
  | Waydog | `waydog` | `Waydog GNU/Linux` | 13 |
  | Waydog Noctalia | `waydog` | `Waydog Noctalia GNU/Linux` | 13 |

  All four say `ID_LIKE="debian"`. The two Waydogs can't be told apart by ID,
  so one row takes both.
- **Packages** (Lilidog): kernel 6.12.121-1, systemd 257.13-1~deb13u1,
  initramfs-tools 0.148.4, cryptsetup 2:2.7.5-2 with `cryptsetup-initramfs`,
  grub-common 2.12-9+deb13u4. Plymouth isn't there.
- **The installer** is Debian's: `/install/vmlinuz` and `/install/initrd.gz`,
  with live-installer 58, grub-installer 1.212, partman-auto-lvm 103 and
  partman-auto-crypto 38.
- **The image's own package pool** has what the installer adds: grub-efi-amd64
  and its signed GRUB, shim-signed 16.1, lvm2, cryptsetup and mdadm. It has no
  openssh-server.
- **An installed system has the image's own package versions.** The images lack
  `apt-mirror-setup`, so the installer's own upgrade step sees only the image.
  Debian's mirrors are set up at the very end.

### The code

- **Rows** `Lilidog 13`, `Beardog 13` and `Waydog 13` in `holt/src/osrel.rs`.
  `is_lilidog()` takes the three IDs in upper or lower case, in case the author
  corrects them.
- **GRUB's directory:** a source that says which edition it is keeps its own.
  EFI/debian and the other editions' directories count as other systems'. This
  rests on the directory being NAME's first word, which all five guests confirm.
- **A Lilidog that says `ID=debian`** is treated as before. If it was started
  through another system's boot entry, `load` can't tell which directory is its
  own.
- **The two Waydogs** share the ID `waydog` and the directory EFI/waydog. On one machine `bko-holt` can't tell them apart there.
- **`bko-mondo`** refuses all of them, and says that `bko-holt` can restore them.
- No other system's restore plan changes: the golden plans pass unchanged.

### The guests

Built by `testvm/make-lilidog.sh` with Debian's installer: guided encrypted LVM,
UEFI, no Secure Boot. An install takes 6 to 11 minutes and 5 to 6 GB on disk.
`lilidog-debian` is a Lilidog whose os-release was turned back to Debian's, as
older installs' may be. All five are alike but for their names:

- **Identity:** the installed system says what the image says.
- **Disk:** a 976 MiB ESP, an ext4 `/boot` of its own, then LUKS2 with LVM on it
  (ext4 root, and swap). crypttab's options are `luks,discard,x-initrd.attach`.
- **ESP:** `EFI/lilidog`, `EFI/beardog` or `EFI/waydog` (both Waydogs), each with
  `grubx64.efi` only. `EFI/BOOT/BOOTX64.EFI` is there too. No `EFI/debian`.
- **Shim isn't used.** `shim-signed` is installed, but `grub-efi-amd64-signed`
  isn't, because the image leaves out recommended packages. The boot entry
  starts GRUB directly. So a default install shouldn't start with Secure Boot
  on (not tried). A BackShot1 laptop needs it off.

### HoltTest1

Each guest was backed up, restored to a blank disk and started from it, by its
own boot entry. The comparison is the same for all five:

| Compared | Result |
|---|---|
| Files (about 168,550 paths in Lilidog) | 0 unexplained differences; 337 that the boot stage makes |
| `bko-holt`'s dumps before and after (838 to 841 fields) | 0 differences; 15 fields ignored by rule |

The 337: `bko-holt`'s own log and its folder (2), the rebuilt initramfs (1), and
the times of boot files (328) and their folders (6), as GRUB and the initramfs
are installed again.

## The study in short

- **What it is:** Debian 13 (trixie) with an Openbox desktop. One person makes
  it. Debian's own installer installs it.
- **Today:** `bko-holt` refuses the current release, because its os-release
  says `ID="Lilidog"`, with a capital L. It accepts older installs as Debian
  12 or 13, when their os-release says `debian`. No Lilidog has been tested.
- **What a restore needs:** from reading the code, nothing new. Debian 13's
  path should do it. Only a test can show that.
- **Recommendation:** support Lilidog alone, at low priority and low cost: one
  row, one scenario, one private test guest and one BackShot1 run. Don't add a
  permanent farm guest. Until then, leave it refused.
- **If the user wants fewer distributions to look after,** "don't support it"
  is a sound answer too: few people use it, and it would teach us little.

## 1. Facts

All pages and repositories were read on 2026-12-28. "Source" means the build
source, https://github.com/sleekmason/Lilidog-Trixie at commit `b3c4fffa6`
(2026-12-27). Paths are in that repository. `SKEL` stands for
`config/includes.chroot_after_packages`.

What the build source says was not checked against a published image, except
where "The images" says so. Facts that only an install can show are under "Not
confirmed".

### The project

| Fact | Where it comes from |
|---|---|
| Base: Debian 13 trixie, from Debian's own archive (main, contrib, non-free, non-free-firmware), with trixie-updates and trixie-security | `auto/config`; `config/includes.installer/sources.list` |
| Built with Debian's live-build (`lb build`) | README; `auto/config` |
| Four editions, amd64 only: Lilidog (Openbox, X11), Beardog (minimal), Waydog (Wayland, labwc) and Waydog Noctalia | README; [SourceForge files](https://sourceforge.net/projects/lilidog/files/Releases/) |
| Earlier i386 editions exist as source, but no i386 image is offered now | GitHub `Lilidog-i386`; SourceForge files |
| Release model: follows Debian stable. The version is the build date (26.12.08). The source has close to 20 build-date commits in 2026 | README; `git log` |
| Latest release: 26.12.08, 2026-12-08. The one before, 26.11.25, was based on Debian 13.8 | SourceForge files and [updates thread](https://sourceforge.net/p/lilidog/discussion/updates/) |
| An installed system is updated with `apt`, from Debian. The project has no apt repository of its own that the source sets up | README; `sources.list` |
| One maintainer, "sleekmason": all 486 commits in this repository, all 1,360 in the older one | GitHub contributors |
| Active since December 2020; commits in every month from September 2025 to December 2026 | GitHub |
| 400 downloads in the week, over 50,000 in all, 14 reviews. By edition: Lilidog 185, Waydog Noctalia 92, Waydog 82, Beardog 19 | SourceForge |
| GitHub: 4 stars for the Trixie source, 41 for the older one | GitHub |

### os-release

The current text is `SKEL/usr/share/lilidog/os-release`:

```
PRETTY_NAME="Lilidog GNU/Linux (trixie)"
NAME="Lilidog GNU/Linux"
VERSION_ID="13"
VERSION="13 (trixie)"
VERSION_CODENAME="trixie"
ID="Lilidog"
ID_LIKE="debian"
```

- **The capital letter breaks the standard.** os-release(5) says that `ID` is a
  lower-case string. The author may correct it one day.
- **Each edition has its own ID:** `Lilidog`, `Beardog`, and `waydog` in lower
  case for both Waydogs. All say `VERSION_ID="13"`.
- **How it is put there changed on 2026-10-26** (commit `89726933e`). Since
  then a build hook moves Debian's `/usr/lib/os-release` aside with
  `dpkg-divert`, so a Debian update can't put Debian's text back.
  26.11.25 is the first release after that change that the updates thread
  names.
- **Before that,** the image had the same text as a plain file,
  `/etc/os-release`. Debian's `base-files` package ships that path too, as a
  link. So an update of `base-files` should have turned the system's name back
  to Debian 13. This follows from how dpkg works; it wasn't seen on a system.
- **The older release on Debian 12** says `ID=debian`, `VERSION_ID="12"`, and
  only its name is Lilidog (`Lilidog-Bookworm`,
  `SKEL/usr/lib/os-release`).
- `/etc/lsb-release` says `DISTRIB_ID=Lilidog`.

So one distribution has at least two identities:

| Install | `ID` | `VERSION_ID` |
|---|---|---|
| Lilidog on Debian 12 | `debian` | 12 |
| Lilidog on Debian 13, image before 26.10.26, `base-files` never updated | `Lilidog` | 13 |
| The same, `base-files` updated since (expected, not seen) | `debian` | 13 |
| Lilidog on Debian 13, image with the new hook | `Lilidog` | 13 |

### Installer and layout

- **Installer:** Debian's, started from the image's boot menu, not from the
  live desktop (`--debian-installer 'live'` in `auto/config`). It copies the
  live system to the disk. The author removed Calamares on 2025-10-17 (commit
  `703d9dbe9`). A [FOSS Force review](https://fossforce.com/2026/02/hands-on-with-lilidog-linux-26-02-06-the-new-debian-based-openbox-distro/)
  of 2026-02-12 also found Debian's installer. Some pages still name Calamares;
  they are out of date.
- **Lilidog doesn't change the partitioning.** Its answers file
  (`config/includes.installer/preseed.cfg`) sets only the mirror, archive
  areas, user groups, the clock and "no root login". So every layout that
  Debian's installer offers is possible.
- **Early Trixie images had Calamares** (2025-09 to 2025-10-17): ext4 by
  default, no swap by default, a 300 MiB ESP and LUKS2.

What that means for the disk:

| Topic | Lilidog, as Debian's installer does it |
|---|---|
| File systems | ext4 by default; btrfs, XFS and others by choice |
| btrfs | One subvolume, `@rootfs`. No snapshots are set up |
| LVM and LUKS | Optional: guided LVM, guided encrypted LVM, or by hand. The image has `cryptsetup-initramfs`; LVM tools are not in its list, so the installer must add them |
| Swap | A partition by default. A menu tool, `zram-zswap-toggle`, can add zram swap or zswap through a systemd service |
| ESP | `/boot/efi`, FAT32 |
| Timeshift | Added to the package list on 2026-12-17, so not in 26.12.08. Its btrfs mode expects a subvolume `@`, which Debian's installer doesn't make |

### Booting

| Topic | Finding | Where it comes from |
|---|---|---|
| Boot loader | Debian's GRUB, 2.12-9+deb13u4 | packages.debian.org |
| Directory on the ESP | **`EFI/lilidog`**, not `EFI/debian`. grub-install names it after the first word of `NAME` in os-release, in lower case | GRUB's `debian/default/grub` and `postinst.in`, on salsa.debian.org |
| Secure Boot | Not with a default install: the signed GRUB isn't installed (see "The guests"). The study expected it to work, as Debian's installer adds `shim-signed` on amd64 | `grub-installer` source |
| The signed GRUB's menu | It should be found. The signed GRUB is built for `EFI/debian`, but Debian's patch `add-fw_path-variable-to-detect-config-file-on-efi` makes it look first in the directory it started from | GRUB 2.12-9+deb13u4 `debian/patches` |
| BIOS | Supported too, with `grub-pc` | `grub-installer` source |
| Initramfs | initramfs-tools (`update-initramfs` in the author's `swapid` script) | `SKEL/usr/local/bin/swapid` |
| Init | systemd | `config/package-lists/live.list.chroot` |
| Kernel | Debian's 6.12 series. Menu tools can add the backports kernel or the Liquorix kernel | `SKEL/usr/local/bin/*-kernel-installer` |
| Packages | apt and dpkg; `nala` is installed too | `config/package-lists/my.list.chroot` |

### Unusual points

- **Recommended packages are left out** (`--apt-recommends 'false'`). A tool
  that a Debian desktop always has may be missing.
- **The welcome script offers to remove cryptsetup** (`ld-entry`, "Remove
  Cryptsetup and related packages?"). Someone with an encrypted disk who says
  yes breaks their own boot. A restore can't fix that.
- **The os-release hook's first line is wrong:** `/#!/bin/sh`. The shell most
  ignores it and carries on: the 26.12.08 images have the new os-release.
- **`lilidog.org` is no longer the project's site.** It is a dog-care blog now.
  The Debian 12 edition's os-release and an older README still link to it.

### Not confirmed

1. (Settled: an installed system's os-release is the image's. See "The guests".)
2. (Settled: `EFI/<edition>`; shim isn't used.)
3. (Settled: "The guests" has the layout, with a separate `/boot`.)
4. Whether `base-files` updates really renamed older installs.
5. The DistroWatch rank. The site refused our request (HTTP 403).
6. Who made the image. SourceForge gives an MD5 sum (see "The images"), but
   the project publishes no checksum file and no signature.
7. (Settled: about 4.7 GB used on Lilidog's root.)

## 2. What `bko-holt` does with it today

### The current release is refused

`check_supported()` in `holt/src/osrel.rs` calls `supported()`, which compares
`ID` exactly, capitals included. No row says `Lilidog`. `ID_LIKE=debian` is
ignored on purpose. So `dump` stops with:

```
this is Lilidog GNU/Linux (trixie) (ID=Lilidog, VERSION_ID=13), and bko-holt dump supports only ... for now
```

`load` makes the same check on the layout file (`holt/src/load/layout.rs`), so
a dump can't get round it. This refusal is safe and clear.

### Older installs are accepted as Debian

An install whose os-release says `debian` 12 or 13 passes as Debian. That is
the same situation as antiX and VitruvianOS, but nobody tested it for Lilidog.
Reading the code, the acceptance looks right:

- The packages, kernel, initramfs tool and GRUB are Debian's own.
- `load` takes the GRUB directory from the firmware's boot entry, or from the
  ESP. It would keep `EFI/lilidog`.

### What would break if we only added a row?

Reading the code found no step that must be written for Lilidog. It found
three small things to get right:

1. **Capital letters.** `DEBIAN_GRUB_IDS` in `holt/src/load/commands.rs` also
   compares exactly. If Lilidog isn't in it, `load` runs `grub-mkconfig`
   instead of `update-grub`, which does the same job. A row should accept both
   `Lilidog` and `lilidog`, in case the author corrects it.
2. **Older installs beside a new row.** `load` treats every supported ID as the
   name of an ESP directory that belongs to that system
   (`installers_efi_dir()`). With a `Lilidog` row, a Lilidog that says
   `ID=debian` and has both `EFI/lilidog` and `EFI/debian` would see its own
   `EFI/lilidog` taken for another system's. GRUB would then go to
   `EFI/debian`. Aurora already has an exception to this rule, and MX and antiX
   are kept off the list for the same reason. Lilidog needs the same exception
   and a test.
3. **The kernel and swap extras.** Liquorix and backports kernels, and zram,
   are things Debian users have as well. They need no Lilidog code.

Nothing here should change what a restore writes for any other system.

## 3. Benefits and drawbacks

### Benefits

- **Coverage of one more popular name,** which is the user's aim.
- **A clear answer for its users.** Today a new install is refused and an old
  one is accepted, for reasons a user can't see.
- **A useful check of Debian's installer.** Our Debian 13 guests are server
  installs, and `debian13` starts by BIOS. A Lilidog guest would test a desktop
  installed by Debian's installer under UEFI, with shim, in a directory that
  isn't `EFI/debian`.
- **The ID in capitals** tests a case that no supported system has now.

### Drawbacks

- **Few users.** About 400 downloads a week for four editions, and 185 for
  Lilidog itself.
- **Little new to learn.** The boot chain is Debian 13's, already tested many
  times over (`debian13`, Sparky, LMDE 7).
- **One maintainer.** A reader's comment on the review says that the project
  paused for a time in 2025 for health reasons (not confirmed).
- **Weak release security.** There is no signature. Some menu installers fetch
  a package from GitHub and install it as root with no check, and the Liquorix
  one runs a downloaded script as root. The old domain has changed hands.
- **The identity is unstable.** os-release has changed several times since
  2023, and it may change again.
- **More of the same.** Beardog and Waydog would be the next request, each
  with its own ID.

## 4. Costs

The figures come from comparable systems in this repository:

- LMDE 7 (`lmde.md`): Debian 13 underneath, needs one row.
- SparkyLinux 8 (`sparky.md`): Debian 13 underneath, own ID and own ESP
  directory.
- VitruvianOS (`vitruvian.md`) and Linux Lite (`linuxlite.md`): accepted as
  their parent.

| Item | Comparable | Estimate for Lilidog |
|---|---|---|
| `bko-holt` code | LMDE 7: about 100 lines for the row and GRUB rule, tests included | 50 to 100 lines |
| Scenario | antiX 296 lines, Linux Lite 441, LMDE 7 503, Sparky 578 | About 300 lines |
| Install script for tests | LMDE 7: 1,003 lines, plus 606 to rehearse it. These replay a graphical installer | 100 to 300 lines. Debian's installer takes an answers file, and `testvm/make-debian.sh` already drives it |
| Private guest | LMDE 7: 9.0 GiB; `make-lmde.sh` 313 lines | 6 to 9 GiB on one host |
| Image to keep | Sparky: 2.1 GB | 2.2 GB |
| One HoltTest1 run | `debian13` 163 s; Sparky 555 and 581 s with a peak of 9.5 GiB of RAM disk | 5 to 10 minutes, `--reserve 11 4` |
| BackShot1 run | LMDE 7: install 9 minutes, backup under 7, restore 8 | About the same, plus the boots |
| Calendar time | LMDE 7: from first script to BackShot1 PASS in two days, 2026-12-26 to 27 | One to two days, if a laptop is free |
| If it became a farm guest | `estimates.tsv`: Sparky 581 s for each HoltTest and 839 s for each guest refresh | About 24 minutes for each full round |

**Yearly upkeep** without a farm guest: check os-release once a year, and add a
row when Lilidog moves to Debian 14. With a farm guest, add the refreshes and
the test rounds above.

## 5. Approaches

| | Approach | For | Against |
|---|---|---|---|
| A | **Don't support it.** Keep the refusal; note in the README that older installs pass as Debian | Costs nothing. The refusal is safe | New installs stay refused. Older ones stay accepted but untested |
| B | **A row only** | About 100 lines | Claims support that nobody tested. Fails the gate in `docs/os-branches.md` |
| C | **A row, a scenario, one private guest and one BackShot1 run** | Meets the gate. No permanent farm cost | One to two days, one download, one laptop run. Later faults are found only when we test again |
| D | **C, plus a registered farm guest** | Every full round tests it | About 24 more minutes a round and 6 to 9 GiB, to repeat what Debian and Sparky already test |
| E | **Treat the ID as Debian's** (an alias) | Smallest code; covers all four editions | Hides from the user what was tested. Goes against the rule of listing each system by its own ID |

### Recommendation: C, for Lilidog alone, at low priority

- It is cheap, because the installer, the packages and the boot chain are
  Debian's.
- It meets the gate, so "supported" means the same as for other systems.
- It settles whether accepting older installs as Debian is right.
- It leaves out the permanent farm guest, whose cost would come back in every
  round while teaching us nothing new.
- It should wait behind systems that bring a new boot chain, package format or
  file system, because those find more bugs.

If the user would rather keep the list short, choose A. B and E are the two to
avoid.

### Steps, in order

1. The user approves the download. Fetch the image on a build host. Record its
   size and SHA-256, and compare the sum with SourceForge's.
2. Read the image without starting it: os-release, the installer's answers,
   the package list and the kernel. **Stop and report if `ID` isn't
   `Lilidog`.** If it says `debian`, no row is needed, only the test.
3. Cut `os/lilidog` from `origin/main`, by `docs/os-branches.md`.
4. Build the private guest with Debian's installer and an answers file: UEFI,
   shim, guided encrypted LVM, ext4. This is the rehearsal. It settles points
   1 to 4 and 7 of "Not confirmed".
5. Write the row (either spelling), the entry in `DEBIAN_GRUB_IDS`, the ESP
   exception, the unit tests and the scenario. Have the change reviewed.
6. Run HoltTest1 twice: on the guest as installed, and on a copy whose
   os-release says `debian`, as older installs do.
7. Show the user the fsmeta/judge comparison for approval.
8. Run BackShot1 on the laptop the user names. One person can install it by
   hand from a USB stick, which saves writing an install script for the laptop.
9. Add the row to `docs/design/bs1-all.md` and a memory note, then report
   "ready to merge".

## 6. Decisions for the user

Answered on 2026-12-28: 1 yes; 2 yes; 3 yes for the farm, as an answer to 2 that
named the missing signature, and not asked yet for a laptop; 4 all of them. Open:
5 and 6.

1. **Support Lilidog or not?** Recommended: yes, by approach C, at low
   priority.
2. **May we download the image?**
   - Name: `Lilidog-Trixie-26.12.08-amd64.hybrid.iso`, 2.2 GB, dated
     2026-12-08. Check for a newer one first.
   - Official source:
     https://sourceforge.net/projects/lilidog/files/Releases/
   - Check: only the checksum that SourceForge shows beside the file. There is
     no signature. The sum shows that the download is intact, not who made it.
3. **Is an unsigned image from one maintainer acceptable** on the farm and on a
   test laptop?
4. **Only Lilidog, or Beardog and Waydog too?** Recommended: Lilidog only. The
   two Waydogs together are downloaded about as often as Lilidog, so Waydog
   would be the next choice. Each needs its own row and at least its own
   HoltTest1.
5. **Which laptop for BackShot1, and encrypted or not?** Recommended: encrypted
   LVM, as it tests more.
6. **Should we ask the author to put `ID` in lower case?** It would help other
   tools as well. Nothing has been sent.
