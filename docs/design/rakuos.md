# RakuOS: should BackOtter support it? (study)

2026-12-28. A study only: no code was changed, no image was downloaded and
nothing was run. **Recommendation: not now.** Keep refusing RakuOS, and look
again when Fedora 46 is out (expected spring 2027) if the conditions under
"Recommendation" are met. The user has decided nothing yet.

The short reason: a row in `SUPPORTED` wouldn't be enough. RakuOS's own
installer writes no `/` line in fstab, and `bko-holt load` refuses that. The
system also never mounts its EFI partition, so a backup would lack the boot
loader. Fixing both is real restore work, for a system with one main
developer that changed its installer and its package design within six months.

**How to read the facts.** All were read on 2026-12-28 unless a date is given.

- **[src]**: RakuOS's source at gitlab.com/rakuos (list under "Sources").
- **[reg]**: metadata from the registry or the download site; no image pulled.
- **[bootc]**: bootc's source, version 1.17.1.
- **[holt]**: this repository's code, read at 4d7cdbca0.
- **[web]**: an article, forum or search result.
- *Deduced*: follows from the source, but nobody has seen it run.
- *Not confirmed*: we couldn't find out.

## 1. Facts

### What it is

| | RakuOS | Source |
|---|---|---|
| Base | Fedora 45 packages, put together from nothing by its own tool `rum`. Not built on Kinoite or Universal Blue, and has no rpm-ostree. It builds its own rpm, systemd, ostree and kernel | [src] rakuos-base, 2026-12-12 |
| Type | A bootc image with **ostree** storage, plus the user's packages in layers over `/usr` | [src] |
| Editions | KDE, GNOME, COSMIC, Hyprland, Niri, Gamescope, Origami, minimal and base; NVIDIA and x86-64-v3/v4 variants | [src], [reg] |
| Releases | Follows Fedora's numbers. No point releases: the `latest` image moved on 12-23 and 12-27, `staging` almost daily. Fedora 44 builds stopped between 2026-10-19 and 11-05 | [src], [reg] |
| Security | AppArmor; **SELinux is removed**. sudo-rs and uutils replace sudo and coreutils | [src] |
| Kernel | CachyOS's kernel with BORE, 7.3.10. Each image also has a second kernel for games with anti-cheat | [src] 2026-12-21, [reg] |

os-release of the KDE edition, from `rakuos-release.spec` (2026-12-16) [src]:

```
NAME="RakuOS KDE"
VERSION="45 (Chojiro)"
ID=rakuos
ID_LIKE="fedora"
VERSION_ID=45
PRETTY_NAME="RakuOS KDE 45 (Chojiro)"
PLATFORM_ID="platform:f45"
VARIANT="bootc"
VARIANT_ID=kde
```

(Shortened: links, colour and logo lines left out.) The source sets **no
`OSTREE_VERSION`**. *Not confirmed* on a running system. Every edition has
`ID=rakuos`; only `VARIANT_ID` differs, and it ends in `-staging` on test
images.

### Installer and layouts

Until 2026-06-14 RakuOS used Anaconda. It now has its own installer, written
in Rust, that calls `bootc install to-filesystem` [src].

| | Default on UEFI | Other choices |
|---|---|---|
| EFI partition | 512 MiB FAT32 | on BIOS, a 1 MiB BIOS boot partition |
| /boot | separate, 3 GiB ext4 | manual partitioning |
| Root | btrfs, subvolume `@`, zstd:1 | ext4 (made with `-O verity`), XFS |
| Other subvolumes | `@home` and `@snapshots` are made but never mounted, so they stay empty. The users' files are in `/var/home`, inside `@` | |
| Encryption | **none**, though the option is labelled "recommended" | LUKS2 with a passphrase, or TPM2 with a recovery passphrase |
| LVM | none | not offered |
| Swap | none | manual partitioning |

Two things matter most for us:

- **fstab has only `/boot`.** bootc writes that one line. The root is named
  only on the kernel command line: `root=UUID=…` and `rootflags=subvol=@`
  [bootc] `install.rs`. A comment in RakuOS's installer says that bootc also
  fills in the root; bootc's code doesn't.
