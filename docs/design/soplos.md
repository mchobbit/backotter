# Soplos Linux: should bko-holt support it?

2026-12-28. A study only: no code was written, no image was downloaded and
nothing ran on a test machine. The user hasn't decided whether to support
Soplos.

## In short

**Recommendation: don't support it yet. Look again in March 2027. If the
project is still healthy then, support its default GRUB installs through the
normal OS-branch gate, at about 2.5 to 3 days of work.**

- bko-holt refuses Soplos today. A refusal is safe: the user of such a machine
  is told at once, before a backup exists.
- The work is small. Soplos is Debian Testing with dracut, btrfs, optional
  LUKS2 and GRUB. bko-holt already restores each of those on other systems.
- The project is young and changes fast. One person runs it. Its stable
  releases began in August 2026, and its present installer became the default
  only in December 2026. What we test now may not be what people install in
  the spring.
- Testing it would teach us little, because the default layout has no part
  that is new to us.

## How sure each fact is

- **Site**: the project's own site says so.
- **Source**: read in the project's own source code or package index. It shows
  what the code is meant to do, not what an installed machine looks like.
- **Third party**: someone else says so.
- **Repo**: read in this repository.
- **Inferred**: a conclusion, not seen directly.
- **Not confirmed**: nobody has checked.

All web pages and source files were read on 2026-12-28. **No installed Soplos
system was seen**, so every fact about an installed machine still needs a check
on one. DistroWatch refused automated reading.

## 1. Facts

### The project

| Fact | How sure |
|---|---|
| Four editions, all on the same base, **Debian Testing**: Tyron (Xfce), Tyson (KDE Plasma), Boro (GNOME), and Sway (new in 2027.01) | Site [S1], [S3] |
| Rolling: an installed system stays current through updates. Since August 2026 a new image comes out every month | Site [S1], [S2] |
| Tyron's history: "legacy" 1.0 in April 2025, alphas and betas from May 2025, a release candidate in June 2026, then 2026.08 to 2026.12 | Site [S2] |
| 2027.01 is dated 2027-01-01. Its image wasn't on the server yet | Site [S2] |
| One person runs it: Sergi Perich, in Spain. The GitHub account is a personal one, made in May 2024, with 47 public repositories and 77 followers | Site, source [S4] |
| Very active: many repositories changed between 21 and 28 December 2026 | Source [S4] |

The editions differ in desktop, login screen and codename. They don't differ in
base.

### os-release

From the project's image builder [S6], which says it writes the same text as the
`soplos-release` package:

```
PRETTY_NAME="Soplos Linux Tyron"
NAME="Soplos Linux Tyron"
VERSION="Tyron"
VERSION_ID="2026.12"
VERSION_CODENAME=tyron
ID=soplos
ID_LIKE=debian
```

- A third party's test data agrees on `ID`, `ID_LIKE`, the codename and the form
  of `VERSION_ID` (it has 2026.11) [S9].
- The file belongs to a package, so an update changes `VERSION_ID` on a running
  system (inferred).
- Before 2026.08, `VERSION_ID` may have been the word "Tyron" (third party, seen
  only in a search result [S10]).

### Installer

- **From 2026.12**: Soplos Linux Installer 3.0, the project's own program. Its
  stable 3.0.0 is dated 2026-11-17 [S5].
- **Up to 2026.11**: Calamares. 2026.12 removed it [S2]. What Calamares wrote
  for an encrypted install is not confirmed. Machines installed that way are
  still in use, so there are two installers' layouts to think about.
- The new installer copies the live image to the disk and needs the internet.
- Its privileged part reads the whole plan as one JSON document on standard
  input (source, `helper/mod.rs`). A script could probably drive an install
  that way without a person. Not tried.

### Disk layouts

What "Erase disk" makes (source, `DESIGN.md` 5.1). The table is always GPT and
swap comes last.

| Firmware and boot loader | Partitions |
|---|---|
| UEFI, GRUB (preselected) | EFI 1 GiB at `/boot/efi`; `/boot` ext4 2 GiB; root; swap |
| UEFI, systemd-boot or Limine | EFI 2 GiB at `/boot/efi`; `/boot` ext4 2 GiB; root; swap |
| BIOS, GRUB | BIOS boot 1 MiB; `/boot` ext4 2 GiB; root; swap |
| BIOS, Limine | BIOS boot 1 MiB; FAT32 2 GiB at `/boot/limine`; `/boot` ext4 2 GiB; root; swap |

