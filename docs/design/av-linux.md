# AV Linux 25 in BackOtter

**Status (2027-01-01):** the user chose full support, by docs/os-branches.md,
on branch `os/avlinux`. **Both tests in QEMU have passed:** the rehearsal of the
installation and of BackShot1 (2026-12-28), and HoltTest1 on a private guest
(2027-01-01). **Nobody has run any of this on real hardware.** Two things are
open: the user's approval of HoltTest1's comparison, and the BackShot1 run on a
testbed. AV Linux's os-release is Debian 13's, word for word, so bko-holt
accepts it and needs no row.

## The image, as read on 2026-12-28

`cinqcent:/bkoscratch/rebuild-inputs/avlinux2531/AVL_MXe-25.3.1-E-XFCE4_x64.iso`
(size and sha256: "The image" below). `sha256sum -c` says OK. The `.sig` is a
good signature by `81280128CAC09F2BBADB4A775DBC090C710C87B3` (Glen MacArthur),
made 2026-12-05. Its tree is unpacked in `cinqcent:/bkoscratch/avlinux-wt/iso`,
with a listing of the squashfs in `ll.txt` and its packages in `pk.txt` beside
it. A file is read with `unsquashfs -cat iso/antiX/linuxfs PATH`.

| What | AV Linux 25.3.1 | MX 25.4 (mx.md) |
|---|---|---|
| `/version`, `/etc/mx-version` | `AVL_MXe-25.3.1-E-XFCE4_x64 Ease December 5, 2026` | MX's own |
| os-release | Debian's: `ID=debian`, `VERSION_ID="13"`, 13.8 | the same |
| lsb-release | `DISTRIB_ID=AVL_MXe`, `DISTRIB_RELEASE=25.3.1-` (with the hyphen), `PRETTY_NAME="AVL_MXe 25.3.1- Ease"` | `DISTRIB_ID=MX` |
| Installer | mx-installer 26.11mx25. `/usr/bin/minstall`, `minstall-launcher` and `mx-dkms-newkey` are **the same files, by sha256** | the same |
| Its settings | **AV Linux has its own**, `/etc/gazelle-installer-data/installer.conf`, which the installer reads before MX's in `/usr/share`: `Name = AVL-MXe`, `ShortName = AVL-MXe`, `Version = 25`. So **`EFI/AVL-MXe`, the firmware entry "AVL-MXe" and the label `rootAVL-MXe25`**. Its list of services differs from MX's too: no avahi-daemon, network-manager or cups-browsed, and zramswap is in it | `EFI/MX`, "MX Linux", `rootMX25` |
| `live-to-installed` | the version before MX 25.4's: without the step for Ventoy's udev rules. The image has neither of those two rules | newer |
| Init | **systemd only** (257.13-1~deb13u1). `/usr/sbin/init` links to `../lib/systemd/systemd`. No sysvinit init, no `init-systemd` or `init-sysvinit` link, so live-to-installed changes nothing there | both, sysvinit by default |
| Kernel | `7.3.6-1-liquorix-amd64`, package version `7.3-8mx25ahs`. ext4, NVMe and AES are built in. **It isn't signed** (`sbverify`: no signature table), so Secure Boot must be off | 6.12, Debian's |
| Built-in command line | `CONFIG_CMDLINE="audit=0 intel_pstate=disable amd_pstate=disable split_lock_detect=off "`, not overriding. The kernel puts it **before** GRUB's words in `/proc/cmdline` | none |
| Initramfs | initramfs-tools 0.148.4, `MODULES=most`, zstd: 227,342,089 bytes in the image. /boot is 1 GiB | much smaller |
| cryptsetup-initramfs, keyutils, plymouth | 2.7.5-2, 1.6.3-6, 24.004.60-5 (theme `Spinfinit_E`) | the same but the theme |
| GRUB, shim | 2.12-9+deb13u4 (grub-pc, grub-efi-amd64-signed), shim-signed 16.1 | the same |
| `/etc/default/grub` | `GRUB_CMDLINE_LINUX_DEFAULT="quiet threadirqs splash"`, `GRUB_DISABLE_RECOVERY="true"`, a theme in `/boot/grub/themes/AVL-MXe`, `GRUB_DISTRIBUTOR` from lsb-release's `PRETTY_NAME`. `/etc/default/grub.d` is there and empty. Memtest86+ is in the menu | `quiet splash` |
| Live boot's words | `quiet threadirqs splasht nosplash` | `quiet splasht nosplash` |
| Network | ConnMan 1.44-3. No NetworkManager | NetworkManager |
| ufw | installed, **off** (`ENABLED=no`) | on |
| SSH | openssh-client only | the same |
| zram | `PERCENT=50` in the image. The unit `zramswap.service` is masked (`/dev/null`), so under systemd zram stays off, whatever the installer writes. The rehearsal showed it | on, by the init script |
| Units for a live session | `live-*.service` and `persist-autosave` are enabled. `live-setup` has a condition on `/live/linux` | not looked at |
| Login | LightDM, `autologin-user=demo`. The live user is `demo`, uid 1000 | the same |
| 12-hour clock | the skel's `xfce4-panel.xml` has no `%H`, so the installer's edit changes nothing | changes one line |
| Files missing from the image | `/etc/default/rcS`, `/etc/papersize`, `/etc/defaultdomain` | not looked at |
| Modules built by dkms | `broadcom-sta` (`wl.ko.zst`), with `mok.key` | more |
| Size | 331,065 inodes, 10.6 GiB of files | 285,000 paths |

