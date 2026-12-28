# Vendefoul Wolf: should bko-holt support it?

2026-12-28. A study only: no code was written, no image was downloaded and
nothing ran on a test machine. The user hasn't decided whether to support
Vendefoul Wolf.

## In short

**Recommendation: don't support it now. Leave bko-holt refusing it, and look
again if one of the conditions in "When to look again" is met.**

- It is Devuan 6 with OpenRC, an own kernel, and the XLibre display server.
- For the two editions whose os-release text we have, it does **not** keep
  Devuan's name. bko-holt refuses both today. The refusal is correct, because
  nobody has tested a restore.
- Those two editions disagree with each other: one says `ID=vendefoul`,
  `VERSION_ID=6`, the other `ID=Vendefoul`, `VERSION_ID=Excalibur`. bko-holt
  goes by those two fields, so there is no stable name to put in `SUPPORTED`.
- The main edition is called "Excalibur" (Devuan 6), but since November 2026 it
  carries the core packages of Devuan 7, which is still in testing.
- Testing it would teach us little. Our `devuan6` guest already runs OpenRC, and
  Peppermint's Devuan edition has passed on real hardware.
- If the user wants it anyway, the best form is approach D below: one edition,
  through the full gate. Expect two to four days.

## How sure each fact is

- **Project**: the project's own site, wiki, download page or screenshots.
- **Index**: DistroScope (https://www.distroscope.com), a third party that
  unpacks each ISO and publishes what it finds. Its SHA-256 for the newest ISO
  is the same as the project's.
- **Source**: read in the source code or package index of Devuan.
- **Repo**: read in this repository.
- **Inferred**: a conclusion, not seen on a Vendefoul Wolf system.

All pages were read on 2026-12-28. DistroWatch refuses automated reading, so its
figures come from search-result extracts, not from the page.

## 1. Facts

### Project and releases

| Fact | Value | How sure |
|---|---|---|
| Base | Devuan 6 "excalibur" (Debian 13 without systemd) | Project |
| Origin | Spain. Announced on 2023-08-25 as "just a customization of Devuan 5" by one person | Project, on Devuan's forum |
| Stable editions, "Excalibur" | SonicDE (a KDE fork), Trinity, Xfce, LXQt, Katana, Budgie, IceWM, Bspwm, Cinnamon. All amd64, all OpenRC and XLibre | Project |
| Testing editions, "Viriato" | Mate, Xfce, Enlightenment, LXQt, Trinity, SonicDE, IceWM. Based on Devuan 7 | Project |
| Old edition | "Vendefoul 23", on Devuan 5, also 32-bit | Project |
| Release model | Images dated by day, each edition at its own time. No release numbers and no stated end of support | Project, Index |
| Newest stable images | SonicDE 2026-12-21, Bspwm 2026-05-31, Katana 2026-05-21, Xfce and Cinnamon 2026-02-25, the rest January 2026 | Project |
| Image size | 1.9 to 5.4 GB. Installed: about 5 to 13 GB, and Trinity about 16 GB | Project, Index |

### The os-release text

This decides what bko-holt does. DistroScope publishes four fields from each
image. It has all four for only two images:

| Image | `ID` | `VERSION_ID` | Codename | Name |
|---|---|---|---|---|
| Bspwm 2026-05-31 | `vendefoul` | `6` | `excalibur` | `VendefoulWolf Bspwm GNU/Linux` |
| SonicDE 2026-12-21 | `Vendefoul` | `Excalibur` | `excalibur` | `Vendefoul SonicDE Exc` |
| The other eight releases it lists | **not recorded** | **not recorded** | `excalibur` | not recorded |

- The `os-release(5)` standard asks for lower case in both `ID` and
  `VERSION_ID`. SonicDE's text breaks that.
- **Not confirmed:** `ID_LIKE`, and every field of the other editions. Those may
  still say `ID=devuan`.
- **Risk of change (inferred).** Devuan's `base-files` package owns the
  os-release file. No package in the image lists looks like a replacement for
  it. If the project edits the file by hand, an update of `base-files` could put
  Devuan's text back. Peppermint has the same risk (docs/design/peppermint.md).

### "Excalibur" that is partly Devuan 7

DistroScope's package lists, compared with Devuan's package indexes:

| Package | Devuan 6 | Devuan 7 (testing) | Bspwm, May | SonicDE, December |
|---|---|---|---|---|
| base-files | 13.8 | 14.2 | 13.8 | **14.2** |
| GRUB | 2.12 | 2.14 | 2.12 | **2.14** |
| initramfs-tools | 0.148 | 0.151 | 0.148 | **0.151** |
| OpenRC | 0.56 | 0.64 | 0.56 | **0.63** |
| Python | 3.13 | 3.14 | 3.13 | **3.14** |

So the SonicDE images of November and December are built mostly from Devuan
testing or unstable. The ones from January to May are Devuan 6. The name on the
image doesn't tell a user which they have. Their package sources seem to
name Devuan 6 only (Index).

### Installation and layout

There are three installers, depending on the edition and its date.

| | Calamares 3.3.14 | Lupinus | Refracta 9.7.0 |
|---|---|---|---|
| Where | The images of January and February, and SonicDE's of March | Bspwm, SonicDE, and Katana's package list | Beside Lupinus, by a button in it |
| Made by | Upstream | The project, on Refracta's engine | Devuan's community |
| Default root | ext4 | ext4 in the project's screenshot | The person picks ext2, 3 or 4 |
| LUKS | Offered | No: the wiki sends the user to Refracta | Yes |
| Btrfs, subvolumes, LVM, ZFS | Not confirmed | None described | Not made by the installer |
| Swap | Not confirmed | An optional partition | A 256 MiB `/swapfile`, or an existing partition |

The version of Lupinus went from 2.0.4 in May to 4.0.2 in December. No source
code was found for it, so its exact partitions are **not confirmed**.

What Refracta does (Source, `refractainstaller-yad`, branch `suites/unstable`):

- It copies the running live system with `rsync -avX`.
- `/etc/fstab`: UUIDs, `defaults,noatime`; the EFI partition at `/boot/efi`
  with `umask=0077`.
- An encrypted root with `/boot` inside is LUKS1, and it sets
  `GRUB_ENABLE_CRYPTODISK=y`. With a separate `/boot`, it is
  cryptsetup's default, LUKS2.
- `/etc/crypttab`: `root_fs UUID=… none luks`. There is no key file, so
  a LUKS1 system asks for the passphrase twice.
- GRUB: plain `grub-install`, then `update-grub`.

**An encrypted install may not start (inferred).** The initramfs needs the
package `cryptsetup-initramfs` to open the root. Only Trinity's list has
it. Refracta doesn't install it. Peppermint had the same fault, and there the
encrypted install did not start until we added the package.

### Boot and system

| Item | Value | How sure |
|---|---|---|
| Boot loader | GRUB, for BIOS and UEFI | Index |
| EFI directory | Probably `EFI/vendefoul` (SonicDE) or `EFI/vendefoulwolf` (Bspwm): `grub-install` uses the first word of the system's name | Inferred, from Debian's default settings |
| Secure Boot | The images have shim and Debian's signed GRUB. But the project's kernel is its own build, and no signing key for it was found. So the installed system probably doesn't start with Secure Boot on | Index for the packages; the rest inferred |
| Initramfs | initramfs-tools | Index |
| Init | OpenRC on top of sysvinit's PID 1 (`sysvinit-core` and `openrc`), with eudev and elogind. A tool changes the init system afterwards | Index, Project |
| Packages | apt and dpkg; an own repository; Flatpak and AppImage tools | Project, Index |
| Kernel | An own build (`7.4.0-vendefoul`) in SonicDE; Debian's 6.12 in Xfce, Cinnamon, Katana, LXQt and IceWM. A tool, Aconita, swaps kernels | Index, Project |
| Snapshots | Timeshift is in Katana's list and March's SonicDE only | Index |

An older review says SysVinit, and DistroWatch's description says SysV or
runit. The current images are OpenRC.

### Trust

- **No public source.** The site links to https://github.com/vendefoul, an
  account made in July 2026 with no repositories. No other source
  repository was found.
- **No signatures.** The project publishes SHA-256 sums, but no signature was
  found. The sums are on the same site as the images, or on the project's page.
- **Fixed passwords** for the live system are published: `12` for the user,
  `1234` for root. Whether any stay after an install is not confirmed.
- **A lookalike site.** The project's X account warned about a `.com` domain
  that isn't its own. Only `vendefoul-wolf-linux.sourceforge.io` is official.
- It ships a tool that resets Windows passwords.

## 2. What bko-holt does with it today

`check_supported()` in `holt/src/osrel.rs` matches `ID` exactly, with upper and
lower case, and then the part of `VERSION_ID` before the first dot. It never
uses `ID_LIKE`. `load` makes the same check on the backup's description
(`holt/src/load/layout.rs`).

| The system says | Today |
|---|---|
| `ID=vendefoul`, `VERSION_ID=6` (Bspwm) | **Refused**, by its name |
| `ID=Vendefoul`, `VERSION_ID=Excalibur` (SonicDE) | **Refused**, by its name |
| `ID=devuan`, `VERSION_ID=6` (possible in the other editions, or after an update) | **Accepted as Devuan 6** |
| `ID=devuan`, `VERSION_ID=7` (possible after an update of SonicDE) | **Refused**: there is no Devuan 7 row |

A refusal is safe: `dump` stops before anything is backed up.

**If it is accepted as Devuan 6, is that right?** For a plain ext4 install of
an edition that really is Devuan 6, probably yes, but nobody has tested it.

### Compared with Devuan

| Part | Devuan 6, tested | Vendefoul Wolf | What it means for a restore |
|---|---|---|---|
| Init | The guest runs OpenRC; the laptop ran sysvinit | OpenRC on sysvinit | Covered |
| Initramfs | initramfs-tools | Same | Covered |
| Package list | dpkg | dpkg. With an unknown `ID`, bko-holt falls back to dpkg first | Covered |
| `grub.cfg` | Made by `grub-mkconfig` | Same: neither name is in `DEBIAN_GRUB_IDS` | Covered |
| EFI directory | The guest is BIOS. The unit tests cover `EFI/debian` and `EFI/devuan` | Its own | Mostly covered: load uses the firmware entry, or the only directory there. With several systems on one EFI partition and no entry, `EFI/vendefoulwolf` matches neither the ID nor a known name, so load could choose wrongly |
| Kernel | Debian's | Often its own | It is restored as files and `update-initramfs` runs on it. Not tested |
| Encrypted root | LUKS2 with LVM | LUKS1 or LUKS2 by Refracta | The general LUKS code covers both forms. Not tested here |
| Swap file | Not in our tests of Devuan | Refracta's default | Covered elsewhere, for example Mint 27 |
| Versions | Devuan 6 | Devuan 7's in SonicDE | Close to Debian 14, which is supported. Not tested without systemd |

No part was found that needs a new kind of restore step.

Our Devuan tests are the farm guest `devuan6` (BIOS, ext3 root, OpenRC) and a
BackShot1 PASS on the Thinkpad on 2026-11-18 (UEFI, LUKS2, LVM, btrfs,
sysvinit). Peppermint's Devuan edition passed on the A100 on 2026-12-13 (UEFI,
LUKS1, runit).

