# Voyager: should bko-holt support it?

2026-12-28. This began as a study. The user then asked for Voyager support and
approved downloading two images, which confirmed the study's main assumption.

**Status: bko-holt accepts Voyager 26.04.1 as Ubuntu 26.04 and Voyager 13.7 as
Debian 13.** Unit tests in `holt/src/osrel.rs` pin both os-release texts. No
Voyager system has been installed, backed up or restored in a test. "What the
two images show" below has the findings; where another section calls the same
point inferred or not confirmed, that section came first.

## In short

**Recommendation: rely on the support for Ubuntu and Debian. Add no row, no
farm guest and no BackShot1 run.** Pin Voyager's os-release text with small unit
tests and a comment, as was done for Linux Lite 8.2.

- Voyager is a desktop theme and a choice of applications on top of stock
  Ubuntu or stock Debian. Its author says it has no package repositories of its
  own.
- The parts that a restore depends on (kernel, initramfs, boot loader,
  installer) appear to be the parent's. bko-holt already restores those.
- Its os-release is the parent's on the two images read (26.04.1 flatpak and
  13.7 Debian): only `PRETTY_NAME` names Voyager. So bko-holt accepts them.
- The project is one main developer, publishes only SHA-1 sums, and appears to
  replace images under the same file name. A pinned test image would be hard to
  trust and to keep.

## How sure each fact is

- **Site**: Voyager's own site says so.
- **Third party**: a review or an index says so.
- **Repo**: read in this repository.
- **Inferred**: a conclusion from the parent system, not seen on Voyager.
- **Not confirmed**: nobody has checked.

All web pages were read on 2026-12-28. DistroWatch, SourceForge, Debian's
source browser, linux-hardware.org and two forums refused automated reading, so
nothing here rests on having read them.

- **Image**: read inside Voyager's own image, 2026-12-28.

## What the two images show

Both were downloaded from SourceForge to Cage,
`/bkoscratch/rebuild-inputs/voyager/`, and read as data: nothing was mounted or
started. Both SHA-1 sums match the site's. `SHA256SUMS` beside them holds our
own SHA-256 sums:

| Image | Bytes | SHA-256 |
|---|---|---|
| `Voyager-26.04.1-lts-flatpak-amd64.iso` | 3,070,707,712 | `046d9d0702404f696073a91a80ed4af42c83e84b24ec493762f32bfd666733dc` |
| `Voyager-13.7-debian-amd64.iso` | 4,173,447,168 | `7c42426bb04897fc65521f794f8bd7703b5246747093c84516460c4f82326046` |

| | 26.04.1 flatpak | 13.7 Debian |
|---|---|---|
| `ID`, `VERSION_ID` | `ubuntu`, `26.04` | `debian`, `13` |
| `VERSION_CODENAME` | `resolute` | `trixie` |
| `PRETTY_NAME` | `Voyager 26.04.1 LTS` | `Voyager 13.7 debian` |
| `/etc/os-release` | a link to `/usr/lib/os-release` | a file of its own, with `IMAGE_ID=live` and `BUILD_ID` added |
| Taken by bko-holt's row | `("ubuntu", "26")` | `("debian", "13")` |
| Kernel | 7.0.0-38-generic | 6.12.107+deb13-amd64 |
| Initramfs tool | initramfs-tools 0.151ubuntu1; no dracut | initramfs-tools |
| Boot loader | GRUB 2.14 and shim-signed 1.59, Ubuntu's | GRUB 2.12 and shim-signed, Debian's, installed from the image's own package pool |
| `GRUB_DISTRIBUTOR` | os-release's `NAME`, so Ubuntu | `/etc/default/grub` is made during the install |
| Installer | Ubiquity 26.04.1 | Calamares with Debian's own `calamares-settings-debian` 13.0.13 |
| Extra package sources | a Canonical team's PPA, Mozilla's PPA and Boot-Repair's PPA; none of Voyager's | Mozilla's; none of Voyager's |

What this means for a restore:

- **Debian edition.** The installer's settings are the ones that SparkyLinux,
  Q4OS and Peppermint start from: an encrypted install has `/boot` inside the
  encrypted root, a key file, and `keyscript=/bin/cat` in crypttab. bko-holt
  handles that layout (docs/design/sparky.md, peppermint.md, q4os.md). The
  installer removes the live system's packages, which include a wrapper around
  `update-initramfs`.
- **Ubuntu flatpak edition.** It has the initramfs tool that Linux Lite 8.2 and
  Linux Mint 27 use on the same Ubuntu, not Ubuntu 26.04's dracut. `load` uses
  the tool that it finds. Ubiquity with encryption on 26.04 is still untested.

