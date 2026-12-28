# Vendefoul Wolf 6: support, and the study before it

## Status

2026-12-28, branch `os/vendefoul` (docs/os-branches.md).

- **Decision.** The study in the second half of this document recommended
  refusing Vendefoul Wolf. The user decided the same day to support it: the
  study's approach D, one edition through the full gate.
- **Tested image.** The Bspwm edition of 2026-05-31,
  `VendefoulWolf-Bspwm-20260531_1352.iso`. No other edition was read.
- **Layout.** Plain ext4 on UEFI first, with Secure Boot off. An encrypted
  install comes after it.
- **State.** The image was read, and both its installers were tried in a VM. The
  install script, its QEMU rehearsal, bko-holt's row and the tests are written.
- **Rehearsal: PASS**, 2026-12-28, on Cage, at the first run ("The rehearsal").
- **Not tested.** Nobody has backed up or restored a Vendefoul Wolf system. No real
  machine and no encrypted install has been tried.
- **Pause.** No restore test of any kind runs before the user says so. That
  covers HoltTest, BackShot1 and the rehearsal's second half.
- **GRUB's place: decided and made**, 2026-12-28. Load puts GRUB in `EFI/BOOT`
  as the installer does, and never writes over another system's without saying so
  ("Decided: GRUB's directory"). Only unit tests have run on it.

# The support work

## Sources and checksums

| | |
|---|---|
| Image | `VendefoulWolf-Bspwm-20260531_1352.iso`, 2,282,766,336 bytes |
| SHA-256 | `4d60cd37fbba255eeb68d472d91ce4cf04cd851af0b792b83e8b32a01c195cbb`, the same as DistroScope's |
| MD5 | `b6daeedfdc2bd6984878cdc17ba65c48`, the same as SourceForge's |
| Signature | None exists. The sums show that the download is intact, not who made it |
| Download | https://sourceforge.net/projects/vendefoul-wolf-linux/files/, folder `Vendefoul Wolf Excalibur/Bspwm` |
| Kept | Cinqcent, `/bkoscratch/rebuild-inputs/vendefoul/` |

The install script checks the image's size and SHA-256. It also checks the seven
files below, which it replays or runs, and stops if one differs (`PINS`).

| File in the image | SHA-256 |
|---|---|
| `usr/bin/refractainstaller-yad` | `e5bb41af447125cfb785b6ec3cc0c3a4c998ecc2f15d081b297054d61b9b2f27` |
| `etc/refractainstaller.conf` | `0fcd3099d035d5b64517b679af3e1c937fc8f7aa36ed68f2258f206d3e92aa23` |
| `usr/lib/refractainstaller/installer_exclude.list` | `84a6a0ecce0953414c8d7e6520ebddbb8fd2982cf09479f71caac13414afcfc1` |
| `usr/lib/refractainstaller/inittab.debian` | `315a4cafacf570eab089031d81e872ae71302b4298071b85a11b8872569b6c17` |
| `usr/lib/refractainstaller/pre-install/loc-timezn.sh` | `0f013fe4a78f7c3af0e2ef5df23a9755d27e65eb50ec64b762926814465a8689` |
| `usr/lib/refractainstaller/post-install/cleanup-install.sh` | `76d975f2c25d16b5278b4fbe81e12c0c3b954f4f3b60987b02d090d7eef321a2` |
| `usr/lib/refractainstaller/post-install/vendefoul-cleanup.sh` | `9a73ec4e948556649b546c7ac3d3e576bf11e4aeb9f85b9f06ca08ccaf86196d` |

Lupinus was read too, but isn't used: `usr/local/bin/lupinus.py`, SHA-256
`ee6c8d695ebb9018655b858de9edf6446cff1a59b5acb139a2c15d83916e8bc1`.

### The package sources

The image has three (read in `/etc/apt`):