## 3. Benefits and drawbacks

**Benefits**

- *Some users.* About 830 downloads a week from SourceForge. DistroWatch
  ranks it about 96th, with about 142 page views a day. Page views aren't users.
- *It is active:* images on 21 and 25 December 2026.
- *Small new knowledge:* OpenRC on UEFI in the Devuan family, Refracta's layout,
  and an own kernel on Devuan.
- *An early look at Devuan 7.* But a Devuan 7 guest would give that from a
  signed source, and would help every system based on it.

**Drawbacks**

- *No stable identity.* Two images, two spellings of the name, two version
  styles. Each new image could break a row, or need another.
- *Moving parts.* In 2026 the main edition changed its installer, kernel series
  and, in effect, its base. A test of one image says little about the next.
- *Installing is unreliable.* ZDNET's reviewer couldn't install the SonicDE
  edition (June 2026). A SourceForge reviewer calls it "a hit & miss affair".
  A failure in our tests could be the installer's, not ours.
- *Trust.* No source, no signatures, and apparently one main developer.
- *A claim we can't keep.* "Supported" would cover nine desktops, three
  installers and two bases, of which we would have tested one of each.

## 4. Costs

No work on Vendefoul Wolf has been done, so these are estimates from comparable
systems.

| Piece | What it took elsewhere | Estimate here |
|---|---|---|
| Code in `holt/src` | Peppermint: 1,041 lines in the main commit, of which 224 were a module for its unusual boot loader and 578 a scenario. antiX: a 296-line scenario | 350 to 500 lines, mostly tests. No module expected |
| Installer replay and QEMU rehearsal | antiX: 916 lines. Obarun: 1,392. Peppermint: 1,733 | 900 to 1,400 lines. Lupinus must be read first |
| Guest builder | Peppermint: 233 lines | about 250 lines |
| Whole gate, elapsed | Peppermint: 3 days (2026-12-11 to 13). Obarun: 2 days with its merge (2026-12-15 and 16) | 2 to 4 days |
| Image kept on a host | | 1.9 GB (Xfce) or 5.4 GB (SonicDE) |
| Guest on disk | Obarun: 5.1 GiB. `devuan6`: 1.9 GiB | about 5 GiB (Xfce), 10 or more (SonicDE) |
| RAM disk for HoltTest | Peppermint peaked at 8.3 GiB for 4.7 GiB of files | about 10 GiB (Xfce), so Chopin or Cinqcent only. SonicDE is likely to need twice that |
| Test time per full round | `devuan6`, a small guest: about 5 guest-minutes for SticTest, 3 for HoltTest and 2 for the update (`testvm/test2/estimates.tsv`). The Voyager study puts one permanent desktop guest at 26 to 37 in all | about 25 to 40 guest-minutes |
| BackShot1 | Peppermint: 4.5 minutes to install, then the backup and restore | about an hour with a testbed. A person must type if the root is encrypted |