- **The EFI partition is never mounted.** RakuOS's own script says "the ESP
  isn't mounted at all", and no fstab line names it [src] rakuos-core,
  `bootloader-update`.

Systems installed with Anaconda before 2026-06-14 probably do have a `/`
line, like Bazzite's (*deduced*). An update doesn't change that, so RakuOS
machines come in two layouts.

bootc's other storage, composefs, which our dump refuses, is used only for a
ZFS root or when a recipe asks for it. The installer's screens offer neither
[src].

### Boot, Secure Boot and updates

- **Boot loader:** shim and GRUB, first installed by bootupd, in
  `EFI/fedora`. The firmware entry is renamed "RakuOS". RakuOS turns off
  bootupd's service and updates the EFI partition with its own script [src].
- **Secure Boot:** the kernel is signed with RakuOS's own key. The installer
  asks the firmware to enrol it when Secure Boot is on [src].
- **Kernel files change in place:** `kernel-select` overwrites the kernel and
  initramfs under `/boot/ostree` with the chosen kernel [src]. We copy them as
  files, so they should come back (*deduced*).
- **Updates and rollback:** `bootc upgrade`, `bootc rollback`, and the
  previous system in the GRUB menu. RakuOS wraps the `bootc` command so that
  the user's packages are prepared for the new image first [src].
- **Images:** `quay.io/rakuos/rakuos-<edition>`, signed with cosign. The
  installed policy accepts only signed ones [src], [reg]. We saw that
  signatures exist, but didn't verify one: no tool for it here.

`rakuos-kde:latest` of 2026-12-27 is 4.9 GB compressed, digest
`sha256:fc4347a0e7040501a5b48c92b9262014810fcdaa054f71e31b2ca65eb4057cfa` [reg].

### What is unusual: package layers over /usr

Since RakuOS 45, packages the user installs don't change the image. They go
in `/var/lib/rakuos/layers`, and the initramfs stacks them over the image's
`/usr` with overlayfs, read-only [src] rakuos-core 2026-12-24, rakuos-rum.

- There are seven layers (system, local, local-rpm, override, user, devel,
  drivers). Each keeps old generations for rollback.
- Most layers are a small composefs image that points at files in a shared
  store. The store's files are named by their fs-verity digest, but RakuOS
  mounts them without requiring fs-verity. A plain file copy should therefore
  work (*deduced*).
- Records name each deployment by checksum and serial. bko-holt keeps both.
- **If the layers are missing or damaged, the system still boots, without the
  user's packages** (*deduced*). A bad restore could pass a boot test, so a
  test must compare the layers.

RakuOS 44 used a different design: one writable overlay on `/usr`.

## 2. What bko-holt does with it today

Read from the code; nothing was run.

1. **Refused at dump, exit 3.** `supported()` in `holt/src/osrel.rs` compares
   `ID` and the major version exactly, and ignores `ID_LIKE`. RakuOS isn't
   accepted as Fedora. Nothing in this repository names it.
2. **With only a row, dump would accept it and load would refuse it.** Dump
   finds no `/` in fstab, leaves the root out of the backup sources and warns
   that load refuses the layout (`holt/src/report.rs`). Load then says
   "ostree without `/` in fstab … isn't restored: the physical root can't be
   told" (`ostree_problems`, `holt/src/load/ostree.rs`).

If that were solved, this would still be in the way:

| What | What would happen |
|---|---|
| EFI partition not mounted | The backup has none of its files. Neither dump nor load warns about it: both take an EFI partition that no fstab line names for one the boot stage fills. On ostree the boot stage reinstalls nothing and expects the files in the backup. The restored disk wouldn't boot |
| LUKS | Refused on every ostree system except openKylin |
| BIOS boot, or no separate /boot | Refused on ostree |
| Boot loader's directory | A `rakuos` row would make `EFI/rakuos` count as RakuOS's installer directory. It needs the exception Aurora has, as both use `EFI/fedora` |
| Overlay mounts on `/usr` | Should be harmless: dump treats overlays as not part of the disk layout |
| No SELinux | Harmless as read: the step that labels the restore log stops quietly when the source has no label |