| Source | Signed? |
|---|---|
| `http://deb.devuan.org/merged`, `excalibur` with its security and updates | Yes |
| `https://xlibre-debian.github.io/devuan/` | Yes, by its own key |
| `http://apt.fury.io/vendefoulwolf/`, with `[trusted=yes]` | **No** |

**The third is a risk for everyone who uses this system.** It is the project's
own source, over plain HTTP, and `[trusted=yes]` makes apt accept its packages
without a signature. Someone who can change the network traffic can put in a
package of their own, and apt installs it as root.

- Our install script downloads and upgrades nothing, so it never asks this source.
- A restore should bring the source back as it was, like any other file.
- A later step that runs apt on the installed system would ask it.

## What the image is

Read in the image, unless marked.

| Item | Value |
|---|---|
| os-release | `ID=vendefoul`, `VERSION_ID="6"`, `VERSION_CODENAME="excalibur"`, `ID_LIKE=debian`, `NAME="VendefoulWolf Bspwm GNU/Linux"` |
| Base | Devuan 6: base-files 13.8, `/etc/devuan_version` says `excalibur`, `/etc/debian_version` says `13.5` |
| Init | sysvinit's `init` (runlevel 2) with OpenRC 0.56, eudev and elogind |
| Kernel | `6.18.32-vendefoul`, the project's own, **unsigned**. So Secure Boot must be off |
| Initramfs | initramfs-tools 0.148.4, no dracut. The image's initrd is a live one, 95 MB |
| `/boot/vmlinuz`, `/boot/initrd.img` | Links to a kernel that is gone (6.18.29). GRUB doesn't use them |
| GRUB | 2.12. `grub-pc` is installed and `grub-efi-amd64` isn't; `grub-efi-amd64-bin`, the signed GRUB and shim are |
| Encryption | `cryptsetup` 2.7.5 is installed. `cryptsetup-initramfs` and `lvm2` **aren't** |
| Network | `openssh-server` and `avahi-daemon`, both in OpenRC's default runlevel |
| Live user | `lobo`, user ID 1000 |
| Installed size | About 6.3 GB (seen in the VM) |

## The installers

### Why Refracta and not Lupinus

The image has two graphical installers. Lupinus 2.0.4 is the project's own.
Refracta 9.7.0 (`refractainstaller-yad`) comes from Devuan's community, and the
project changed it. Lupinus has a button that starts it.

**A UEFI install by Lupinus doesn't start by itself.** Both installers were
tried on 2026-12-28 on Cinqcent, in QEMU with UEFI firmware. Each had a blank
20 GiB disk. Each disk then started alone, with an empty store of firmware
settings.

| | Lupinus | Refracta's steps |
|---|---|---|
| What ran | Its own `install()`, with a stand-in for the windows | The disk, copy and GRUB commands, typed in a script |
| `grub-install` | `--target=x86_64-efi --efi-directory=/boot/efi` | `--bootloader-id=vendefoul --removable --recheck` |
| On the EFI partition | `EFI/vendefoulwolf` only | `EFI/BOOT` only |
| Firmware boot entry | None: "EFI variables cannot be set on this system" | None |
| The disk alone | **Doesn't start:** "No bootable option or device was found" | **Starts to the desktop** |

Lupinus doesn't give the new system access to the firmware's settings, so GRUB
can't add a boot entry. It also puts nothing in `EFI/BOOT`, where firmware
looks when it has no entry. A person can probably still start such a disk by
choosing the file in the firmware's menu (not tried).

Lupinus has two more faults (read in its code):

- It names partitions by adding `1` and `2` to the disk's name. NVMe disks need
  `p1` and `p2`, so an install on one can't work.
- It has code for encryption, but never makes the checkbox that turns it on.

The project's change to Refracta is what makes the disk start. Its comment says
that the original ran a bare `grub-install`, with no boot entry and no
fallback. Shim starts the signed GRUB in `EFI/BOOT`, and GRUB finds its small
`grub.cfg` beside itself. Nothing of ours was added for this.

