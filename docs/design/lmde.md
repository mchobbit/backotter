# LMDE 7 "Gigi" (Cinnamon) in bko-holt

2026-12-26. LMDE 7 is Linux Mint's edition built directly on Debian (Debian
13, "trixie") instead of Ubuntu. It joins bko-holt's supported Linux list on
branch `os/lmde` (docs/os-branches.md).

**Status (2026-12-27): the gate in docs/os-branches.md is met except for the
memory note, which doesn't have this result yet.** BackShot1 passed on the
A100.

Done:

- **This document:** the sources, the layout and the list of assumptions.
- **The rehearsal:** PASS in run 2 (2026-12-26), all four boots, BackShot1's
  bs1-adopt included. See "The rehearsal".
- **bko-holt's support:** the row, the changes to load, unit tests and the
  scenario `lmde7`. Two adversarial reviews, and what they found is fixed. See
  "bko-holt".
- **The private test guest `lmde7`:** build 3 passed every check (2026-12-27).
  See "HoltTest".
- **HoltTest1:** PASS in runs lmde2 and lmde3 (2026-12-27). lmde3 tested the
  branch with `origin/main` merged in (556075780).
- **The restore comparison is approved** (user, 2026-12-27): HoltTest1 lmde3, on
  556075780. See "What lmde3 showed".
- **bko-mondo's tests** (user, 2026-12-27): `mondo/tests/matrix.tsv` has a row
  for LMDE 7, and a test holds that bko-mondo refuses it. See "bko-mondo".
- **BackShot1 on real hardware:** PASS on the A100 (2026-12-27), the install and
  one restore. See "Real run on the A100".
- **The row for bs1-all:** `bs-lmde7` in
  `testvm/realworld/backshot1/bs1-all/rows.json`, counted in
  docs/design/bs1-all.md.
- **`testvm/make-lmde.sh` is in `unmapped_ignore`.** See "The merge and Test2".

Still open:

- **The memory note** must get the A100's result. It is the gate's last item.
- **Never run:** a restore with load's own wipe (`--load-wipes`, the row's half
  B), R3 (`--reformat`), Secure Boot turned on, a BIOS machine, and the
  installer's other layouts. The gate doesn't ask for these. See "Not covered".

**Read or seen running.** Everything below comes from *reading* the ISO's files
and the installer's code, without root and without running any of it, unless
the text says "tried" and how, or names a run: "run 1" and "run 2" are the
rehearsal's, "build 1" to "build 3" the test guest's, "lmde1" to "lmde3"
HoltTest1's, "the A100" BackShot1's. "Assumptions" lists what each run has
shown and what is still open.

## The ISO

- `lmde-7-cinnamon-64bit.iso`: 2960867328 bytes, sha256
  `520b9de3e06871d69292f0e82a5979b62088ad83fdf4dce1d19100118a7033e4`, as in
  Mint's `sha256sum.txt`.
- `sha256sum.txt.gpg` is a good signature on `sha256sum.txt` (checked
  2026-12-26) by key `27DE B156 44C6 B3CF 3BD7 D291 300F 846B A25B AE09`,
  the key that docs/design/mint27.md compared with linuxmint.com/verify.php.
- Copy: `~/backotter-work/lmde7-inputs/iso/` on Bigfoot, with parts of it
  unpacked under `~/backotter-work/lmde7-inputs/x/`: `root` (the squashfs),
  `iso/pool`, `iso/packages-remove`. File names below are in `root` unless
  they start with `pool/` or `live/`, which are on the ISO.
- The live system is live-boot's, not casper: `live/filesystem.squashfs`,
  `live/vmlinuz`, `live/initrd.lz`, `live/filesystem.packages-remove`.

## Verified facts about the image

- **os-release** (`/usr/lib/os-release`): `PRETTY_NAME="LMDE 7 (gigi)"`,
  `ID=linuxmint`, `ID_LIKE=debian`, `VERSION_ID="7"`.
- **Kernel:** 6.12.48+deb13-amd64. `/boot` holds it and an initrd, which are
  the same bytes as `live/vmlinuz` and `live/initrd.lz` (compared).
- **Versions** (`/var/lib/dpkg/status`): systemd 257.8-1~deb13u2,
  initramfs-tools 0.148.3, cryptsetup 2:2.7.5-2, lvm2 2.03.31-2, GRUB 2.12-9,
  parted 3.6-5, btrfs-progs 6.14-1, live-tools 1:20240525, live-boot
  1:20250815~deb13u1, live-installer 2025.10.12, debian-system-adjustments
  2025.10.06-gigi.
- **`update-initramfs` is diverted.** `/usr/sbin/update-initramfs` is a link
  to `../bin/live-update-initramfs`, from live-tools. initramfs-tools' own is
  beside it as `update-initramfs.orig.initramfs-tools`. See "live-tools and
  the initramfs", below.
- **GRUB:** the image has grub-pc. The pool has the EFI packages: grub-efi,
  grub-efi-amd64, -bin and -unsigned (2.12-9), grub-efi-amd64-signed
  (1+2.12+9), shim-signed and shim-signed-common (1.47+15.8-1), shim-unsigned
  and shim-helpers-amd64-signed.
- **`/etc/default/grub.d/50_lmde.cfg`:** `GRUB_DISTRIBUTOR="Debian"`,
  `GRUB_DISABLE_OS_PROBER=false`, `GRUB_CMDLINE_LINUX_DEFAULT="quiet splash"`.
  So the ESP's directory is `EFI/debian`, the same as Debian's own.
- **Menu titles:** `update-grub` writes "Debian GNU/Linux".
  `/usr/share/debian-system-adjustments/systemd/adjust-grub-title` changes
  that to "LMDE 7 Gigi". The installer runs it, and
  `debian-system-adjustments.service` runs it at each boot. A restore that
  runs update-grub therefore shows "Debian GNU/Linux" until the first boot
  (the same thing mint27.md flags for Mint 27).