## 3. Benefits and drawbacks

### Benefits

- **Some users.** 12,428 downloads from SourceForge from 2026-01-01 to
  12-27: 4,871 in April, 511 so far in December [reg]. Downloads from the
  project's own server aren't in that count. A search result's copy of
  DistroWatch puts it 38th over six months and 64th over twelve [web];
  DistroWatch refused our direct request. That rank counts page views, not
  users.
- **The layout is worth learning.** Root named only on the kernel command
  line is what `bootc install` itself makes. docs/design/bazzite.md lists
  Fedora CoreOS and `bootc install to-disk` systems as refused for the same
  missing line.
- **The package layers** would test shared file stores and nested overlays.

### Drawbacks

- **One main developer.** That person made every commit in the installer
  (240), core (233), `rum` (305) and the KDE ISO (143), and about 1,376 of
  1,433 in the base [src].
- **It changes fast.** The installer was replaced in June, the package layers
  were redesigned for 45, and their store was added in November. Work
  has also started on its own desktop, Origami. Support written today could
  be wrong by spring.
- **It carries a lot by itself:** its own package manager, installer, and
  builds of the kernel, rpm, systemd and ostree. If the developer stops,
  security updates stop.
- **The project says so too.** Its text, quoted on a forum in July 2026,
  calls it "still an early project" [web]. LinuxLinks (2026-09-23) lists it as
  active, in early development.
- **Trust in downloads.** Images are signed. For the ISO we found only an MD5
  sum on SourceForge. rakuos.org shows a bot check that we didn't bypass, so a
  better checksum may be there: *not confirmed*.

## 4. Costs

All estimates (est.), from these systems:

| Compared with | What it cost |
|---|---|
| Bazzite 44 (docs/design/bazzite.md) | Dump and load for ostree: about 1,900 added lines with fixes. Reading and writing the guest's disk: about 860. Test guest `kinoite44`: 5.9 GiB. HoltTest1: 11 min, 11.8 GiB of RAM disk. SticTest: about 7 min |
| Bazzite 45 and Aurora 45 (docs/design/bazzite45-aurora.md) | Rows, tests and scenarios only: 924 added lines in 18 files. Switched test overlays: 7.2 and 7.7 GiB. Their restore tests are still running, so **they prove nothing yet** |
| Nitrux (docs/design/nitrux.md) | The closest example of a small system with its own overlay design: it needed its own branch and design |

| Item | Est. for RakuOS |
|---|---|
| Root from the kernel command line, unmounted EFI partition (useful for other bootc systems too) | 600 to 1,000 lines with tests; 2 to 3 working days with review |
| RakuOS's own part: row, `EFI/fedora` exception, a check of the layers, scenario | 300 to 500 lines; 1 day |
| Test guest from the real ISO, with an unattended install | 1 day; 10 to 14 GiB, plus the 6.8 GB ISO |
| HoltTest and the restore comparison | 15 to 20 min a run; 15 to 20 GiB of RAM disk |
| SticTest | about 7 min a run |
| BackShot1 on a laptop | about 1 h a round, plus half a day to prepare |
| LUKS, if wanted | 1 to 2 days more; best done for all ostree systems at once |
| **Total without LUKS** | **5 to 6 working days** |
| Upkeep | 2 to 4 days a year: two Fedora releases, plus RakuOS's own changes |

A cheap test isn't possible. For Bazzite and Aurora we switch a Kinoite guest
to the other image. A Kinoite guest keeps its `/` line and mounted EFI
partition, so it would pass without testing either gap. It would also mix
SELinux and AppArmor. RakuOS needs an install by its own installer.

## 5. Approaches compared

| | Work | For | Against |
|---|---|---|---|
| **A. Don't support it now; look again later** | none | Users get a clear refusal at dump, before they rely on a backup. No upkeep | RakuOS users can't use bko-holt |
| **B. Row only** | about 0.5 day | Quick | Dump would accept a system that load refuses. The user could learn that only after losing the disk. Worse than today |
| **C. General bootc-install support first, RakuOS after** | 2 to 3 days, then 3 | The first part helps other systems and lasts even if RakuOS stops | Restore code, so it needs review and the user's approval of the output. Should wait for the Bazzite 45 and Aurora 45 results |
| **D. Full RakuOS support now, with a guest and BackShot1** | 5 to 6 days, plus upkeep | Real support | The most work, for a small and fast-changing system |