**What the trial didn't show.** It didn't run Refracta's own script. It left out
the swap file, the renamed user, the host name, the passwords and the
post-install scripts. It used a SATA disk.

### The layout

Refracta leaves the partitioning to the person. These are our choices:

| Part | Size | Content |
|---|---|---|
| 1 | 512 MiB, from 1 MiB | EFI partition, FAT32, at `/boot/efi` |
| 2 | The rest, but for the last MiB | ext4, `/`, with `/boot` inside |

- GPT. No separate `/home` or `/boot`, and no swap partition.
- `/swapfile`, 256 MiB, which is Refracta's default.
- `/etc/fstab`, with tabs between the fields:

  ```
  UUID=<root>  /          ext4  defaults,noatime  0  1
  /swapfile    none       swap  sw                0  0
  UUID=<ESP>   /boot/efi  vfat  umask=0077        0  1
  ```

- `EFI/BOOT` holds `BOOTX64.EFI` (shim), `grubx64.efi`, `mmx64.efi`,
  `BOOTX64.CSV` and `grub.cfg`. There is no other directory, and no boot entry.

## How the script replays it

`testvm/realworld/vendefoul-bootstrap.sh SERIAL ISO KEYS_DIR HOSTNAME`, as root
on the rescue stick, started by UEFI. It erases the one disk with that serial.
It ends with `BKO-VENDEFOUL-INSTALL-OK`.

The image's live system runs under a RAM overlay. The script enters it and runs
Refracta's commands there one by one, in Refracta's order:

1. live-config, for the parts that reach the disk. A real live session has been
   through it before the installer copies the system.
2. The time zone (Europe/Paris) and the locale (`en_US.UTF-8`).
3. The disk: wipe, partition, format.
4. The copy: `rsync -avX`, with the image's own list of files to leave out.
5. `/dev`'s basic entries, the swap file, `/etc/fstab`, sshd's password setting.
6. `grub-install --bootloader-id=vendefoul --removable --recheck`, then `update-grub`.
7. The host name; `lobo` renamed to `tester`, without sudo; no automatic login;
   new passwords for root and `tester`.
8. The image's two post-install scripts, unchanged. One removes Lupinus.

For BackShot1 only, it then adds root's SSH key, a rule that root logs in by key
only, and the fixed host key. At the end it checks the result.

**Why not run Refracta itself**, with a stand-in for its windows:

- It asks for the time zone, locale and keyboard in other windows, which a
  stand-in can't answer.
- It goes on after most errors, so a failed copy could end in "Installation
  complete".
- It ends with `rm -rf /target` after a lazy unmount. If that unmount failed, the
  `rm` could reach the rescue system's own `/dev` and `/sys`.
- It puts passwords on command lines and logs its commands.

### Where the script differs from a person's install

- The disk is taken apart and wiped first.
- No live session ran, so its logs and the desktop's files in the user's home
  are missing. So are live-config's records of the parts that weren't run.
- `/etc/resolv.conf` is the image's, until NetworkManager rewrites it at the
  first start.
- The keyboard package isn't configured again. Its settings stay the same.
- os-prober is off while `update-grub` runs. Otherwise the menu would list the
  stick and other disks.
- The kernel that runs the install is the rescue system's.
- A failed command stops the run, but for one step in renaming the user.

### Oddities kept on purpose

- An unencrypted install keeps the image's live initrd.
- The copy doesn't keep hard links: linked files become separate files.
- The broken links in `/boot` stay, and so do live-boot, live-config and Refracta.

## The rehearsal

`testvm/realworld/vendefoul-bootstrap-qemu.sh TEST_IMG ISO WORK_DIR [PORT]`. It
starts a VM four times:

| Start | What it must show |
|---|---|
| rescue | Three wrong disks are refused and nothing changes. Then the install. No mount or loop device is left, and the firmware's entries are as before |
| alone | The disk starts with empty firmware settings. Then the checks of the system: disk, `fstab`, swap, users, services, login screen |
| adopt | BackShot1's `bs1-adopt` runs twice, and the second run changes nothing |
| rescue again | The disk and the boot loader are unchanged, and `e2fsck` finds no fault |