- **Files the installer adds to or replaces:** `/etc/crypttab` is a header
  line only; `/etc/fstab` says it is unconfigured; `/etc/resolv.conf` is an
  empty regular file, not a link; `/etc/timezone` is missing; `/etc/mtab` is
  a link to `../proc/self/mounts`; `/etc/sysfs.d` is empty;
  `/etc/vconsole.conf` is a link to `default/keyboard`.
- **Not in the image:** `openssh-server` (nor in the pool), an NVIDIA driver
  tarball, `mint-adjust.py`, `/var/lib/initramfs-tools`. avahi-daemon,
  sysfsutils and mdadm are there.

## The installer: live-installer 2025.10.12

The code is `/usr/lib/live-installer/{installer,partitioning,main}.py`. The
path replayed is "Automated Installation" with "Use LVM" and "Encrypt"
ticked. **Encryption always means LVM:** without "Use LVM", main.py's
`assign_type_options` ("Force LVM for LUKs") unticks "Encrypt" and greys it
out. In order, on a UEFI machine:

1. **Partitions** (`partitioning.full_disk_format`): `parted -s DISK mklabel
   gpt`, then `parted --script --align optimal DISK mkpart primary …` with MB
   of 1000000 bytes. Each partition gets its file system at once.

   | Partition | Asked for | Sectors (tried, see below) | Contents |
   |---|---|---|---|
   | p1 | 2MB–302MB | 4096 + 585728 | `mkfs.vfat -F 32`, `/boot/efi`; boot flag |
   | p2 | 303MB–1327MB | 591872 + 2000896 | `mkfs.ext4 -F`, `/boot` |
   | p3 | 1328MB–100% | from 2593750 to the last usable sector | `mkfs.ext4 -F`, then LUKS2 |

   On GPT, "primary" is taken as the partition's *name*, so all three are
   named `primary`.

   **p3 is not aligned.** Tried with parted 3.6 on sparse 40 GB and 238 GB
   files: parted warns "not properly aligned for best performance: 2593750s %
   2048s != 0s" and goes on. The start isn't even a multiple of 4 KiB. A
   restore has to reproduce it. Run 1 gave the same three starts and the same
   warning on a 40 GiB virtual NVMe disk.
2. **LUKS on p3** (`create_partitions`): `echo -n PASS | cryptsetup luksFormat
   -c aes-xts-plain64 -h sha256 -s 512`, then `luksOpen` as `lvmlmde`.
   cryptsetup 2.7's defaults make that LUKS2 with argon2id.
3. **LVM:** `pvcreate`, `vgcreate lvmlmde`, `lvcreate -n root -L 1GB`,
   `lvcreate -n swap -L <RAM>MB`, `lvextend -l 100%FREE /dev/lvmlmde/root`,
   `mkfs.ext4 -FF`, `mkswap`, `swapon`.
   - The swap is `round(MemTotal in KiB / 1024)` MB: always the whole RAM.
   - `100%FREE` has no `+`. lvextend(8) reads that as the new size, not as an
     addition, so root becomes as big as what was free and 1 GiB of the volume
     group stays unused. Run 1: volume group 39676 MiB, 1024 MiB free.
4. **Copy:** rsync of the squashfs (`--archive --no-D --acls --hard-links
   --xattrs`, less `home/* dev/* proc/* sys/* tmp/* run/* mnt/* media/*`),
   the bind mounts, then `live/vmlinuz` and `live/initrd.lz` into `/boot`.
5. **Boot loader packages:** `apt-get remove --purge grub-pc`, then
   `dpkg -i` of the pool's EFI debs listed above.
6. **Live packages purged:** `apt-get remove --purge` of the 20 packages in
   `live/filesystem.packages-remove`, live-tools and live-boot among them.
   The result is not checked. Then the live leftovers are deleted.
7. **User:** `adduser`, its groups, `chpasswd`; `passwd -dl root`; LightDM's
   `greeter-hide-users=false`.
8. **fstab, mtab, crypttab** ("The exact texts", below). The mtab write goes
   through the image's link into `/proc` and does nothing.
9. **Settings:** host name, hosts, locale, time zone, drivers (mint-drivers:
   only a Broadcom card matters), keyboard.
10. **Unlocking:** `aes-i586 aes_x86_64 dm-crypt dm-mod xts` appended to
    `/etc/initramfs-tools/modules`; `61_live-installer.cfg`; `power/disk =
    shutdown` appended to `/etc/sysfs.d/local.conf`.
11. **GRUB:** `grub-install --force DISK` (no `--target`), memtest86+ purged,
    `update-grub`, `grub-mkconfig` twice, `adjust-grub-title`, up to 5 more
    tries until an LMDE entry shows. The packages' own scripts don't run
    grub-install here, so this one makes the NVRAM entry.
12. **The initramfs:** `/usr/sbin/update-initramfs -t -u -k all`, once.
    `adjust-grub-title` again. Then a sha1sum into
    `/var/lib/initramfs-tools`, which fails (no such directory) and is
    ignored.
13. **Cleanup:** `dpkg --configure -a`, the cdrom line, `apt-get autoremove`,
    `resolv.conf` put back, unmount. The swap and the LUKS mapping are left
    for the reboot.

With en_US and no Broadcom card, no step needs the network.

### The exact texts

`/etc/fstab` (the `proc` line has tabs):

```
#### Static Filesystem Table File
proc	/proc	proc	defaults	0	0
# /dev/mapper/lvmlmde-root
UUID=R /  ext4 defaults 0 1
# /dev/mapper/lvmlmde-swap
UUID=S none   swap sw 0 0
# /dev/nvme0n1p2
UUID=B /boot  ext4 defaults 0 1
# /dev/nvme0n1p1
UUID=E /boot/efi  vfat defaults 0 1
```

`/etc/crypttab`, after the image's header line:

```
lvmlmde   UUID=<LUKS UUID>   none   luks,discard,tries=3
```

`/etc/default/grub.d/61_live-installer.cfg`:

```
#! /bin/sh
set -e

GRUB_CMDLINE_LINUX="cryptdevice=UUID=<LUKS UUID>:lvmlmde root=/dev/mapper/lvmlmde-root resume=/dev/mapper/lvmlmde-swap"
```