**The layout for the tests is the installer's own encrypted default, with the
slider untouched at 100 %:** an ESP of 256 MiB, a plain ext4 `/boot` of 1024
MiB, and one LUKS2 volume with ext4 `/`, `/home` inside it. crypttab has one
line, without a keyscript. MX has never been tested with that one (mx.md,
"Not covered").

Still not known: how AV Linux behaves with Secure Boot on (its kernel is
unsigned, so it shouldn't start), and its place on DistroWatch.

## What was made, what was shown, and what is still open

| File | What it does |
|---|---|
| `testvm/realworld/avlinux-bootstrap.sh` | Installs AV Linux from the rescue stick, as its installer does with "Encrypt" ticked. **It erases the disk whose serial it is given.** It refuses to start with Secure Boot on |
| `testvm/realworld/avlinux-bootstrap-qemu.sh` | The rehearsal: that installation in QEMU, then BackShot1's backup, wipe and restore |
| `testvm/make-avlinux.sh` | Makes the private guest `avlinux25luks` for HoltTest1. Not registered, not published |
| `holt/src/scenarios/avlinux.rs` | Four unit tests of bko-holt's dump and plan for this system |
| `bs-avlinux` in `rows.json` | BackShot1All's row, set aside (`waiting`) until the branch is merged into `main` and the user names a testbed |

bko-holt's own dump and load code is unchanged, so no restore's output changes.
Only a comment on the Debian 13 row was added.

Unit tests: the scripts' tests passed on the Mac and on Cinqcent on 2026-12-28.
bko-holt's whole suite passes after the merge 586b47edd (6,580 tests in its main
part). On 2026-12-28 `t2 self-test` wasn't green on the Mac, for two files this
branch doesn't touch: `test_ht1_programs.py` (the Mac's awk; it failed on `main`
too) and `test_console_launcher.py` (it hung, so it had no result).

### The rehearsal: passed on 2026-12-28

It ran on Cinqcent, with 11 GiB of RAM disk and 12 GiB of memory reserved.
bko-holt was built from 89bf06e5b with Rust 1.94.1.

**First run.** The installation and the boots passed, with 70 checks ok. Then
BackShot1's verify failed one check: `added: var/mail/mail`. The restore was
exact. The mail came from the source: anacron's cron.daily ran there between the
manifest and the end of the backup, and exim delivered its output to root's
mail. bs1-manifest now expects that mail (2265d7323). It doesn't check the text
of new mails. A missing mail still fails.