- Run it on a farm host as `m`, with absolute paths. The room to reserve is an
  estimate: 6 GiB of disk and 12 GiB of memory.

  ```
  WEAR_TAG=vendefoul:rehearse DISK_DIR=/bkoscratch/vendefoul-wt/rehearse \
    cmp-run.sh --reserve 6 12 .../vendefoul-bootstrap-qemu.sh TEST_IMG ISO /mnt/bko-ram/vendefoul-wt
  ```

- A service that isn't started fails the run. One that can't start in QEMU may be
  listed in `PLAIN_DOWN`, but only after a plain install shows the same. The list
  is empty, and the first run needed nothing in it.
- Some of Devuan's service scripts report success although their program didn't
  start. The rehearsal can't see that. It prints the boot log's error lines to read.
- Someone must look at the last screenshot: the script checks that the login
  screen's programs run, not what they draw.
- **First run: PASS** (2026-12-28, Cage, `da7ea98b5`, rescue image
  `dev.20261228.a155ae9`, about 4 minutes). The install took 65 s. The disk started
  alone from `EFI/BOOT` with empty firmware settings, and root's SSH answered after
  27 s. Every service was started. The last screenshot shows the login screen. The
  boot log's one error line is from `saned`: "bind failed: Address already in use".
  The records are on Cage, in `/bkoscratch/vendefoul-wt/rehearse1-pass`.
- **The second half is off.** `VENDEFOUL_BS1=TOOLS_DIR` turns on a backup, a wipe
  and a restore. Don't set it before the user's go-ahead.

## What bko-holt needs

**Done:**

- One row in `holt/src/osrel.rs`: `vendefoul`, `6`, "Vendefoul Wolf 6". SonicDE's
  spelling is refused, and so is any version but 6.
- A scenario with tests: `holt/src/scenarios/vendefoul.rs`.
- The lines in `holt/README.md`, `mondo/tests/matrix.tsv` and
  docs/design/mondo-testing.md.

- Load's GRUB step for this system, shared with Peppermint OS ("Decided: GRUB's
  directory"). It changes what a restore writes for Vendefoul Wolf only. Every
  other system's plan is unchanged.

Before the row, dump and load refused this system.

**What load plans for the plain install** (from the scenario; no restore ran):

1. It makes both file systems with their old UUIDs. So `/etc/fstab` and the small
   `grub.cfg` in `EFI/BOOT` stay right.
2. `update-initramfs -u -k all`. This replaces the image's live initrd, so its
   size will differ from the source's.
3. `grub-install ... --bootloader-id=vendefoul --removable --no-nvram`, as
   Refracta runs it.
4. A check that `EFI/BOOT/BOOTX64.EFI` is now the restored system's own loader.
5. `grub-mkconfig`, with os-prober off.

So the restored disk should start from `EFI/BOOT` as the source did (by reading).

### Decided: GRUB's directory

**The problem.** The source has GRUB in `EFI/BOOT` only. Load looked for a
directory of the system's own, found none, and fell back to the name "debian". So
it added an `EFI/debian` that the source didn't have. On an EFI partition shared
with Debian or Ubuntu it wrote over that system's GRUB, with no warning.

**The decision** (user, 2026-12-28): load may use Peppermint OS's step
(`holt/src/load/peppermint.rs`) for Vendefoul Wolf. The step repeats the
installer's `grub-install --removable`. It counts `EFI/vendefoul` and
`EFI/vendefoulwolf` as this system's own directories, and refuses where it would
write into another system's. In the source the decision is marked
`DECISION(vendefoul-grub-removable)`.