On BackShot1's terms this is **family D**: initramfs-tools' cryptroot asks
once, and `/boot` isn't encrypted, so GRUB asks nothing.

### Differences from Mint 27

| | Mint 27 | LMDE 7 |
|---|---|---|
| Base, live system | Ubuntu 26.04, casper | Debian 13, live-boot |
| live-installer | 2026.12.14.1 | 2025.10.12 |
| In LUKS | ext4 `/` directly, mapping `cryptroot` | LVM `lvmlmde` with root and swap, mapping `lvmlmde` |
| Swap | a file, size by a rule | a volume, always the RAM's size |
| `resume=` | only for a big swapfile, with `resume_offset=` | always, no offset |
| Partition names | the ESP's only | `primary` on all three |
| ESP directory | `EFI/ubuntu` | `EFI/debian` |
| grub-pc | stays | purged; grub-efi-amd64 installed |
| fstab options | `errors=remount-ro`, ESP `umask=0077` | `defaults` everywhere, and a `proc` line |
| `power/disk` | `tmpfiles.d/encrypted-swap.conf` | `sysfs.d/local.conf` |
| `update-initramfs` | not diverted; run twice with LUKS | diverted until step 6; run once |
| Installer logs kept | `/var/log/installer` | none |

LMDE 7's installer also has no GPU modules, `setupcon`, or copying of
NetworkManager and Bluetooth settings.

## live-tools and the initramfs

**The worry.** Only step 12's `update-initramfs` sees the finished crypttab.
If live-tools' wrapper were still in place then, it would do nothing, `/boot`
would keep the live system's initrd, and the installed system could not
unlock its root.

**What the code says** (read; run 1 agrees, below):

- The wrapper exits 0 without doing anything when `/proc/cmdline` has
  `boot=live` and it finds no writable live medium. That is the state inside
  the installer's chroot.
- live-tools' `postrm remove` takes the diversion away and puts
  initramfs-tools' own `update-initramfs` back. Step 6 purges live-tools,
  long before step 12.
- The purge has no known reason to fail. All 20 packages are installed, and
  no package outside the list depends on one of them (checked against the
  image's dpkg status, with the pool's EFI debs added).

So the installer should be right. But it never checks the purge, so a failed
one would leave a system that doesn't boot, with no message.

**How the replay tests it.** The rescue stick's own command line has no
`boot=live`, so a plain replay would hide the problem: the wrapper would pass
the call on. The bootstrap therefore binds the ISO's live command line over
`/proc/cmdline` in its chroots during the installer's steps. It then stops,
naming a finding, if:

- a live package is still installed after the purge;
- `/usr/sbin/update-initramfs` isn't initramfs-tools' own file;
- the last `update-initramfs` generated nothing, or the initrd is still the
  live one;
- the initrd's `cryptroot/crypttab` has no `lvmlmde` line.

It repairs none of these. The rehearsal checks the diversion and the initrd
again on the booted system.

**Run 1:** the purge worked, and the worry didn't come true.

- During the purge the wrapper ran once and did nothing ("update-initramfs is
  disabled (live system is running without media mounted …)"). So the bound
  command line had its effect.
- After the purge, `/usr/sbin/update-initramfs` was initramfs-tools' own.
- The last `update-initramfs` made a new initrd, whose `cryptroot/crypttab`
  has `lvmlmde UUID=<LUKS UUID> none luks,discard,tries=3`.

## Hibernation, BackShot1 and R3

The installer always sets hibernation up: a swap volume as big as the RAM and
`resume=/dev/mapper/lvmlmde-swap`.

- **BackShot1:** the bootstrap keeps both as the installer makes them.
  bs1-adopt stops the testbed from sleeping, as on every system. The swap
  volume takes the RAM's size from the disk, so the bootstrap refuses a disk
  that would leave `/` under 12000 MB.
- **R3 (`--reformat /=btrfs`):** bko-holt's `check_swap_files`
  (`holt/src/load/reformat.rs`) refuses a swap *file* on the file system
  being reformatted, because `resume_offset=` would no longer match. Here the
  swap is a volume with no offset, so there should be nothing to refuse, and
  no need for the smaller swap Mint 27's bootstrap uses. btrfs-progs is in
  the image. The scenario
  plans it without a refusal; no run has done it (assumption 12).

## The bootstrap

`testvm/realworld/lmde-bootstrap.sh SERIAL ISO KEYS_DIR HOSTNAME` replays
steps 1–13 in order. The live root is the ISO's squashfs under a tmpfs
overlay, and the live system's own tools do the work. Before it erases
anything, it checks the ISO's sha256, the disk (by serial; not USB, not the
one with the ISO, the keys or the stick; nothing on it mounted), the
installer's version, and that the installer's code holds the replayed
commands and texts word for word.

**Where it differs from the installer, and why:**

- **The disk is wiped first** (signatures, the first 4 MiB, the last 1 MiB),
  so an earlier test install can't show through.
- **The rescue's own swap is off during the run,** so the initramfs hooks
  can't take it for the resume device. It comes back at the end.
- **The passphrase reaches cryptsetup from the key file,** not from `echo
  -n`, so it is on no command line. The bytes are the same unless it has a
  backslash, which dash's `echo` may change; the script then prints a note.
- **The kernel's version comes from the image,** not from `uname -r`, which
  is the rescue's here.
- **`/proc/cmdline` in the chroots is the ISO's** (above), and the target's
  `/run` is a private tmpfs with the stick's udev data.
- **os-prober is off while it builds** (a temporary grub.d file), so the
  stick and the backup drive don't get menu entries.
- **A temporary `policy-rc.d`** keeps package scripts from starting services,
  and apt and dpkg run with `DEBIAN_FRONTEND=noninteractive`.
- **It stops where the installer goes on:** a failed LVM step, a failed
  `dpkg -i` of the boot loader, live packages left, a failed grub-install, a
  missing NVRAM or GRUB entry, or an initramfs that couldn't unlock the root.
  It also refuses a Broadcom card that needs broadcom-sta-dkms.