A row plus a switched Kinoite overlay is B with a misleading test.

## Recommendation

**A: don't support RakuOS now.** B is unsafe, and D costs too much for what is
known about the project's future. C's first part is worth its own decision,
because it doesn't depend on RakuOS.

Steps, in order:

1. Leave `SUPPORTED` as it is. Nothing to change.
2. Finish the Bazzite 45 and Aurora 45 restore tests.
3. If the user wants it, do C's first part as separate work. Test it on a
   guest made with `bootc install to-filesystem` and a separate /boot. Fedora
   CoreOS may need more than this: load also refuses a system with no `/boot`
   line in fstab.
4. After Fedora 46 is out, spend about an hour checking RakuOS again. Go on
   only if **all** of these are true:
   - it moved to 46 within about two months;
   - the installer's layout and the package layers' format haven't changed
     since this study, or are documented as stable;
   - it still gets regular updates, ideally from more than one person;
   - someone has asked for it, or it is clearly more used than now.
5. If so: get the ISO approved, install it in QEMU, check everything marked
   *deduced* or *not confirmed* here, then follow the gate in
   docs/os-branches.md. Start with KDE, UEFI, btrfs, no encryption.

## Decisions for the user

1. **Support RakuOS?** Recommended: not now; look again after Fedora 46.
2. **Do the general bootc-install work (C's first part)?** Recommended: decide
   after Bazzite 45 and Aurora 45 pass.
3. Only if RakuOS goes ahead:
   - **Download the ISO?** `rakuos-kde-2026.12.23-amd64.iso`, 6,775,093,248
     bytes, from sourceforge.net/projects/rakuos, MD5
     `fe6e7732e83910cedc37b7d4dda9fb66`. No signature found. The installed
     system's image can be checked with cosign and the project's public key.
     The user could look on rakuos.org for a better checksum.
   - **Which editions?** Recommended: KDE only. They share one `ID`, so a row
     would accept them all; the others would be untested.
   - **LUKS?** Recommended: keep refusing it until it is done for all ostree
     systems.
   - **A permanent test guest or a throwaway one?** Recommended: throwaway
     until it has passed once.
   - **Which laptop may be erased for BackShot1?** Asked at that time.

## Found on the way (not only RakuOS)

Current ostree reads the repository setting `[ex-integrity] fsverity` first
and `[ex-fsverity] required` only as an older fallback. bko-holt looks only at
the older one. A repository that requires fs-verity through the newer setting
would be neither warned about nor refused. No system we support is known to
use it. Not fixed here.

## Sources

- RakuOS source, gitlab.com/rakuos: `rakuos-base` 3c641ba (2026-12-12),
  `rakuos-release` 6859351 (2026-12-16), `rakuos-installer` defa777
  (2026-12-20), `rakuos-core` f7299ad (2026-12-24), kernel 96e6c3c
  (2026-12-21), `rakuos-rum`, `rakuos-kde-iso`. Contributor counts are
  GitLab's.
- Images: https://quay.io/repository/rakuos/rakuos-kde
- ISOs and download counts: https://sourceforge.net/projects/rakuos/
- bootc 1.17.1, `crates/lib/src/install.rs`: https://github.com/bootc-dev/bootc
- ostree, `ostree-repo-verity.c`, main: https://github.com/ostreedev/ostree
- LinuxLinks, 2026-09-23:
  https://www.linuxlinks.com/rakuos-hybrid-atomic-fedora-based-distribution/
- Privacy Guides forum, July 2026:
  https://discuss.privacyguides.net/t/rakuos-fedora-atomic-with-native-rpm-on-persistent-overlay-on-usr/39138
- DistroWatch, read only through a search result:
  https://distrowatch.com/table.php?distribution=rakuos
- Not readable: rakuos.org (bot check).