| Source, on UEFI | What load does now |
|---|---|
| By Refracta, alone or with Windows | Puts GRUB back in `EFI/BOOT`. No `EFI/debian` |
| By Lupinus, alone or with Windows's files | Puts GRUB back in `EFI/vendefoulwolf`, as before. The restored disk doesn't start by itself, as the source didn't |
| By Lupinus, where Windows's boot entry comes before Vendefoul Wolf's, or is the only one | Refuses. Before, GRUB went into `EFI/Microsoft` (by reading) |
| By both, Lupinus first | Puts GRUB back in `EFI/vendefoulwolf`. `EFI/BOOT`, which starts the disk, comes back from the backup as it was |
| Either, with another Linux's GRUB directory on the same EFI partition | Refuses, unless GRUB is sure to go in this system's own directory |
| Either, with only a boot entry for another Linux: a leftover, or that system on another disk in the dump | The same |
| By Refracta, where `EFI/BOOT` holds a copy of another system's loader, or lacks GRUB's small `grub.cfg` | Refuses |
| No `EFI/BOOT/BOOTX64.EFI` and no directory of this system's own, with or without Windows | Refuses. Otherwise GRUB would go into a new `EFI/debian`, or into `EFI/Microsoft` if Windows has a boot entry |

GRUB is sure to go in its own directory in two cases:

- That directory's boot entry ranks first. The entry that started the source
  ranks above the boot order. An entry that names no directory, such as the
  firmware's own for the disk, doesn't count. So after putting the entry first,
  restart from it before you dump again.
- No boot entry names a directory, and load picks this system's. It does so
  beside a Debian whose shim or GRUB is the same file, byte for byte.

The refusals say what to do. If the other system is gone, delete its directory
and boot entries. If it is on another disk, leave that disk out of the dump with
`--exclude-disk`.

Two limits:

- If a person set `GRUB_DISTRIBUTOR` to a fixed name, load doesn't count that
  directory as this system's. It then refuses. Otherwise "Debian" would make a
  real Debian's directory this system's.
- If two systems both have GRUB in `EFI/BOOT` only, the last one installed is
  there. Load can't see that. Peppermint's step has the same limit.

The tests are in `holt/src/scenarios/vendefoul.rs`. No restore has run with this
step. HoltTest has yet to show that the files match (the fsmeta/judge comparison).

## Unverified assumptions

(The rehearsal settled three: live-config works in the entered live system, the
replayed install starts from NVMe, and every service starts in QEMU.)

- Firmware on a real machine starts `EFI/BOOT` with no boot entry. Only QEMU's
  was seen to.
- `update-initramfs` works in a restore. In this image it is live-tools' wrapper,
  which does nothing and reports success when the running system's command line
  has `boot=live`. Our rescue image uses casper, so it should work. From a Debian
  Live rescue, the step would be skipped without a word.
- The system started through shim leaves shim's variable `MokListRT`. The
  scenario has it; check it against the first real dump.
- The os-release text stays. No later version was looked at. If an update of
  `base-files` puts Devuan's text back, bko-holt takes the system as Devuan 6.
- A later image that says `vendefoul` and `6` is like this one. bko-holt accepts it,
  even if it is built on Devuan 7's packages.
- An encrypted install starts (below).

## What is left

In this order:

1. **Rehearse** the plain install in QEMU: done, PASS.
2. **GRUB's directory:** decided and made. **Pause** until the user says that
   HoltTest may run.
3. **HoltTest** of the plain layout, with a private guest. It is the first restore
   to use the new GRUB step. The user approves the comparison.
4. **The encrypted round**, with its own script changes, rehearsal, scenario and
   HoltTest. The script's header names the four places to change. Refracta makes one
   of two forms:

   | | `/boot` | Root | Who asks for the passphrase |
   |---|---|---|---|
   | a | Separate, not encrypted | LUKS2 | The initramfs, once |
   | b | Inside the root | LUKS1 | GRUB, then the initramfs |

   - **It probably doesn't start as installed (inferred).** The image lacks
     `cryptsetup-initramfs`, so nothing in the initramfs would open the root. We may
     have to add that package, as for Peppermint OS. That would differ from the
     installer, so it needs the user's agreement.
   - Load doesn't warn when that package is missing.
   - Form a should fit BackShot1's hands-free runs. Form b needs a person to type.