- **It closes what it opened:** swap off, chroots unmounted, volume group
  deactivated, LUKS mapping closed, in that order.
- **For BackShot1 only, after the installer's steps:** openssh-server, root
  by key, the fixed host key, avahi. The debs are kept beside the ISO in
  `lmde-7-cinnamon-64bit.debs/`. If they are missing, the live root's apt
  downloads them before the disk is erased, which needs the network.

The user is `tester`, the language en_US, the time zone Europe/Paris, the
keyboard us.

### The rehearsal

`testvm/realworld/lmde-bootstrap-qemu.sh TEST_IMG ISO WORK_DIR [PORT]`: port
3059, NVMe serial BKOLMDETEST (40 GiB), host lmdetest, 8 GiB of RAM, OVMF's
Secure Boot build with an empty store. TEST_IMG is a rescue image from
`make-img.sh --test`. On an x86 KVM host, with the worktree copied to
`~/backotter-work/lmde-wt` and `/bkoscratch/lmde-wt` made for the disk:

```
cd /mnt/bko-ram && WEAR_TAG=lmde:rehearse DISK_DIR=/bkoscratch/lmde-wt \
  ~/backotter-work/cmp-run.sh --reserve 8 12 ~/backotter-work/lmde-wt/testvm/realworld/lmde-bootstrap-qemu.sh \
  TEST_IMG ISO /mnt/bko-ram/lmde-rehearse
```

Give TEST_IMG and ISO as absolute paths. Four boots:

1. **rescue:** the install; everything closed after it; the NVRAM entry.
2. **lmde:** the passphrase typed. The layout to the sector, the three texts
   to the byte, the command line, the initrd, the diversion, the packages.
   Then bs1-adopt twice.
3. **lmde-drive:** nothing typed; the backup drive unlocks it.
4. **lmde-nodrive:** the disk alone; the passphrase typed again.

**Run 2 (2026-12-26, Chopin, commit b9172b37e): PASS.** Every check of the
four boots said ok, in 14 minutes. Records: `/bkoscratch/lmde-wt/run2` on
Chopin; the installed and adopted disk is
`/bkoscratch/lmde-wt/rehearse/internal.qcow2` (9.8 GB). Its passphrase and SSH
key are only in `/mnt/bko-ram/lmde-rehearse/keys`, on the RAM disk.

- **The install** took 508 s, 327 s of it the copy. The swap went off and
  everything closed: run 1's fault is gone. `/` uses 7.2 GiB of 30.
- **lmde:** root's SSH answered 56 s after power-on, the passphrase typed at
  Plymouth's prompt. The firmware used the entry `debian`,
  `\EFI\debian\shimx64.efi`; no unit failed. The partitions, the volumes,
  fstab, crypttab and the GRUB file were as "The installer" says.
- **bs1-adopt** passed twice, the second time with nothing to change:
  `family=D generator=initramfs-tools volumes=lvmlmde:<LUKS UUID>:D`.
- **lmde-drive:** 21 s, nothing typed, `UNLOCK=drive`.
- **lmde-nodrive:** 81 s, 30 s of it the keyscript's wait, the passphrase
  typed, `UNLOCK=attended`. The passphrase was in no file looked at.

**Run 1 (2026-12-26, Chopin): FAIL.** The first boot only; the other three
were not reached. Records: `/bkoscratch/lmde-wt/run1` on Chopin.

- **What worked:** every step up to "unmounting", in 491 s, 337 s of it the
  copy (7.1 GB). openssh-server's debs were downloaded.
- **What failed:** `dmsetup remove lvmlmde-swap` said "Device or resource
  busy", so the volume group and the LUKS mapping stayed open.
- **Cause: the installed system's swap was still on.** The script turns it on
  chrooted into the live root, as the installer does. `/proc/swaps` shows the
  device by its path on the `/dev` mount that swapon used. Once the script
  had unmounted the chroot, that path was `/dm-2`, not `/dev/dm-2`. The
  script looked only for `/dev/dm-2` and `/dev/mapper/lvmlmde-swap`, so it
  took the swap to be off.
- **A check that was wrong too:** "the installed system's swap is off" looked
  only for `/dev/dm-…`, so it said ok.
- **Not a third fault:** "the stick's own swap is back as it was" failed only
  because the check compares the whole list of swaps, and the extra `/dm-2`
  was in it. `host_swaps_back` looks only at the swaps it turned off, it
  logged no problem, and the stick's shutdown log shows its zram swap on.
- **Fixes:** the swap goes off before the chroot is unmounted, at the normal
  end and after a failure. It is known by the last part of its path, whatever
  comes before. The script stops if the swap is still on after that. The
  rehearsal now fails on any swap but the stick's own zram.
- **A small difference that stays:** inside the target's chroot, the swap's
  path reads `/run/bko-lmde/live/dev/dm-N` here and should read `/dev/dm-N`
  in the real installer. By reading, only two initramfs hooks look at it.
  `resume` skips that part in a chroot. `cryptroot` would look for the LUKS
  volume under the swap, which is `lvmlmde`, already there for the root. So
  the initramfs should come out the same.

## bko-holt

**The row** in `SUPPORTED` (`holt/src/osrel.rs`) is `("linuxmint", "7",
"LMDE 7")`. LMDE has Mint's os-release ID, so only the number tells them
apart. LMDE 6 (Debian 12 underneath) and an LMDE 8 stay refused, at dump and at
load.

**The plan is Debian 13's, word for word.** The scenario
(`holt/src/scenarios/lmde7.rs`) reads the same dump as LMDE 7 and as Debian 13
and compares everything load would do. That holds with `--removable`,
`--no-nvram` and `--reformat /=btrfs` too. It also checks that p3 comes back at
its unaligned sector, that bs1-adopt's keyscript changes nothing in the plan,
and that Mint 22 and 27 keep Ubuntu's ways.

### EFI/debian, and is_lmde