- **Root**: btrfs by default, with subvolumes `@` and `@home`, mounted with
  `noatime,compress=zstd:1`. Ext4 and XFS are choices. Manual partitioning adds
  F2FS and JFS.
- **LVM, RAID, ZFS**: none found in the installer source that was read.
- **Swap**: 8 GiB by default; a larger partition for hibernation; or none. Swap
  in compressed memory (zram) is also on.
- **Encryption**: off by default. If chosen, root is LUKS2, opened as
  `soplos-root`. `/boot` and the EFI partition stay plain. One passphrase, no
  key file. Ordinary swap then gets a new random key at each start; a
  hibernation swap gets its own LUKS2 container with the same passphrase.
- **Snapshots**: none at install. Timeshift and boot-menu add-ons are optional.

### Boot

| Fact | How sure |
|---|---|
| Three boot loaders: GRUB, systemd-boot and Limine | Source |
| GRUB's EFI directory is the edition's **codename**: `EFI/tyron`, `EFI/tyson`, `EFI/boro` or `EFI/sway`, not `EFI/soplos`. A copy also goes in `EFI/BOOT` | Source (`system.rs`) |
| For systemd-boot and Limine, the kernel and initramfs are copied to the FAT partition | Source |
| Initramfs tool: dracut. The installer removes what is left of initramfs-tools | Source |
| Init: systemd. Packages: dpkg and apt | Source |
| Own kernels, built from kernel.org source for four CPU levels (v1 to v4). A v3 or v4 kernel doesn't start on a lesser CPU. Current: 7.4, and long-term 6.18 | Source [S7] |
| Secure Boot: the install image doesn't start with it on. A tool can set it up afterwards | Site, source [S8] |
| That Secure Boot part was a beta "not yet tested" on real firmware, by its own README | Source [S8] |
| Whether the image carries Debian's signed GRUB and shim | Not confirmed |
| The value of `GRUB_DISTRIBUTOR` | Not confirmed |

### Unusual: the package repositories

Each edition's packages are served straight from GitHub repositories. They are
signed. Even so, the published instructions for the Tyron repository tell users
to add it with `trusted=yes`, which turns the signature check off [S11]. The
kernel repository's instructions do it properly, with `Signed-By` [S7]. Which of
the two the installed system uses is not confirmed.

### Install images (none downloaded)

Official source: `https://cdn.soplos.org/`.

| File | Size | SHA-256 |
|---|---|---|
| `soplos-linux-tyron-2026.12.iso` | 2,814,347,264 bytes | `11e7fd01b8ecfa495fb0304a9c282870c870f6afd341b190a20aa8585e741f0d` |
| `soplos-linux-tyson-2026.12.iso` | about 3.1 GB | `d873a36fac306bec7f7067949dc659387fcdc60520cb175831395b81b1d91120` |
| `soplos-linux-boro-2026.12.iso` | 3,007,676,416 bytes | `7db21668001f3d998ced367556a1422cf4b5a2126ad6865706f1da32f4b8ab2d` |

The checksums are on soplos.org. No signature file was found (only the name
`….iso.sig` was tried). So a checksum proves a good download, but not that the
project's site is sound. These images will be a few months old by March: record
the new ones then.

## 2. What bko-holt does with it today

**It refuses it.** `check_supported()` in `holt/src/osrel.rs` compares `ID`
exactly and ignores `ID_LIKE`. There is no row for `soplos`, so `dump` stops
with "this is Soplos Linux Tyron (ID=soplos, VERSION_ID=2026.12), and bko-holt
dump supports only …". `load` makes the same check again. Soplos isn't taken for
Debian 14, because that rule needs `ID=debian`.

What would happen if only a row were added (from reading the code; nothing was
run):

| Part | Expected result |
|---|---|
| Package list | Works: `ID_LIKE=debian` selects dpkg |
| btrfs `@`/`@home`, ext4, XFS, F2FS, JFS | Works: all are handled today |
| LUKS2 root, plain `/boot` | Works: other supported systems have it |
| Random-key swap | Probably works: the `crypttab` line has the form Ubuntu's has |
| Initramfs | Probably works: dracut's general step, as for Ubuntu 26.04. Image names need a check |
| GRUB | Works on the usual machine: the option `--force-extra-removable` is chosen by package. `soplos` should join `DEBIAN_GRUB_IDS`, so that `update-grub` is used |
| GRUB's EFI directory | Works when it is the only one, or a boot entry names it. **With several systems and no boot entry, bko-holt may guess wrong**, as it doesn't know that `tyron` belongs to Soplos |
| systemd-boot and Limine on UEFI | **Uncertain.** The files on the EFI partition come back as they were. I found no step that copies the remade initramfs there, so the machine would start with the old one. That may fail on different hardware |
| Limine on BIOS | **Refused by `load`**: "isn't one bko-holt load can install". The user would learn this only at restore time |
| Signed GRUB with Secure Boot | **Uncertain.** Debian's signed GRUB looks for its settings in `EFI/debian`; SparkyLinux needed care here (`docs/design/sparky.md`) |
| A v3 or v4 kernel restored to an older CPU | Doesn't start. Whether bko-holt warns was not checked |