**Yearly upkeep**

- *Refusing it:* none, apart from an occasional look.
- *A row and a guest:* four to eight image checks a year at the present pace,
  the guest's updates, and repairs when the name, installer or base changes. A
  guess: three to six days of session time. Devuan 7 would need the work again.

## 5. Approaches

| | A. Don't support it | B. Treat it as Devuan 6 | C. A row only | D. One edition, full gate |
|---|---|---|---|---|
| What changes | Nothing | New code maps its names to Devuan | One or two rows in `SUPPORTED` | A row, a guest, HoltTest and BackShot1 |
| Bspwm (`vendefoul`, `6`) | Refused | Accepted, untested | Accepted, untested | Accepted if it is the tested base |
| SonicDE (`Vendefoul`, `Excalibur`) | Refused | Accepted as Devuan 6, which is **wrong** | Needs its own row; the version says nothing about the base | Refused, or a second round of work |
| Risk to a user's data | None: it stops at the start | A restore that was never tested | The same | Low, for what was tested |
| Cost | None | Small | Small | 2 to 4 days, then upkeep |
| Follows docs/os-branches.md | Yes | No | No: it skips the gate | Yes |

B breaks a rule of the project: a system is accepted by its own name, never by
its parent's. C claims a support that nobody tested.

### Recommendation: A