**Second run, of the backup, wipe and restore alone: PASS** (exit 0). The mail
came again and was accepted.

What the two runs showed:

1. The installation works from start to end, and fits in the memory. `/boot` is
   31 % full.
2. The system starts from the firmware's entry "AVL-MXe", and the passphrase
   opens the disk.
3. sshd, avahi-daemon, ConnMan, the display manager and cron are active. No unit
   failed, and ConnMan is online.
4. The ESP holds the files we expected, which are those MX's installer made.
5. zram is off, and the kernel's own words stand first in `/proc/cmdline`.

### The private guest: built on 2027-01-01

`make-avlinux.sh` made `avlinux25luks` on Cinqcent, and all its checks were ok.
The rescue image was `backotter-live-linux-dev.20261231.c81f22b-amd64.img`.

- The installation took 427 s. The guest takes 13 GiB on disk.
- The firmware booted `\EFI\AVL-MXe\shimx64.efi`.
- The initramfs asked for the passphrase on the serial port.
- root's SSH answered 25 s after power-on.

### HoltTest1 run avl1: PASS on 2027-01-01

It ran on Cinqcent in about 7.5 minutes. bko-holt was built from the merge
586b47edd (sha256 `8ec81854b944...`) with Rust 1.95.0. rustic-bko was round
rel23's.

| | Result |
|---|---|
| Files | 0 differences. 342 more come from the boot stage, and are expected |
| Dumps | 0 differences, 18 ignored, of 764 fields |
| Boot | The restored disk booted by itself, through the source's firmware entry "AVL-MXe" |
| Backup | 5.1 GiB |
| Peak use | 21.3 GiB of RAM disk, of 23 reserved, and 2.5 GiB of memory |

The 342 are bko-holt's own log (2), the rebuilt initramfs, GRUB's files in
`/boot/grub` and on the ESP, and folder times. Only one file's content changed:
the initramfs, `/boot/initrd.img-7.3.6-1-liquorix-amd64`.

The report is `cinqcent:/bkoscratch/holttest1d/avl1/avlinux25luks/report.txt`.
The run had `HT_NO_T2_ROW=1`, so Test2's ledger has no row for it.

### What is still open

1. **The user's approval of the restore's comparison**, in the report above.
2. **The BackShot1 run on a real testbed.** The user names the testbed and the
   disk's serial, since the run erases that disk. Somebody must type the
   passphrase once, at the first boot. So it needs a laptop: x13 or a100, not g3.
3. **A second firmware entry, "MX Linux".** If the firmware ever uses its
   fallback loader, such an entry may appear, since that is the name in the
   image's shim. Neither test showed this, so we don't know.

### Commands, for a repeat

First merge `origin/main` into the branch (clean merges only). Copy the
worktree to `~/backotter-work/avlinux-wt` on the host: never `sync-hosts.sh`
from this branch. Build bko-holt and rustic-bko from the commit under test.
Check with `ss` that ports 3067 and 3068 are free.

```
avlinux-bootstrap-qemu.sh TEST_IMG ISO TOOLS_DIR WORK_DIR [PORT]
make-avlinux.sh avlinux25luks ISO TEST_IMG WORK_DIR/avlinux25luks
```

Each runs under `cmp-run.sh --reserve 11 12`, with absolute paths. Only Chopin
and Cinqcent can take that.

HoltTest1 needs more RAM disk and less memory: `--reserve 23 4`, as measured in
run avl1. It finds the guest through `HT_GUEST_DIR`, whose last part must be
`avlinux25luks`. The scripts' own headers say the rest.

---

# The study of 2026-12-28, as written before the image was read

A study only: when it was written, no code had been changed, no image
downloaded and nothing run. The table above answers most of what it calls "not
confirmed". The user chose approach F, full support, over its recommendation.
What it says was never tested or looked at is as of that day: the tests above
have since covered the Liquorix kernel, systemd and the one LUKS volume.