Still not read: the "snap" editions, 26.10, 24.04 and "14 testing". They come
from the same author and most likely follow the same habit.

## 1. Facts

### The editions

| Edition | Base | Date and support | Installer | Source |
|---|---|---|---|---|
| 26.10, "snap" | Ubuntu 26.10, GNOME 51, Linux 7.3 | 2026-10-16, to 07/2027 | Subiquity | Site [S1][S3] |
| 26.10, "flatpak" | the same | the same | Ubiquity | Site [S1][S3] |
| 26.04.1 LTS, "snap" | Ubuntu 26.04, GNOME 50, Linux 7 | 26.04 on 2026-04-24, 26.04.1 on 2026-10-24, to 04/2031 | Subiquity | Site [S1][S2] |
| 26.04.1 LTS, "flatpak" | the same | the same | Ubiquity | Site [S1][S2] |
| 24.04 LTS, 22.04 LTS | Ubuntu, GNOME with Xfce | to 05/2029 and 06/2027 | not looked at | Site [S1] |
| 13.7 Debian | Debian 13 "trixie", GNOME 48, Linux 6.12 | 2026-10-27, to 2030 | Calamares, from the live system | Site [S4] |
| 14 testing | Debian testing "forky", rolling after the install | 2026-11-02 | not confirmed (the page describes Calamares for 13) | Site [S4] |
| 12 and 11 Debian | Debian 12 and 11 | to 2028 and 2026 | not looked at | Site [S1] |
| 27.04 alpha 2 | Ubuntu 27.04 | final due 2027-04-16 | both | Site [S1] |

The "snap" edition is the closer one to Ubuntu Desktop. The "flatpak" edition
is smaller and uses Ubuntu's older installer, Ubiquity. Ubuntu still packages
Ubiquity: 26.04.1 for 26.04, and 26.10.2 for 26.10, in `universe` [S7].

### What a restore depends on

| | Ubuntu editions | Debian edition |
|---|---|---|
| os-release `ID`, `VERSION_ID` | **Not confirmed.** See below | **Not confirmed.** See below |
| Release model | Ubuntu's: an LTS every two years, interim releases with nine months of support (Site) | Debian stable's; "14" follows testing (Site) |
| Package manager and sources | apt with Ubuntu's archive, and snap or flatpak (Site) | apt with Debian's own archive, and flatpak; the author says it has no archive of its own (Site) |
| Kernel | Ubuntu's version numbers (Site); that it is Ubuntu's signed build is inferred | 6.12, as Debian 13's (Site); signed build inferred |
| Initramfs tool | dracut in the snap edition (Site). For the flatpak edition the pages are less clear: **not confirmed** | initramfs-tools (inferred) |
| Init system | systemd (inferred) | systemd (inferred) |
| Boot loader | GRUB through shim in `EFI/ubuntu` (inferred) | GRUB in `EFI/debian` (inferred) |
| Secure Boot | should work as the parent's does (inferred, no page says so) | the same |
| Default layout | the parent installer's: an ESP and ext4 (inferred) | the same; the site's manual steps are a 512 MB ESP at `/boot/efi`, an ext4 `/` and a swap of half the RAM (Site) |
| Optional layouts | what Subiquity and Ubiquity offer: LVM, LUKS, ZFS, btrfs by hand (inferred; the changelog shows ZFS with encryption in Ubiquity [S8]) | what Debian's Calamares offers: "Erase disk" with or without encryption, or by hand (inferred) |
| Btrfs snapshots | no page mentions Timeshift or snapper; the backup tool shown is Déjà Dup (Site) | no page mentions them |
| Firmware | UEFI or legacy BIOS (Third party [S6]) | UEFI (Site); legacy BIOS too (Third party [S5]) |

### The os-release text

No page, review or forum post that could be read shows it for a current
release. What there is:

- For the Debian edition, the author says that it is a variant and not a
  distribution, with the same APT sources and the same code name as Debian
  [S4].
- For the Ubuntu editions, the author's upgrade method is to upgrade to stock
  Ubuntu first, and then run a script that puts Voyager's settings back [S9].
- One user reported that an update removed Voyager and left Ubuntu [S2,
  comments, 2026-01-20].
- A search summary said that a 2014 forum post shows an unchanged Ubuntu
  `PRETTY_NAME` on Voyager 14.04. The forum itself couldn't be read.

So `ID=ubuntu` and `ID=debian` are likely, perhaps with a changed
`PRETTY_NAME`, as on Linux Lite. This is an inference, not a fact.