By its ID alone, load would take LMDE for the Ubuntu-based Mint, whose GRUB is
Ubuntu's, in `EFI/ubuntu`. LMDE has Debian's GRUB, in `EFI/debian`, and that
signed GRUB looks for its menu there only. So `osrel::is_lmde` says yes to the ID
`linuxmint` with a number under 20. Load then does this:

- It doesn't take a real Ubuntu's `EFI/ubuntu` on the same ESP for LMDE's own.
- It doesn't take grub-install for Ubuntu's when the dump has no version of
  GRUB's package.
- It picks `EFI/debian` before a stale `EFI/linuxmint`. A boot entry that names
  `EFI/linuxmint` is still followed.

Mint 17 to 19 also have numbers under 20. Load refuses them before it asks.

### The volume group and the LUKS mapping have one name

**The fault** (HoltTest1 lmde1): the installer calls both `lvmlmde`.
`vgcfgrestore` asks before it writes over a group with active volumes, and it
finds those by device-mapper name alone. So it took the LUKS mapping that
assemble had just opened for an active volume. With no terminal the answer is
no: "Restore aborted", exit 5. A mapping `vg0-crypt` under a group `vg0` would do
the same.

**The fix** (`holt/src/load/vgname.rs`) applies only where a mapping that
assemble opened has such a name. Every other layout's plan is as it was. The
step first lists the device-mapper devices, then does one of these:

| What it finds under a name that LVM takes for the group's | What it does |
|---|---|
| Only mappings load opened itself, by name and LUKS UUID | runs `vgcfgrestore --yes` |
| Anything else, such as a real volume | stops, names the device, writes no metadata |
| Nothing | runs `vgcfgrestore` without `--yes` |
| dmsetup failed, so the list may lack a device | never gives `--yes`: LVM asks |

A device in a failed dmsetup's list that isn't load's own still stops it.

### The two adversarial reviews

- **After the row, `is_lmde` and the scenario** (437b927c8, fbb664fd0,
  aab03b493, 2ea8ad271). Fixed in 33209201b: a stale `EFI/linuxmint` went before
  `EFI/debian` when there was no boot entry, or only a real Ubuntu's. Two older
  tests that meant LMDE but ran as Mint 22 or Ubuntu were put right, and the
  scenario got the ESP shared with Ubuntu.
- **After the `vgcfgrestore` step** (169be96ee). Fixed in 179fc7ccd: a failed
  dmsetup could leave a real volume out of its list, and the step still said
  `--yes`. For these layouts, a missing `vgcfgrestore` is now also reported
  before anything runs when the partition stage isn't part of the run, and a
  failure names `vgcfgrestore`, not `sh`.

### Not covered

No run has restored any of these:

- LMDE 7 on a BIOS machine;
- LMDE 7's other layouts: unencrypted, LVM only, and a btrfs `/`;
- Secure Boot turned on;
- a disk that load itself wipes first (`--load-wipes`);
- a changed file system (R3, `--reformat`).

**A known gap, read and not tried:** a BIOS machine with a disk over about 2 TB.
The installer then makes a GPT with no BIOS boot partition, and its
`grub-install --force` accepts that. Load runs grub-install without `--force`,
which should refuse. This gap is older than LMDE's support and isn't only
LMDE's.

### bko-mondo

bko-mondo, which restores Mondo Rescue backups, still refuses LMDE 7
(`os_unsupported`). Its own code is unchanged. Its tests want a row in
`mondo/tests/matrix.tsv` for every Linux that bko-holt supports, so LMDE 7 has
one beside Linux Mint 27's: no guest, `native`, stage 6. `native` says that Mondo
can make a backup there. That is assumed from Debian 13, not tried on LMDE 7.

The test `lmde_7_is_refused_and_not_taken_for_linux_mint_or_debian`
(`mondo/tests/model.rs`) gives the records of a Mint 22 and of a Debian 13 LMDE's
os-release. Both are refused as LMDE 7, and `--set os=linuxmint:22` or
`os=debian:13` doesn't get round it.

## HoltTest

### The private guest lmde7

`testvm/make-lmde.sh lmde7 ISO TEST_IMG WORK_DIR` builds it, as
`make-mx.sh` builds mx254luks. It is not registered (not a guest in classes.json,
holds.json, ram-sizes.tsv or rebuild-one.sh) and not in the vm-store. ht1.sh
reads it by `HT_GUEST_DIR`, so no link in `~/backotter-work/vms` is needed.

- **The install is the bootstrap's own,** through the rehearsal's
  `LMDE_GUEST` mode: the same checks as in the rehearsal, at the rescue boot
  and the first boot. BackShot1's bs1-adopt is not run, so crypttab, the
  initramfs and the sleep settings stay the installer's.