1. **The name can't be relied on.** bko-holt's check is only as good as the
   os-release text, and this project's text changes between images.
2. **The version can't be relied on either.** "Excalibur" means Devuan 6 in one
   image and mostly Devuan 7 in another.
3. **Little to learn.** OpenRC, Devuan 6, runit and LUKS1 are already tested.
4. **The refusal is honest.** It comes before the backup, and names the system.
5. **Better use of the time.** Work on Devuan 7 would help every system
   built on it, and it has signed sources.

**What we can tell users now:** "BackOtter doesn't support Vendefoul Wolf. It
supports Devuan 6, which Vendefoul Wolf is based on." Don't advise anyone to
edit os-release to get past the check.

### When to look again

- The project uses one lower-case `ID` and a numeric `VERSION_ID` in at least
  two images in a row.
- It publishes its source, or signs its images.
- A BackOtter user asks for it.
- Devuan 7 is released and has a row here.

### Steps, in order

For A:

1. Commit this document. Nothing else is needed.

For D, only if the user chooses it:

1. The user approves one image (decision 2). Check whether a newer one is out.
2. Read the image as data: the os-release text, `/etc/default/grub`, Lupinus's
   scripts, the package sources and `cryptsetup-initramfs`. **Stop and report**
   if the `ID` or `VERSION_ID` isn't usable.