There is one more reason to expect the parent's ID on machines in use. The file
belongs to the parent's `base-files` package. With no archive of its own,
Voyager can't stop an update of that package from putting the parent's text
back (inferred).

### Anything unusual

- **The author's script changes system files.** The 26.04.1 script is a
  57,555,998-byte archive that the user unpacks with `sudo` and then runs [S9].
  One user says that folders under `/usr` changed owner from root to the user
  [S9, comments, 2026-10-28]. The author's reply doesn't address that. If it is
  true, it is a security weakness of the source system. A restore must keep it
  as it is.
- **AI tools** in the terminal, with a switch that removes them. They don't
  affect a restore.
- **Images appear to be replaced without a new name.** An article of 2026-10-17
  gives SHA-1 sums for both 26.10 images [S10]. The site gives two different
  sums today, for the same names:

  | File | Article, 2026-10-17 | Site, 2026-12-28 |
  |---|---|---|
  | `Voyager-26.10-amd64.iso` | `923ff9c7…` | `6c0332ca…` |
  | `Voyager-26.10-flatpak-amd64.iso` | `a617b1b9…` | `6ebe95db…` |

  The reason isn't known.

## 2. What bko-holt does today

Read in `holt/src/osrel.rs` (`SUPPORTED`, `supported`, `debian_forky`,
`check_supported`) and `holt/src/load/commands.rs` at `ecca605e5`. Nothing was
run.

bko-holt compares `ID` exactly, and `VERSION_ID` by the part before the first
dot. It never uses `ID_LIKE`.

| Edition | If os-release is the parent's | If it says `ID=voyager` |
|---|---|---|
| 26.04 | accepted by `("ubuntu", "26")` | refused |
| 26.10 | accepted by the same row, though the row's name is "Ubuntu 26.04" | refused |
| 24.04 | accepted by `("ubuntu", "24")` | refused |
| 27.04, 25.10, 22.04 | refused: no row for that major | refused |
| 13 and 12 | accepted by the Debian rows | refused |
| 14 testing | accepted by `debian_forky()`, if there is no `VERSION_ID` and the code name is `forky` | refused |
| 11 | refused | refused |

A refusal is safe: it happens in `dump`, before anything is backed up, and it
names the system.

### Is the acceptance correct?

Probably yes, for these reasons:

- **The boot tools come from what is on the disk.** `load` runs the initramfs
  tool that the source has. Linux Lite (initramfs-tools) and Lubuntu (dracut)
  both say Ubuntu 26.04 and both restore.
- **The GRUB directory comes from the boot entry or the ESP**, not from the
  name alone. If Voyager changed `GRUB_DISTRIBUTOR`, `own_efi_dirs()` already
  handles a source whose name and directory differ. Linux Lite is its example.
- **Themes, applications, snaps and flatpaks are ordinary files**, restored as
  they were.

### What has been tested on the same foundations

| Voyager layout | Nearest passing test | Gap |
|---|---|---|
| Subiquity, ext4, Secure Boot | guest `ubuntu26-uefi` | server, not desktop |
| Subiquity, LVM on LUKS2, dracut | guest `ubuntu26-luks` | the same |
| Subiquity, ZFS with encryption | BackShot1 of Ubuntu 26.10 on the A100 | none known |
| Ubuntu 26.04 desktop, LUKS2, dracut | BackShot1 of Lubuntu on the A100 | another installer |
| Ubiquity, LVM on LUKS | BackShot1 of Mint 22.3 on the A100 | Ubuntu 24.04 underneath, with initramfs-tools |
| Debian 13, LVM on LUKS2 | BackShot1 of Debian 13 | another installer |
| Calamares, LUKS1 root that holds `/boot`, LUKS1 swap | BackShot1 of Linux Lite on g3 | Ubuntu underneath, not Debian |

### What could break

1. **Ubiquity on 26.04 or later, with encryption.** We have no test of
   Ubiquity with Ubuntu 26.04's packages. This is the only real gap in what a
   Voyager test could teach us.
2. **Encryption tied to the TPM chip,** if the user picks it in Subiquity. This
   isn't supported for stock Ubuntu Desktop either (docs/design/ubuntu-core.md,
   out of scope).
3. **A mixed state.** If the image says `ID=voyager` and an update puts
   Ubuntu's file back, the same machine would be refused before the update and
   accepted after it.
4. **An untested claim.** A user of Voyager would see no warning that nobody
   has tested it.

## 3. Benefits and drawbacks

**Benefits of doing more than relying on the parent**

- *Users.* The number isn't known. OpenSourceFeed's index of 2026-12-21, which
  counts visits to its own pages, puts Voyager 35th or 50th depending on the
  list [S11]. That measures curiosity, not installations.