5. **BackShot1** on a testbed and a disk serial that the user confirms.
6. **The records:** the rows in docs/design/bs1-all.md and
   `testvm/realworld/backshot1/bs1-all/rows.json`, and a memory note. Then "ready
   to merge".

# The study, made before the image was read

2026-12-28. It is kept for its facts about the project and its reasons. No code
had been written, no image downloaded, and nothing had run on a test machine.
**Notes that start with "Image:" were added later the same day**, where the Bspwm
image showed something else or settled a doubt. They say nothing about the other
editions.

## In short

**Recommendation: don't support it now. Leave bko-holt refusing it, and look
again if one of the conditions in "When to look again" is met.** The user decided
otherwise ("Status").

- It is Devuan 6 with OpenRC, an own kernel, and the XLibre display server.
- For the two editions whose os-release text we have, it does **not** keep
  Devuan's name. bko-holt refused both when this was written. The refusal was
  correct, because nobody had tested a restore.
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
- **Image:** Bspwm's four fields are as DistroScope says, and `ID_LIKE=debian`.
- **Not confirmed:** SonicDE's `ID_LIKE`, and every field of the other editions.
  Those may still say `ID=devuan`.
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

The version of Lupinus went from 2.0.4 in May to 4.0.2 in December. No published
source code was found for it.

**Image:** Lupinus 2.0.4 is a Python script, so it could be read. On UEFI it makes
a 512 MiB EFI partition and an ext4 root, and no swap at all. It has code for LUKS
that a person can't reach. December's 4.0.2 was not read.

What Refracta does (Source, `refractainstaller-yad`, branch `suites/unstable`).
**Image:** the project changed this script; only the point about GRUB below differs
in what matters here.

- It copies the running live system with `rsync -avX`.
- `/etc/fstab`: UUIDs, `defaults,noatime`; the EFI partition at `/boot/efi`
  with `umask=0077`.
- An encrypted root with `/boot` inside is LUKS1, and it sets
  `GRUB_ENABLE_CRYPTODISK=y`. With a separate `/boot`, it is
  cryptsetup's default, LUKS2.
- `/etc/crypttab`: `root_fs UUID=… none luks`. There is no key file, so
  a LUKS1 system asks for the passphrase twice.
- GRUB: plain `grub-install`, then `update-grub`. **Image: wrong for this one.** On
  UEFI it runs `grub-install --bootloader-id=vendefoul --removable --recheck`.

**An encrypted install may not start (inferred).** The initramfs needs the
package `cryptsetup-initramfs` to open the root. Only Trinity's list has
it. Refracta doesn't install it. Peppermint had the same fault, and there the
encrypted install did not start until we added the package. **Image:** the package
is indeed missing. An encrypted install wasn't tried.

### Boot and system

| Item | Value | How sure |
|---|---|---|
| Boot loader | GRUB, for BIOS and UEFI | Index |
| EFI directory | Probably `EFI/vendefoul` (SonicDE) or `EFI/vendefoulwolf` (Bspwm): `grub-install` uses the first word of the system's name. **Image:** `EFI/vendefoulwolf` by Lupinus, but `EFI/BOOT` only by Refracta | Inferred, from Debian's default settings; Bspwm seen in a VM |
| Secure Boot | The images have shim and Debian's signed GRUB. But the project's kernel is its own build, and no signing key for it was found. So the installed system probably doesn't start with Secure Boot on. **Image:** the kernel is unsigned | Index for the packages; the rest inferred |
| Initramfs | initramfs-tools | Index |
| Init | OpenRC on top of sysvinit's PID 1 (`sysvinit-core` and `openrc`), with eudev and elogind. A tool changes the init system afterwards | Index, Project |
| Packages | apt and dpkg; an own repository; Flatpak and AppImage tools | Project, Index |
| Kernel | An own build (`7.4.0-vendefoul`) in SonicDE, and in Bspwm (**Image:** `6.18.32-vendefoul`); Debian's 6.12 in Xfce, Cinnamon, Katana, LXQt and IceWM. A tool, Aconita, swaps kernels | Index, Project |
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
  `1234` for root. Whether any stay after an install is not confirmed. **Image:**
  Refracta keeps one only if the person ticks "Use current password".