3. Work on a branch `os/vendefoul`, in its own worktree.
4. Write the installer replay, and rehearse it in QEMU.
5. Add the row for the tested values only, with unit tests that refuse the other
   spellings, and a scenario. Have it reviewed.
6. Build a guest and run HoltTest. The user approves the comparison.
7. Run BackShot1 on a testbed the user names.
8. Add its row to docs/design/bs1-all.md, write a memory, and report.

### Decisions for the user

1. **Which approach:** A (recommended) or D.
2. **Only for D: which image to download.** Nothing was downloaded. All are on
   https://sourceforge.net/projects/vendefoul-wolf-linux/files/, in the folder
   `Vendefoul Wolf Excalibur`. The only check is the project's SHA-256; no
   signature was found.

   | | File | Bytes | SHA-256 |
   |---|---|---|---|
   | Smaller, really Devuan 6, Calamares, Debian's kernel; its `ID` is unknown | `Xfce4/Vendefoul-Excalibur-Xfce4_amd64_2026-02-25_2040.iso` | 1,938,554,880 | `1ed086503acdb7affdfccad67103f55134c9e2ebbea6103e9880e046e2c16b2a` |
   | `ID=vendefoul`, `VERSION_ID=6`, Lupinus, own kernel | `Bspwm/VendefoulWolf-Bspwm-20260531_1352.iso` | 2,282,766,336 | `4d60cd37fbba255eeb68d472d91ce4cf04cd851af0b792b83e8b32a01c195cbb` |
   | The newest and main edition, but on Devuan 7's packages | `SonicDE/Vendefoul_Excalibur_SonicDE_6-7-2_XLibre_OpenRC_Lupinus-20261221_1726.iso` | 5,374,623,744 | `7b80e1c147e733f8286f5efde0b611e7fe068c114ce6e2b76d71cebf17a621c5` |

   Bspwm is the best first choice for D, because its name and version are usable.
3. **Whether to tell the project** that its os-release text is inconsistent. It
   costs one message, and would remove the main obstacle. Its address is on its
   site. A session must not send it without the user's approval.
4. **Whether to study Devuan 7** as separate work.

## What is not confirmed

- The `ID` and `VERSION_ID` of eight of the ten releases indexed, and of every
  Viriato image. If any says `ID=devuan` and `VERSION_ID=6`, bko-holt accepts it
  today, untested.
- The exact partitions that Lupinus and Calamares make, and their LUKS settings.
- The EFI directory's name on an installed system.
- Whether an encrypted install starts, and whether the project's kernel is
  signed.
- The address and signing key of the project's package repository.
- How many people work on the project.

## Sources

| What | Where |
|---|---|
| The project's site | https://vendefoul-wolf-linux.sourceforge.io/index_en.html |
| Its downloads, sizes and dates | https://sourceforge.net/projects/vendefoul-wolf-linux/ and its file feed |
| Its wiki (installation, kernel tool) | https://slimwiki.com/vendefoul-wolf |
| Image contents, os-release and packages | https://www.distroscope.com/en/distro/vendefoul-wolf/ and the data file it links to |
| The first announcement | https://dev1galaxy.org/viewtopic.php?id=5912 (2023-08-25) |
| Refracta's source | https://git.devuan.org/devuan/refractainstaller-base and `refractainstaller-gui` (9.7.0, 2023-06-07) |
| Devuan's packages and os-release | http://deb.devuan.org/merged/dists/ (`excalibur`, `freia`) and https://git.devuan.org/devuan/base-files |
| Reviews | ZDNET, 2026-06-24, on https://tech.yahoo.com; https://distrooftheweek.com/2026/07/22/vendefoul-wolf-excalibur-xfce/; a SourceForge review, 2026-10-04 |
| The project's GitHub account | GitHub's public API, `users/vendefoul` |
| Rank and rating | https://distrowatch.com/table.php?distribution=vendefoul (search extract, page dated 2026-12-22) |
| Our tests | docs/design/peppermint.md, antix.md, obarun.md, easyos.md; docs/design/test2/reports/holt.md; `testvm/holttest1d/ram-sizes.tsv`; the BackShot1 memory for Devuan |