## 3. Benefits and drawbacks

### Benefits

- **Some users.** SourceForge counted about 30,000 downloads from 1 January to
  27 December 2026: Tyron 12,608, Tyson 11,145, Boro 6,241 [S12]. Downloads from
  the project's own server and torrents aren't in that figure. Downloads aren't
  users either.
- **One row covers four editions.**
- **It is on the user's top-100 list.** It would close one of the 38 gaps counted
  on 2026-12-26. Its present rank is not confirmed.
- **A little learning.** dracut on Debian Testing, and an EFI directory that
  matches neither the ID nor the name. Debian Testing itself is already covered
  by Kali and Debian 14.

### Drawbacks

- **One person.** If he stops, the kernels, installer and repositories stop too.
  A Soplos machine would still be close to Debian Testing, but on a kernel that
  gets no more fixes.
- **Fast change.** A new installer and two new boot loaders arrived within
  months, and images are monthly. A test guest ages quickly.
- **Trust.** The `trusted=yes` instructions, unsigned images and home-built
  kernels all rest on one person's accounts. A test machine would run that
  software as root.
- **Interest may be falling.** SourceForge counted about 7,900 downloads in July
  2026 and about 870 in December (to the 27th). Part of that may be people
  moving to the project's own server; when it opened is not known.
- **Many combinations.** Three boot loaders, two kinds of firmware, encryption
  and four CPU levels. We would test only a few.

## 4. Costs

These are estimates, from what similar systems took.

| System | Why it compares | Recorded cost |
|---|---|---|
| Kali (`kali.md`) | Debian Testing, plain Debian boot | about 1.75 days (planned) |
| AnduinOS (`anduinos.md`) | Debian family, dracut, btrfs, own installer | about 3.75 days with BackShot1 (planned) |
| PikaOS (`pikaos.md`) | Debian unstable, own kernels, unusual loader | about 3.75 days, plus 0.5 for BackShot1 (planned) |
| LMDE 7 (`lmde.md`) | Debian family, whole gate by script | about 2 days (actual) |
| SparkyLinux (`sparky.md`) | Debian family, whole gate | about 2,900 lines added in the merge, tests included |

For Soplos with GRUB only:

| Item | Estimate |
|---|---|
| Look at a real install; bootstrap script and QEMU rehearsal | 1 day |
| bko-holt: the row, `DEBIAN_GRUB_IDS`, the codename as its own EFI name, a clear refusal of untested loaders, tests, one scenario | 0.5 day |
| Review and fixes | 0.25 to 0.5 day |
| Guest and HoltTest, plain and LUKS2 | 0.5 day |
| BackShot1 and records | 0.25 to 0.5 day |
| **Total** | **about 2.5 to 3 days** |
| systemd-boot and Limine as well | 1.5 to 2 days more |

- **New code**: under 100 lines in `holt/src` apart from tests. The bootstrap,
  guest and test scripts are the bulk: 1,500 to 3,000 lines, going by
  SparkyLinux and LMDE.
- **Farm disk**: about 3 GB for one image, and 6 to 10 GiB for each guest on each
  host that keeps it.
- **Farm test time**: 20 to 40 minutes to build a guest, and 6 to 10 minutes for
  each HoltTest. Each needs about 9 to 14 GiB of RAM disk.
- **The user's time**: about an hour, for the decisions, the restore approval and
  the laptop run.
- **Yearly upkeep**: 1 to 2 days. No design document records upkeep, so this is
  a judgement: a guest refresh now and then, and one or two breaks caused by the
  installer, kernel or boot packages.

## 5. Approaches