- **What differs from the rehearsal:** a virtio disk (`/dev/vda`, which shows
  in fstab's comments), OVMF without Secure Boot, and the host name `lmde7`.
  The disk has the same 40 GiB, so every sector and volume should be the same.
- **What the farm adds:** one password for root and `tester`, and
  `/etc/default/grub.d/99-bko-test-guest.cfg`. That file puts
  `console=tty0 console=ttyS0,115200n8 plymouth.enable=0` after the
  installer's `quiet splash`. cryptroot then asks "Please unlock disk
  lvmlmde:" on the serial port, where `console-boot.py` answers. The words
  can't go in `/etc/default/grub`, because `50_lmde.cfg` is read later and
  sets the variable again. `update-grub` and `adjust-grub-title` run after it.
- **LightDM and Cinnamon stay on,** as in mx254luks.
- **The variable store matters.** The ESP has no `EFI/BOOT` fallback, so the
  guest starts only through its NVRAM entry. ht1.sh gives the source's and
  the restored disk's boots each a copy of `uefi-vars.fd`.
- **The builder's check boot** (`check-boot.txt`) must have 12 ok lines, one
  passphrase prompt on the serial port and a login prompt there.

### The commands

From Bigfoot. `git archive` sends committed files only, so commit the
`holt/` changes to test first, and merge `origin/main` into the branch (clean).

There are two copies of the branch on the host: `lmde-wt` for the guest's
build and `lmde-ht-wt` for bko-holt and HoltTest1. So a new copy for the one
can't change scripts that the other is running. A copy keeps files that the
branch has since deleted; for a clean one, remove your old copy first, when
nothing runs from it.

The guest of build 3 is there (`/bkoscratch/lmde-wt/vms/lmde7`), so step 2 is
needed only for a new one. **Take a new run name each time.** lmde1 to lmde3
are used, so the commands say `lmde4`, with a directory `tools4` of its own for
its bko-holt.

1. The branch to the host, then this branch's `bko-holt`:

   ```
   H=m@chopin.local
   git -C /home/m/git/backotter-os-lmde archive os/lmde | ssh "$H" 'mkdir -p /home/m/backotter-work/lmde-ht-wt && tar -x -C /home/m/backotter-work/lmde-ht-wt'
   ssh "$H" 'mkdir -p /mnt/bko-ram/lmde-ht-build /bkoscratch/lmde-wt/tools4 && cd /home/m/backotter-work &&
     WEAR_TAG=lmde:build ./cmp-run.sh --reserve 3 4 env TMPDIR=/mnt/bko-ram/lmde-ht-build \
       HOLT_SRC=/home/m/backotter-work/lmde-ht-wt/holt HOLT_OUT=/bkoscratch/lmde-wt/tools4 \
       HOLT_LOGS=/bkoscratch/lmde-wt/holt-logs4 /home/m/backotter-work/lmde-ht-wt/testvm/holttest1d/build-holt.sh linux; rc=$?; rm -rf /mnt/bko-ram/lmde-ht-build; exit $rc'
   ```

2. The guest, about 10 minutes, from its own copy of the branch:

   ```
   git -C /home/m/git/backotter-os-lmde archive os/lmde | ssh "$H" 'mkdir -p /home/m/backotter-work/lmde-wt && tar -x -C /home/m/backotter-work/lmde-wt'
   ssh "$H" 'mkdir -p /mnt/bko-ram/lmde-wt /bkoscratch/lmde-wt/vms && cd /home/m/backotter-work && WEAR_TAG=lmde:guest \
     setsid -f ./cmp-run.sh --reserve 8 12 env TMPDIR=/mnt/bko-ram/lmde-wt /home/m/backotter-work/lmde-wt/testvm/make-lmde.sh lmde7 \
       /bkoscratch/rebuild-inputs/lmde7/lmde-7-cinnamon-64bit.iso \
       /home/m/backotter-work/images/linux/test/backotter-live-linux-dev.20261225.d5ed3d3-amd64.img \
       /bkoscratch/lmde-wt/vms/lmde7 >/bkoscratch/lmde-wt/make-lmde.log 2>&1 </dev/null'
   ```

   It is over when `/bkoscratch/lmde-wt/make-lmde.log` ends with `Done:` or
   has a `make-lmde:` line. After a failure,
   `/bkoscratch/lmde-wt/vms/lmde7/failed-TIME/` has the logs and screens. To
   build again, move `/bkoscratch/lmde-wt/vms/lmde7` aside.

3. HoltTest1, run name `lmde4`, about 6 minutes:

   ```
   ssh "$H" 'cd /home/m/backotter-work && WEAR_TAG=ht1:lmde4:lmde7 HT_PORT=2699 HT_NO_T2_ROW=1 \
     HT_GUEST_DIR=/bkoscratch/lmde-wt/vms/lmde7 HT_HOLT=/bkoscratch/lmde-wt/tools4/bko-holt \
     setsid -f ./cmp-run.sh --reserve 14 4 sudo -E /home/m/backotter-work/lmde-ht-wt/testvm/holttest1d/ht1.sh lmde7 lmde4 \
     >/bkoscratch/lmde-wt/ht1-lmde4.log 2>&1 </dev/null'
   ssh "$H" 'grep -E "^FAIL|^RESULT" /bkoscratch/holttest1d/lmde4/lmde7/report.txt'
   ```

**The reservations** (GiB of RAM disk, GiB of memory):

- **3 4** for bko-holt: mx.md's, for the same build.
- **8 12** for the guest: the rehearsal's. The stick's copy and the drive with
  the ISO take about 5 GB of RAM disk; the install VM has 8 GiB. The guest's
  disk is on the SSD.
- **14 4** for HoltTest1. lmde2 and lmde3 peaked at 11.6 GiB of RAM disk and
  2.5 GiB of memory: 1.10 x 11.6 + 0.25 is 13.0, so 14. Both ran with 18
  reserved, an estimate from before the first run; no run has had 14 yet.

**The settings:** `HT_NO_T2_ROW=1`, because no Test2 cell has this guest.
`HT_PORT=2699`, a by-hand port that no other document uses. `HT_HOLT`,
because a promoted `bko-holt` from before the merge refuses LMDE 7.

**The records** land in `/bkoscratch/holttest1d/RUN/lmde7/` on Chopin:
`report.txt` (last line `RESULT:`), `logs/`, `dumps/`.

### Guest build 1 (2026-12-26, Chopin): FAIL

Records: `/bkoscratch/lmde-wt/guest1` on Chopin. One check failed, "the
stick's own swap is back as it was", so the build stopped after the rescue
boot. The install ended with BKO-LMDE-INSTALL-OK.

**Shown by the logs:**

- The bootstrap stopped `dev-zram0.swap` at 22:41:40, and systemd logged the
  swap as off.
- At 22:47:15 it started the unit again. `systemd-zram-setup@zram0.service`
  failed with "Device or resource busy", and the kernel said "zram: Can't
  change algorithm for initialized device". So zram0 was still set up.
- All 4 tries failed. Nothing between them reset zram0.

**Why it was still set up** was a guess here at first. Build 2's journal and
the VM after it confirmed it: the setup service resets zram0 when it stops, and
the kernel refuses that while anything has the device open. See "Guest build 2".

**The fix** (`zram_unset` in `lmde-bootstrap.sh`), after openkylin's:

- When the swap goes off, and before each start, the script waits for the
  setup service to stop. Then it reads zram0's size.
- If zram0 is still set up, the script resets it itself, up to 5 times. It used
  `zramctl --reset` for that, which was a new fault: see "Guest build 2".
- It never does that to a zram in use as a swap or mounted, nor to one the
  script didn't turn off itself, nor to one that no systemd unit manages.
- A `zram-reset:` line in the log means the reset was needed. Under it are the
  processes that have zram0 open and the journal's lines from that moment.

The rehearsal's check is as strict as before.

### Guest build 2 (2026-12-27, Chopin): FAIL

Records: `/bkoscratch/lmde-wt/guest2` on Chopin. The same check failed, with
a new cause behind the first. The install itself was fine again.

**Shown by the build's logs:**

- At the stop, zram-generator's own reset got "Device or resource busy".
  The script's `zramctl --reset` then worked on its first try.
- At the start, 6 minutes later, systemd waited 91 s for `dev-zram0.device`,
  then gave up. The same happened on each of the 4 tries.

**Shown in a VM of the same stick image, booted alone on Chopin (2026-12-27):**

- **`zramctl --reset` removes the device.** The stick has util-linux 2.42.2.
  The kernel says "zram: Removed device: zram0", udev sends "remove",
  `/dev/zram0` is gone and `dev-zram0.device` is dead. The next start waits for
  a device that doesn't come back. The stick's udev rules play no part: none
  sets `SYSTEMD_READY` for zram.
- zram-generator writes to `/sys/block/zram0/reset`. That keeps the device, and
  `dev-zram0.device` stays active.
- **udev is what makes the first reset fail.** swapoff closes the device, which
  makes udev read it again. With busy CPUs, the service's reset failed in 65 of
  100 stops with udev running, and in 0 of 100 with udev's queue paused.
- `udevadm settle` before the stop isn't a cure. It helped in fast rounds on
  idle CPUs (0 of 200 failed, against 12 of 200 without it), but the 65 of 100
  above had it too.

**Not shown:** the removal in build 2 itself. Its logs keep no kernel line from
that moment. The symptom and the command are the same.

**The fix:**

- The script writes to the kernel's `reset` file, as zram-generator does.
- A start is called off after 15 s, not 91. A good one takes a tenth of a
  second. If the device is gone, the script says so and doesn't wait.
- The failed reset at the stop is not prevented, only repaired. Pausing udev
  would prevent it, but a script killed in that moment would leave the stick's
  udev paused.

**The final code's rounds in that VM,** each one the script's own
`host_swaps_off` and `host_swaps_back`. "Back" means priority 100 and
`dev-zram0.swap` active:

| Rounds | Back | The script's reset was needed |
|---|---|---|
| zram0 held open for 1.5 s over the stop | 12 of 12 | 12 |
| nothing held | 40 of 40 | 1 |
| nothing held, busy CPUs | 40 of 40 | 26 |

Before that, with the same code but for comments, zram0 was held for 9 s, longer
than the stop's 5 tries: 3 of 3 came back, reset before the start. The VM had
4 GiB of RAM, so a zram of 2 GB; build 2's was 4 GB.

### Guest build 3 (2026-12-27, Chopin): PASS

Records: `/bkoscratch/lmde-wt/make-lmde.log`, and in
`/bkoscratch/lmde-wt/vms/lmde7`, beside the guest itself, `install.log`,
`bootstrap.log` and `check-boot.txt`.

- The install through the stick took 513 s, 399 s of it the bootstrap. Every
  check said ok, and so did every check of the boot after it.
- **The stick's own swap came back,** and `bootstrap.log` has no `zram-reset:`
  line. So zram-generator's own reset worked this time, and the script's repair
  had nothing to do. Only the VM's rounds have shown that repair.
- The virtio disk has the same partition starts as the rehearsal's NVMe disk.
- The guest is 9.0 GiB on the SSD, with the snapshot `fresh-install`.

### The HoltTest1 runs

All on 2026-12-27, on Chopin, with build 3's guest. Records:
`/bkoscratch/holttest1d/RUN/lmde7`.

| Run | bko-holt | Result |
|---|---|---|
| lmde1 | 79533172684b, before the `vgcfgrestore` step | **FAIL** at assemble: "The volume group and the LUKS mapping have one name", above |
| lmde2 | 476728278bb8, with that step (169be96ee) | **PASS** |
| lmde3 | aa99e729ccfc, from the merged head 556075780 | **PASS** |

lmde1 stopped there, so it says nothing about the stages after assemble.

### What lmde3 showed

lmde2 gave the same counts. **The user approved this on 2026-12-27.**

**Files** (`logs/fsmeta-compare.txt`, `logs/fsjudge.txt`): 0 differences, and
344 that the boot stage is expected to make:

| Kind | Count | What |
|---|---|---|
| extra | 2 | `/var/log/bko-holt` and load's log in it |
| content | 2 | `/boot/grub/grub.cfg` and the initrd, both made again |
| modification time, files | 333 | nearly all in `/boot/grub`; also 6 in `EFI/debian` |
| modification time, directories | 7 | `/boot`, `/boot/grub` and two in it, `/tmp`, `/var/tmp`, `/var/log` |

**The machine** (`logs/judge.txt`): 0 differences in 876 fields. 12 of them
were ignored, for reasons the file gives: times of making, free space, the initrd's
size, the new LUKS header's salt, and the host that last wrote the volume group.
Among what came back the same:

- the partitions' starts: 4096, 591872 and 2593750;
- the LUKS key slot: argon2id, time 5, 1 GiB, 4 CPUs, 512-byte sectors.

**The boots:**

- The restored disk booted by itself through the source's NVRAM entry,
  `\EFI\debian\shimx64.efi`, and asked "Please unlock disk lvmlmde" once.
- systemd said `running`, as on the source. The 4 mounts of fstab and the swap
  were on.
- The menu titles are "LMDE 7 Gigi" in the dumps of both running systems. The
  restored one's was made after its first boot, when LMDE had already set
  them. So it doesn't show what the menu says before that boot: "Debian
  GNU/Linux", by reading.

**Two checks had nothing to compare here.** This crypttab names no key file, and
`/boot/grub` isn't on LVM, so GRUB holds no LVM ids. Both records are empty on
both sides.

### The merge and Test2

`testvm/make-lmde.sh` matches a pattern that Test2's guest class watches, and
no spec names it. Test2 would call its guest cells due for it
(`changed:unmapped`), though the guest is private. So since 2026-12-27 it is in
`unmapped_ignore` in `testvm/test2/classes.json`, as `make-mx.sh` is.

## Real run on the A100: PASS (2026-12-27)

The user approved erasing S7XMNF0Y787118 for this one run. Driven from
Bigfoot, from `testvm/realworld` of `os/lmde` at 7c9760ce3. Logs:
`~/backotter-work/lmde-a100/`; the run's record:
`~/backotter-work/backshot1-runs/S7XMNF0Y787118/linuxmint-7-20261227-055550`.
Tools: the `bko-holt` of lmde3 (aa99e729ccfc) and rustic 0.12.0+backotter.13
(f8cded5c10e5).

1. Before: the disk held the finished Mageia 10 test. `stage`, `drive-check`,
   `to-stick`.
2. The install, 9 minutes with the copy of the ISO:

   ```
   backshot1 --on a100 bootstrap lib-lmde-7 lmde-bootstrap.sh --erase-serial S7XMNF0Y787118 \
       --input ~/backotter-work/lmde7-inputs/iso/lmde-7-cinnamon-64bit.iso \
       --ok BKO-LMDE-INSTALL-OK --limit 90 -- \
       '{SERIAL}' '{INPUT:lmde-7-cinnamon-64bit.iso}' '{KEYS}' '{HOST}'
   ```

   The bootstrap downloaded openssh-server's debs before it erased the disk. `/`
   got 459.4 GiB, the swap volume 15.3 GiB, and 1 GiB of the volume group stayed
   free.
3. `reboot`. The passphrase was typed once, at the A100. LMDE came up through
   its own entry, "debian" (`EFI/debian/shimx64.efi`), with no failed unit, the
   swap volume in use and LightDM.
4. `stage`, `adopt` (family D), `restart` with nothing typed: `UNLOCK=drive`.
   `hold on`, `preflight`: OK.
5. `phase1 --detach`: PHASE 1 OK, all of the backup's data read back. 6.7 GiB in
   403,968 files, sent to the store on Bigfoot in under 7 minutes.
6. `cycle linuxmint-7-20261227-055550 1 --erase-serial S7XMNF0Y787118 --hold`:
   PASS in 8 minutes.
   - Before the first boot, the strict comparison of the files had no
     differences. Afterwards the comparison of the layouts had none either.
   - After the first boot, 421,175 files were compared: missing 22, added 27,
     changed 378, xattrs 1, none unexpected.
   - The volume group is at the source's seqno, 4. The plan had the step that
     checks the group's name (`holt/src/load/vgname.rs`), and it ran here on a
     real disk.
   - The backup drive's key opened the LUKS volume. No unit fails that didn't
     before the backup. 48 firmware entries before and after.
   - LightDM was active on the restored system (looked at by hand; no log has
     it).
7. `xcheck ... --half R luks-uuid`: PASS, the one volume.

Not run: a second round with load's own wipe (`--load-wipes`, bs1-all's half
B), `--reformat`, Secure Boot turned on, a BIOS machine and an unencrypted
install.