**Recommendation: rely on the Debian 13 row, as MX Linux and antiX do, and
check that this is right. Don't add a row, a farm guest or a laptop run.**
bko-holt very probably accepts AV Linux today, because AV Linux is MX Linux
with other programs and another kernel, and MX's os-release is Debian 13's.
Nobody has looked at an AV Linux image to prove it. The check costs one
download of 4.8 GiB, which needs the user's OK. After it, one HoltTest with a
throwaway guest is worth its price, since it also covers the encrypted layout
that MX's installer makes by default, which we have never tested.

How sure each fact is:

- **Read:** read at the source on 2026-12-28.
- **Search:** seen only in a search engine's extract. The page itself refuses
  automated reading (MX's forum, DistroWatch).
- **Inferred:** follows from MX's code or image, not seen on AV Linux.
- **Not confirmed:** we don't know.

## 1. Facts

### The project

| What | Finding | How sure, source |
|---|---|---|
| Base | MX Linux 25 on Debian 13 "trixie" | Read: [A] |
| Maker | One person, Glen MacArthur ("GMaq"), who calls it "a spare time project", kept up since 2008. Members of the MX team help | Read: [A], [R25] |
| Editions | One image, 64-bit only. A sister system, **MX Moksha**, has the same maker, base, kernel and tools, and a smaller set of programs. The XLibre builds of 25.2 were stopped | Read: [A], [R253] |
| Releases | 25 on 2025-11-27, 25.1 on 2026-03-01, 25.2 on 2026-05-30, 25.3 on 2026-11-16. The image was replaced by 25.3.1 on 2026-12-04, with no announcement on the home page | Read: [R25], [R251], [R252], [R253], [D] |
| Release model | Fixed, on Debian stable. Packages update through apt. 25.3's new desktop needs a full reinstall. 25 to 25.2 can add the new "Main" repository | Read: [R253] |
| Older versions | 23 gets no further work from the maker | Read: [R25] |
| Desktop | Since 25.3 Xfce starts by default and Enlightenment 0.28.0 is a choice at login (LightDM) | Read: [R253] |
| Packages | apt and dpkg, from Debian, MX (with its "ahs" repository for new hardware) and, since 25.3, AV Linux's own repository. Also AppImages | Read: [A], [R253] |
| Kernel | Liquorix 7.3.4 in 25.3: a low-latency kernel with `threadirqs`. It isn't Debian's, and isn't described as a PREEMPT_RT kernel | Read: [R253], [A] |
| Network | ConnMan, not NetworkManager. The maker warns against installing NetworkManager | Read: [R253] |
| Size | The Register measured about 11 GB installed for version 25, without the swap file. The image has grown since, from 4.12 GB to 5.17 GB | Read: [Reg], [D] |

### How it identifies itself

**Not confirmed: no source shows AV Linux's own os-release.** This is what
points to Debian's text, unchanged:

1. MX 25.4's image has Debian's own os-release: `ID=debian`,
   `VERSION_ID="13"` (docs/design/mx.md, read from the image).
2. AV Linux is made with MX's own tool, MX-Snapshot, or something like it
   (inferred: its page advertises the tool for making your own version). For the
   name of a system, that tool writes `/etc/lsb-release` and
   `/etc/mx-version`. Its source has a step for each of them and none for
   os-release [Snap].
3. A user's system report from version 25 RC1 gives the system as
   `AVL_MXe-25_RC1_x64` and its base as "Debian GNU/Linux 13 (trixie)"
   (Search: MX's forum).

| File | Expected content | How sure |
|---|---|---|
| `/etc/os-release` | Debian 13's, unchanged | Inferred |
| `/etc/lsb-release` | A name of AV Linux's own, perhaps `DISTRIB_ID=AVL_MXe`, as in the image's name | Inferred |
| `/etc/mx-version` | Begins with `AVL_MXe-25` | Inferred from the report |

`/etc/lsb-release` can't be trusted for the release number. When MX's package
`mx-system` is updated it rewrites any `DISTRIB_RELEASE=25...` to MX's own
number, now 25.4 [Sys]. If AV Linux installs that package (likely, not
confirmed), its number would change to MX's.

### The installer and what it makes

AV Linux uses MX's installer (Read: [Reg], [R252]), which is minstall, from
gazelle-installer. docs/design/mx.md describes it step by step. The layouts
below come from its source, read at its newest commit of 2026-12-27 [Inst], and
from mx.md. Which version is on AV Linux's image, and with which settings, is
not confirmed.

| Choice | Layout |
|---|---|
| Whole disk, UEFI (default) | GPT, a 256 MiB ESP, ext4 `/` with `/home` in it |
| The same with "Encrypt" | The ESP, plain ext4 `/boot`, one LUKS2 volume with ext4 `/`. A second LUKS2 volume for `/home` only if the user moves the slider |
| Custom | The user picks partitions: ext2, ext3, ext4, f2fs, jfs, xfs or btrfs |
| btrfs | Only in a custom layout. The user adds each subvolume by hand, and the suggested names start with `@`. No snapshot tool is set up by the installer |
| LVM | The installer has no way to make it |
| Swap | A file, `/swap/swap`, and zram, or a swap partition in a custom layout |
| Older PCs | GRUB for BIOS too |

### Booting

| What | Finding | How sure |
|---|---|---|
| Boot loader | Debian's GRUB, installed by minstall | Inferred |
| EFI directory | **Not confirmed.** minstall names it after `ShortName` in its settings file, and the firmware's entry after `Name` [Inst]. MX's file has `MX` and `MX Linux` [Data]. A system based on MX is told to put its own copy in `/etc/gazelle-installer-data/`. So the directory is `EFI/MX` if AV Linux kept that value, else a name of its own | Not confirmed |
| `EFI/debian` | minstall also copies `grub.cfg` there, with no loader beside it | Inferred |
| Secure Boot | Must be off, very probably. MX's own editions with Liquorix don't support it, since that kernel isn't signed (Search: Linux Journal, MX's forum). AV Linux's pages don't mention it | Inferred |
| Initramfs | initramfs-tools, as MX | Inferred |
| Init | **systemd** by default, "on the live session and subsequent installs" (the maker's words for version 25, quoted by The Register) | Read: [Reg] |
| sysvinit as a second choice | MX offers both on one image again since 25.1. Whether AV Linux 25.3.1 does is not confirmed | Not confirmed |

### The image, if the user approves the download

| | |
|---|---|
| Name | `AVL_MXe-25.3.1-E-XFCE4_x64.iso` |
| Size | 5,166,333,952 bytes (4.8 GiB) |
| Official source | https://downloads.bandshed.net/AVL_MXe_25/ |
| sha256, as published beside it | `d53ee20c9b38c270080823f3463b8cd12043baa0745fd2ac82e1dd25aae30498` |
| Signature | A `.sig` file beside it. Key `5DBC090C710C87B3`, from keyserver.ubuntu.com, as the project's page says |

Neither the checksum nor the signature was checked, as there is no file to
check. The key's number and the image come from the same person's servers, so the
signature shows that the maker's key signed it, not who the maker is.

## 2. What bko-holt does with it today

**If its os-release is Debian 13's, bko-holt accepts it as "Debian 13".**
`check_supported()` in `holt/src/osrel.rs` looks at `ID` and the first number
of `VERSION_ID`, and `SUPPORTED` has `("debian", "13", "Debian 13")`. It doesn't
read `/etc/lsb-release` or `/etc/mx-version`. A comment on that row already says
that antiX 26 and VitruvianOS come in the same way.

If its os-release says anything else, bko-holt refuses it at the dump, before
anything is backed up or erased. That is safe, and a row would then be needed.

**The code doesn't tell MX apart either.** There is no "is this MX" test. The
names `MX` and `antiX` appear in `holt/src/load/commands.rs` in two places:

- a comment on `VENDOR_EFI_DIRS`, saying why `EFI/MX` isn't in that list of
  other systems' directories;
- the list in `maybe_vitruvian`, which stops a warning about VitruvianOS. It
  looks only at a `GRUB_DISTRIBUTOR` written out as plain text. MX computes
  that value from `/etc/lsb-release`, so the list has no effect on MX, nor on
  AV Linux if it kept MX's file.

So AV Linux loses nothing by not carrying MX's names.

### Is accepting it correct?

Reading the code says yes, for an ordinary install:

| Part | What load does | Risk for AV Linux |
|---|---|---|
| EFI directory | Uses the one in the firmware's boot entry, else the one on the ESP that holds a loader. Any name works | Low. A test already has a made-up name (`mine`) for Ubuntu, and `MX` for Debian. None has a made-up name for Debian |
| `EFI/debian` with only `grub.cfg` | Not counted as a loader directory | Low: MX has the same and passed |
| Initramfs | `update-initramfs -u -k all` in the restored system | Low, but never run with a Liquorix kernel |
| Init | Debian's path. Debian's own guests have systemd | Low |
| ext4, LUKS2, `/swap/swap`, zram | As on MX | Low |
| Secure Boot | Restores shim and GRUB. It doesn't sign a kernel | None new: AV Linux doesn't start with Secure Boot on, before or after |
| Messages | Call the system "Debian 13" | Could confuse a user. Nothing breaks |

### What is tested, and what isn't

Tested on MX, all PASS or accepted by the user:

- The farm guest `mx25`: MX 25.3 on a BIOS disk, sysvinit, no encryption.
- BackShot1 with MX 25.3 (2026-11-21) and 25.4 (2026-12-25): UEFI, sysvinit,
  **two** LUKS volumes.
- HoltTest1 of the private guest `mx254luks`, with the same layout.

Not tested, on MX or AV Linux:

- A Liquorix kernel. Nothing in the repository mentions one.
- An MX system with systemd as its init.
- The installer's own encrypted default, with **one** LUKS volume. mx.md says so.

### Two weak points on a disk shared with another system

Found by reading the code, not by a test. **Both concern MX as much as AV
Linux.** They come from one cause: the only name load knows for these systems is
`debian`.

1. **Started from another system's boot menu.** Say Ubuntu's boot entry
   started the computer and its menu listed AV Linux. `own_efi_dirs` finds no
   directory called `debian` with a loader, so it takes the entry's directory
   as this system's own. load would then write AV Linux's GRUB into
   `EFI/ubuntu`.
2. **No boot entry, and a real Debian on the same ESP.** `esp_bootloader_id`
   then picks `EFI/debian`, which is the other system's.

Both need two Linux systems on one ESP. With only Windows beside it, the entry
that started AV Linux is its own, and it is used. This is work of its own, not
part of supporting AV Linux.

## 3. Benefits and drawbacks

**Benefits**

- People who make music and video have large, costly-to-rebuild systems: many
  plugins, settings and projects. They gain from a whole-machine backup.
- It is on the user's list from DistroWatch's top 100. Its exact place is
  not confirmed: extracts of its page from 2026-05-31 give figures that
  disagree. DistroWatch counts visits to its own pages, not users.
- The check also tells us about **MX's** AHS edition, which has a Liquorix
  kernel as well, and about MX with systemd and MX's encrypted default. MX has
  many more users than AV Linux. MX Moksha comes along for nothing.

**Drawbacks**

- **One maintainer, in spare time.** He writes that 25.3 was delayed by events in
  his family. If he stops, there is no AV Linux.
- **Deep changes in small releases.** 25.3 changed the default desktop, renamed
  dozens of packages and added a repository. Little of that touches booting.
- **Trust.** The image, its checksum and the repository are on one person's
  server, and some packages are built by him. The image includes a demo of a
  commercial program (Reaper). Nothing suspicious was found. Treat the image as
  any third party's: test guests only, and don't publish copies of it.
- **It teaches little that is new.** Beyond the three gaps above, a restore of AV
  Linux is a restore of MX with more files.

## 4. Costs

What similar systems took, from their documents and the repository's history:

| System | What it took |
|---|---|
| MX 25.4 | 2 days (24 and 25 December). About 4,800 added lines in the files named after it: scripts, tests and document. `holt/src` needed no change to accept it. One later change, to three file modes, helps every system |
| antiX 26 | A comment on the Debian 13 row, one scenario (`scenarios/antix.rs`), a bootstrap and a document of 558 lines |
| LMDE 7 | 2 days (26 and 27 December): a row, a bootstrap of 1,003 lines, its rehearsal, a guest and a laptop run |
| Peppermint, Sparky | A row, a registered guest, a bootstrap of about 1,150 lines each, and a laptop run |

Estimates for AV Linux. MX's numbers are scaled up, because AV Linux takes
about 11 GB or more where the MX guest's disk is 8.2 GiB:

| | Check the image | + one private HoltTest | + a farm guest | + a laptop run (BackShot1) |
|---|---|---|---|---|
| Code in `holt/src` | A comment | The same, and a small scenario | The same | The same |
| Scripts and tests | None | 200 to 500 lines, by making MX's scripts take a second image | 100 to 300 more | 200 to 600 more, mostly rules for files that change at each login |
| Farm disk | 5 GiB for the image | 13 to 18 GiB more, deleted afterwards | 13 to 18 GiB for good, on each host that has it | None |
| Farm time | Minutes | About 1 hour in all, reruns included. One HoltTest is 10 to 15 minutes | About 30 guest-minutes in each full run (MX: 19) | About 1 hour on a testbed |
| RAM disk | None | 18 to 26 GiB at the peak. MX's took 15.8, LMDE's 11.6. Too much for a small host, perhaps | The same | None |
| Working time (a Claude session, waits included) | Under an hour | About half a day | 1 day | 1 to 2 days, and someone at the machine |
| Upkeep a year | Almost none: read the image again at each new Debian base | The same | 4 image updates or so, and failures to look into | The same, and a rerun now and then |

**When Debian 14 is stable**, AV Linux will move to it, by its own time. MX's
and AV Linux's os-release will then say 14. bko-holt has no row for
`VERSION_ID` 14 yet: it takes Debian 14 only while it is in testing. So this
work comes with Debian's and MX's, and costs AV Linux nothing extra.

## 5. Approaches

| | For | Against |
|---|---|---|
| **A. Say nothing** | Free | bko-holt accepts a system that nobody has looked at. That is today's state |
| **B. Refuse it** (by its name in lsb-release) | Honest if we never test it | Needs new code to refuse something that very probably works. antiX and MX are accepted on the same terms |
| **C. Rely on Debian 13's row, check the image, write it down** | Turns "very probably" into a fact, for one download | Proves nothing about a restore |
| **D. C, then one private HoltTest** (recommended) | Proves a restore boots, with the three things never tested on MX | About half a day. The user must approve the restore's comparison |
| **E. D, and a registered guest** | Finds later faults | About 30 guest-minutes in each full run, for little that `mx25` doesn't show |
| **F. Full support, with BackShot1** | The full gate of docs/os-branches.md | 1 to 2 days and a testbed, for a system whose parent passed twice |

"A row only" isn't a choice of its own. bko-holt looks at `ID` and
`VERSION_ID`, and Debian 13's row already has AV Linux's. A row would be needed
only if the image shows another os-release.

### Recommendation: D, stopping after C if the user prefers

- It answers the question that matters: is what bko-holt already does right?
- The parent has passed two laptop runs, so another adds little.
- The test isn't spent on AV Linux alone. It covers MX's encrypted default.
- "Accepted as Debian 13, one restore tested" is then what we may claim. "Supported"
  in the sense of docs/os-branches.md also needs the laptop run.

### Steps, in order

1. The user approves the download. Fetch the image, and check its size, sha256
   and signature.
2. Read it without starting it, as was done for MX: `os-release`, `lsb-release`,
   `mx-version`, minstall's version and settings (`ShortName` above all), the
   init, the kernel and its initramfs, `/etc/default/grub`, and shim. Write the
   results in this document.
3. **Decide by the os-release.** Debian 13's: go on, no row. Anything else: stop
   and ask, since a row makes it a new system with the full gate.
4. Add AV Linux to the comment on the Debian 13 row. Add a small unit test: a
   `debian` whose loader is in AV Linux's directory gets GRUB there.
5. Build a private guest from the image: UEFI, systemd, Liquorix, "Encrypt"
   ticked and nothing else changed. Don't register it.
6. Run HoltTest1 on it. Show the user the comparison.
7. Record the result here, and delete the guest and the image.

If step 6 finds a fault in load, it is probably MX's fault too, and is fixed
there.

### Decisions for the user

1. **May we download the image** (4.8 GiB, details above)? Without it, stop here:
   the document stands and nothing changes.
2. **How far: C or D?** D is recommended.
3. **What do we call it in public?** Proposed: "AV Linux 25 works as Debian 13",
   and not in the list of supported systems, unless it passes BackShot1.
4. **Fix the two weak points on a shared ESP?** They concern MX, which we do
   support. A fix changes what a restore writes, so it needs the user's approval
   and a comparison. The first step would be a test that shows them.

## Not confirmed

1. AV Linux's os-release, lsb-release and `/etc/mx-version`.
2. The name of its directory under `EFI/`, and of its boot entry.
3. Whether sysvinit is on the image as a second choice.
4. Whether shim and the signed GRUB are on it, and how it behaves with Secure
   Boot on.
5. minstall's version and AV Linux's settings for it, encryption included.
6. The installed size of 25.3.1.
7. Its place on DistroWatch, and how many people use it.

## Sources

All read on 2026-12-28.

- [A] AV Linux's page: https://www.bandshed.net/avlinux/
- [D] The download directory, its `.sha256` file and the image's size as the
  server gives it: https://downloads.bandshed.net/AVL_MXe_25/
- [R25], [R251], [R252], [R253] The release announcements:
  https://www.bandshed.net/2025/11/27/av-linux-and-mx-moksha-25-released/,
  https://www.bandshed.net/2026/03/01/av-linux-and-mx-moksha-25-1-released/,
  https://www.bandshed.net/2026/05/30/av-linux-and-mx-moksha-25-2-released/,
  https://www.bandshed.net/2026/11/16/av-linux-and-mx-moksha-25-3-released/
- [Reg] The Register's review of version 25, 2025-12-02:
  https://www.theregister.com/2025/12/02/av_linux_25/
- [Inst] The installer's source, `bootman.cpp`, `partman.cpp`, `autopart.cpp`
  and `minstall.cpp`, at commit `6f5ed8cd7891` (2026-12-27):
  https://github.com/gazelle-installer/gazelle-installer
- [Data] MX's settings for it, `installer.conf`, 26.12.01mx25 (2026-12-07):
  https://github.com/MX-Linux/gazelle-installer-data-mx
- [Snap] MX-Snapshot's source, `settings.cpp` and `work.cpp`:
  https://github.com/MX-Linux/mx-snapshot
- [Sys] `debian/postinst` of mx-system: https://github.com/MX-Linux/mx-system
- Search extracts only: MX's forum (threads 85942 and 84634), DistroWatch's
  page for AV Linux, Linux Journal on MX 25
  (https://www.linuxjournal.com/content/mx-linux-25-infinity-arrives-debian-13-trixie-base-modern-tools-fresh-installer).
- In this repository: docs/design/mx.md, antix.md, lmde.md, peppermint.md,
  sparky.md, docs/os-branches.md, `holt/src/osrel.rs`,
  `holt/src/load/commands.rs` and its tests, `testvm/test2/estimates.tsv`.