- *Activity.* The project is active: it released images in October, November
  and December 2026, and has recent reviews [S5][S6].
- *What a test would teach us:* Ubiquity on 26.04 or later (gap 1). Everything
  else repeats Ubuntu, Lubuntu, Mint, Linux Lite or Debian.

**Drawbacks**

- *One person.* Announcements, support and scripts all appear to come from one
  developer. If they stop, the images stop. Users would still have a working
  Ubuntu or Debian, which the parent's row covers.
- *Trust.* The site gives SHA-1 sums only, with no signature and no SHA-256 for
  the images. SHA-1 no longer protects against a deliberate forgery. The
  upgrade script has a SHA-256 on the same page as its link. The page calls
  that a digital signature, but it isn't one.
- *Churn.* Two Ubuntu releases a year in two editions, plus Debian point
  releases and a testing image. Two images seem to have been replaced
  under the same name.
- *Little to gain.* A row of its own would never match a machine that says
  `ID=ubuntu` or `ID=debian`.

## 4. Costs

The figures below come from these documents and files, not from work on Voyager:
docs/design/linuxlite.md, lubuntu.md, lmde.md, antix.md and vitruvian.md,
`git log`, and `testvm/test2/estimates.tsv`.

| Piece | What it took elsewhere |
|---|---|
| Pin the parent's os-release | Linux Lite: one test and a comment in `osrel.rs` (`1c9ef1d7e`). antiX: a comment and a 296-line scenario |
| Installer replay and rehearsal scripts | Lubuntu: 1,493 lines, and 998 lines of tests. Linux Lite: 1,812 and 1,806 |
| Guest builder | Lubuntu 245 lines, Linux Lite 305, LMDE 313 |
| Design document | 400 to 1,280 lines |
| Whole gate, elapsed | LMDE: 2 days (2026-12-26 and 27, 28 commits). Linux Lite: 10 days with pauses (2026-12-11 to 20) |
| Image file on a farm host | 3.3 to 6.3 GB for each Voyager edition |
| Guest on disk | LMDE's is 9.0 GiB, on each host that keeps it |
| HoltTest | about 6 to 9 guest-minutes. Lubuntu peaked at 13.2 GiB of RAM disk, so only Chopin and Cinqcent have room |
| SticTest | about 6 to 14 guest-minutes |
| Guest update and check | about 14 guest-minutes each time |
| BackShot1 | Lubuntu: 18 minutes to install, then two backup and restore rounds of about 10 minutes each, with a person there to type |

So one permanent guest adds about 26 to 37 guest-minutes to a full Test2 round.
Voyager has three different installs (Subiquity, Ubiquity, Calamares), so full
support of all of them would cost about three times that.

**Yearly upkeep**

- *Relying on the parent:* close to none. A new Ubuntu or Debian major needs
  its own row anyway. Read Voyager's os-release again when that happens.
- *A guest or full support:* two to four new images to check a year, a new
  installer replay when an installer changes, and a permanent guest to update.

## 5. Approaches

| | A. Rely on the parent and pin the text | B. A row only | C. Parent's row plus one guest | D. Full support, with BackShot1 | E. Refuse Voyager |
|---|---|---|---|---|---|
| Works if `ID` is the parent's | yes | the row would never match | yes | yes | needs new code to tell Voyager apart |
| Works if `ID=voyager` | no: stays refused | yes, untested | needs a row too | needs a row too | already so |
| New knowledge | the os-release text | none | Ubiquity on 26.04 | the same, on real hardware | none |
| Cost | one test | small in `osrel.rs`, more in `load`'s Ubuntu and Debian lists | about a day or two, 9 GiB or more, 26 to 37 guest-minutes a round | about LMDE's cost, for each installer | small, but it takes away something that probably works |
| Follows docs/os-branches.md | yes, as Linux Lite's row decision did | no: it skips the gate | in part | yes | yes |

B is the worst choice. It claims support that nobody tested, and it probably
matches nothing. E would refuse systems that are Ubuntu or Debian underneath,
and it would need a guess about what marks a Voyager system.

### Recommendation: A

1. The restore depends on parts that seem to be the parent's, and those are
   tested.
2. Linux Lite, antiX, MX and VitruvianOS already set this pattern: when a
   system keeps its parent's os-release, the parent's row takes it. Those four
   did get tests of their own, because each had something unusual: another init
   system, another boot loader or an odd encrypted swap. Nothing like that is
   known for Voyager.
3. The only gap worth testing, Ubiquity on 26.04 or later, belongs to Ubuntu.
   If it matters, test it with a signed Ubuntu flavour that uses Ubiquity, if
   there is one, and not with an unsigned image.