bs1-all's row is `bs-lmde7`. It takes the ISO from
`/bkoscratch/rebuild-inputs/lmde7/` on chopin (the sha256 was checked there on
2026-12-27).

The A100 is left on the restored LMDE 7, adopted. Its claim is released.

## Assumptions

**Shown by run 1** (the install, in QEMU):

1. **The purge succeeds and gives `update-initramfs` back,** and the last
   initrd names `lvmlmde` ("live-tools and the initramfs", above).
2. **1 GiB of the volume group stays free:** 1024 MiB of 39676.
3. **p3 starts at sector 2593750** on a virtual NVMe disk. p1 starts at 4096
   and has 0x8f000 (585728) sectors; p2 starts at 591872. The A100's disk got
   the same starts. A disk that reports another optimal I/O size could still
   change p3's.
4. **The NVRAM entry is `debian`,** for `\EFI\debian\shimx64.efi`, on an empty
   store, and on the A100, whose store was full of other systems' entries. On a
   testbed that already has an entry for that path, grub-install may reuse it.
5. **openssh-server's debs install cleanly:** 1:10.0p1-7+deb13u4, with a newer
   openssh-client, openssh-sftp-server and libwtmpdb0. `dpkg --audit` was
   clean.

**Shown by run 2** (the installed system, in QEMU):

6. **The installed system boots** through the NVRAM entry and unlocks with the
   typed passphrase.
7. **bs1-luks's keyscript works on this crypttab line** with LVM inside, with
   the drive and without it.
8. **The `resume=` volume doesn't slow or stop the boot:** 21 s with the
   drive. The kernel had the swap volume as its resume device
   (`/sys/power/resume` 254:2). bs1-adopt's new initramfs names it too
   ("will attempt to resume from /dev/dm-2").
9. **`cryptdevice=` and the second `root=` are harmless.** Both were on the
   command line in every boot.

**Shown by build 3 and HoltTest1:**

10. **The guest's virtio disk gets the same partitions as the NVMe disk.**

**Shown by the A100:**

11. **LUKS's sector size on a real disk is 512 bytes** where the disk reports
    512-byte physical sectors, as the A100's does. On a disk with 4096-byte
    physical sectors, cryptsetup may choose 4096, or 512 because of p3's start:
    still not seen. The bootstrap prints which.

**Not shown yet:**

12. **R3 works** ("Hibernation, BackShot1 and R3", above). The scenario plans it
    with no refusal, but no run has done it.

## Open points

The list is in "Status", at the top. None of them has a date.