| | A. Don't support | B. Row only | C. Row and private guest | D. Full gate, GRUB only | E. Full gate, all three loaders |
|---|---|---|---|---|---|
| Work | none | about 0.5 day | about 2 to 2.5 days | about 2.5 to 3 days | about 4 to 5 days |
| Yearly upkeep | none | small, but breaks go unseen | about 1 day | 1 to 2 days | 2 to 3 days |
| Soplos users get | a clear refusal | an untested promise | a tested restore | a restore proved on real hardware | the same, for every loader |
| Main risk | a gap in the list | a backup that won't start after a restore | real firmware untested | upkeep of a one-person project | most effort for the fewest users |
| Meets the gate in `docs/os-branches.md` | not needed | no | no: no BackShot1 run | yes | yes |

- **B is the worst choice.** It turns a safe refusal into an untested promise, and
  Limine on BIOS would fail only at restore time.
- **C saves only half a day** and needs the user to waive a gate step.
- **E** spends most of its effort on loaders that aren't preselected.

### Recommendation: A now, then D if a check in March 2027 passes

Reasons:

1. Waiting costs nothing, and today's refusal is safe.
2. The new installer is the part most likely to change, and it is what our
   bootstrap and guest would have to copy.
3. Other agreed work comes first: Bazzite 45, Aurora 45 and RHEL 10.
4. The gain is small now: few known users and little to learn.

### Steps, in order

1. **March 2027: a check of about 30 minutes, on the web only.** Go on only if
   all of these hold:
   - monthly images still came out in January, February and March;
   - the installer's default layout hasn't changed since 2026.12;
   - `ID=soplos` is unchanged;
   - the installed system's repositories check signatures.
2. Ask the user for the go-ahead and for the image download.
3. Cut `os/soplos` in its own worktree. Install Tyron in a private QEMU guest.
   Settle every "not confirmed" and "uncertain" item above, and write the results
   here.
4. Write the bootstrap and pass the QEMU rehearsal: UEFI, GRUB, btrfs, plain and
   LUKS2.
5. Add the row `("soplos", "*", "Soplos Linux")`. The version must be `*`: a row
   for "2026" would refuse updated machines in January. Add `soplos` to
   `DEBIAN_GRUB_IDS`, and treat the codename as Soplos's own EFI directory.
6. Make `dump` refuse Soplos with systemd-boot or Limine, and say why. This keeps
   the promise equal to what was tested.
7. Review, then HoltTest with the fsmeta/judge comparison, for the user's
   approval. Include one BIOS restore.
8. BackShot1 on a testbed the user names. Then the records and the merge.

If the March check fails, keep the refusal and close the question.

## Decisions only the user can make

1. **Support Soplos at all?** Recommended: not now; check again in March 2027.
2. **If yes, how far?** Recommended: D, GRUB only, with the other two loaders
   refused by name.
3. **May the image be downloaded?** Only at step 2: one Tyron image, about 2.8 GB,
   checked by SHA-256 alone.
4. **Is the trust acceptable?** One person's packages and kernels would run as
   root on a farm guest and once on a testbed.
5. **Which testbed may be erased** for BackShot1, if it gets that far?

## Sources

All read on 2026-12-28.

- [S1] <https://soplos.org/>, <https://soplos.org/wiki/faq/>,
  <https://soplos.org/wiki/install/>
- [S2] <https://soplos.org/wiki/releases/>,
  <https://soplos.org/wiki/releases/tyron/>
- [S3] <https://soplos.org/wiki/releases/sway/>
- [S4] <https://github.com/SoplosLinux>
- [S5] <https://github.com/SoplosLinux/soplos-linux-installer>, commit
  95c06396c64d (2026-12-24): `DESIGN.md`, `CHANGELOG.md`, `src-tauri/src/helper/`
- [S6] <https://github.com/SoplosLinux/soplos-iso-builder>:
  `src-tauri/src/edition.rs`
- [S7] <https://github.com/SoplosLinux/soplos-kernels>
- [S8] <https://github.com/SoplosLinux/soplos-kernel-installer-3.0>
- [S9] <https://github.com/duxlabs-dev/dux-shell>:
  `core/internal/distros/osinfo_test.go`
- [S10] <https://github.com/fastfetch-cli/fastfetch/issues/2471> (not opened)
- [S11] <https://github.com/SoplosLinux/tyron>: `README.md`, `install.sh`
- [S12] <https://sourceforge.net/projects/soplos-linux/files/stats>,
  <https://sourceforge.net/projects/soplos-linux-tyson/files/stats>,
  <https://sourceforge.net/projects/soplos-linux-boro/files/stats>
- Repository: `holt/src/osrel.rs`, `holt/src/boot.rs`,
  `holt/src/boot/packages.rs`, `holt/src/load/commands.rs`,
  `holt/src/load/layout.rs`, `docs/os-branches.md`, and the design documents
  named in section 4