**What we could then tell users:** "Voyager is accepted as the Ubuntu or Debian
release it is built on. BackOtter's tests cover those, not Voyager itself."

### Steps, in order

1. **Read the os-release text** (decision 1). Record `ID`, `VERSION_ID`,
   `VERSION_CODENAME` and `PRETTY_NAME` here. On the same screen, read
   `GRUB_DISTRIBUTOR` in `/etc/default/grub`.
2. **If the ID is the parent's:** add one unit test for each text read, like
   `osrel::tests::linuxlite82`, and name Voyager in the comment on the Ubuntu
   and Debian rows. This changes no behaviour and no restore output.
3. **If the ID is Voyager's own:** change nothing, and record here that
   bko-holt refuses it. Go on only if the user wants C or D, on a branch
   `os/voyager`.
4. **Look again** when a user reports a problem, when Voyager gets its own
   package archive, or when Ubuntu 27.04 or 28.04 gets a row.

### Decisions for the user

**Settled on 2026-12-28.** The user asked for the support and chose 1b. The work
follows approach A. 2 to 4 can still be changed: C or D would go on a branch
`os/voyager`.

1. **How to read the os-release text.**
   - *a (recommended first):* the user opens Voyager on
     https://distrosea.com/select/voyager/, which runs it in a browser, and
     types `cat /etc/os-release`. Nothing is downloaded. It has 25.10 and 13
     only, so it shows the Debian file, and what the author's habit is for
     Ubuntu.
   - *b:* approve a download, to be read as data and never started. The two
     that settle it are in the table below.
   - *c:* ask the author, in a comment on the site.
2. **Which approach:** A (recommended), C, D or E.
3. **Whether to say anything to users** about systems that are accepted under
   their parent's name.
4. **Whether to test Ubiquity on 26.04 or later,** as an Ubuntu matter.

**Images.** The first two were downloaded; the others need the user's approval. All are linked
from https://voyagerlive.org to https://sourceforge.net/projects/voyagerlive/files/.
The sizes are the site's rounded figures. The only check offered is a SHA-1 sum, with no signature.

| File | Size | SHA-1 on the site, 2026-12-28 |
|---|---|---|
| `Voyager-26.04.1-lts-flatpak-amd64.iso` (settles Ubuntu, and Ubiquity) | 3.3 GB | `4ed077605e0c9452e9a5c45848c00f3dee7830cf` |
| `Voyager-13.7-debian-amd64.iso` (settles Debian) | 4.2 GB | `f248106f9e19a1524814f8dc02f73514859639d3` |
| `Voyager-26.04.1-lts-amd64.iso` | 6.1 GB | `a3aed8bd0bc55db398e8d451c6848cca18eaf65f` |
| `Voyager-26.10-amd64.iso` | 6.3 GB | `6c0332ca0a2c7fcac9b59f70eaf8757ec2f6b6d9` |
| `Voyager-26.10-flatpak-amd64.iso` | 4.0 GB | `6ebe95db140fcbd80d0c304c749665b86215f8a2` |
| `Voyager-14-testing-debian-amd64.iso` | 4.8 GB | `35d5bf5d53dcf4d15707ad50dd895a5f2475740d` |

## Not confirmed

- The os-release text of the editions that weren't read.
- The layouts each installer really makes on Voyager's images.
- Secure Boot, on any edition.
- The report about owners under `/usr`.
- The number of users, and the DistroWatch rank.

## Sources

All read on 2026-12-28.

- [S1] https://voyagerlive.org/ (editions, dates, sizes, sums)
- [S2] https://voyagerlive.org/voyager-26-04-lts/ and its comment pages
- [S3] https://voyagerlive.org/voyager-26-10/
- [S4] https://voyagerlive.org/voyager-13-debian/
- [S5] https://www.vladan.fr/voyager-linux-13-7-debian-stable-trixie-power-with-gnome-48-polish/
- [S6] https://www.vladan.fr/ready-for-voyage-try-voyager-linux-distro-a-slick-hybrid-distro-that-just-works/
- [S7] https://packages.ubuntu.com/search?keywords=ubiquity&searchon=names&suite=all&section=all
- [S8] https://changelogs.ubuntu.com/changelogs/pool/universe/u/ubiquity/ubiquity_26.10.2/changelog
- [S9] https://voyagerlive.org/mise-a-niveau-voyager-26-04-lts/ and its comments
- [S10] https://www.opensourcefeed.org/voyager-26-10-release/ (2026-10-17)
- [S11] https://www.opensourcefeed.org/page-hit-rank/ (updated 2026-12-21)