- **Image: an unsigned package source** over plain HTTP ("The package sources").
- **A lookalike site.** The project's X account warned about a `.com` domain
  that isn't its own. Only `vendefoul-wolf-linux.sourceforge.io` is official.
- It ships a tool that resets Windows passwords.

## 2. What bko-holt did with it before the branch

`check_supported()` in `holt/src/osrel.rs` matches `ID` exactly, with upper and
lower case, and then the part of `VERSION_ID` before the first dot. It never
uses `ID_LIKE`. `load` makes the same check on the backup's description
(`holt/src/load/layout.rs`).

| The system says | Before the branch |
|---|---|
| `ID=vendefoul`, `VERSION_ID=6` (Bspwm) | **Refused**, by its name. On the branch: **accepted** |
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
| EFI directory | The guest is BIOS. The unit tests cover `EFI/debian` and `EFI/devuan` | Its own | Mostly covered: load uses the firmware entry, or the only directory there. With several systems on one EFI partition and no entry, `EFI/vendefoulwolf` matches neither the ID nor a known name, so load could choose wrongly. **Image: worse than this**, now fixed: see "Decided: GRUB's directory" |
| Kernel | Debian's | Often its own | It is restored as files and `update-initramfs` runs on it. Not tested |
| Encrypted root | LUKS2 with LVM | LUKS1 or LUKS2 by Refracta | The general LUKS code covers both forms. Not tested here |
| Swap file | Not in our tests of Devuan | Refracta's default | Covered elsewhere, for example Mint 27 |
| Versions | Devuan 6 | Devuan 7's in SonicDE | Close to Debian 14, which is supported. Not tested without systemd |

No part was found that needs a new kind of restore step. **Image:** `EFI/BOOT` alone
needs one that load had for Peppermint only; it now covers this system too.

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

### Recommendation: A (the user chose D)

1. **The name can't be relied on.** bko-holt's check is only as good as the
   os-release text, and this project's text changes between images.
2. **The version can't be relied on either.** "Excalibur" means Devuan 6 in one
   image and mostly Devuan 7 in another.
3. **Little to learn.** OpenRC, Devuan 6, runit and LUKS1 are already tested.
4. **The refusal is honest.** It comes before the backup, and names the system.
5. **Better use of the time.** Work on Devuan 7 would help every system
   built on it, and it has signed sources.

**What we could tell users then:** "BackOtter doesn't support Vendefoul Wolf. It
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

For D, which the user chose. "What is left" has the current list:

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

1. **Which approach:** A (recommended) or D. **Decided: D.**
2. **Only for D: which image to download. Decided: Bspwm.** All are on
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

## What the study could not confirm

- The `ID` and `VERSION_ID` of eight of the ten releases indexed, and of every
  Viriato image. If any says `ID=devuan` and `VERSION_ID=6`, bko-holt accepts it
  today, untested.
- The exact partitions that Lupinus and Calamares make, and their LUKS settings.
  **Image:** settled for Lupinus 2.0.4.
- The EFI directory's name on an installed system. **Image:** settled for Bspwm.
- Whether an encrypted install starts, and whether the project's kernel is
  signed. **Image:** the kernel isn't. The first is still open.
- The address and signing key of the project's package repository. **Image:**
  `http://apt.fury.io/vendefoulwolf/`, with no key.
- How many people work on the project.

## The study's sources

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
