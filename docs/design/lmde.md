# LMDE 7 "Gigi" (Cinnamon) in bko-holt

2026-12-26. LMDE 7 is Linux Mint's edition built directly on Debian (Debian
13, "trixie") instead of Ubuntu. It joins bko-holt's supported Linux list on
branch `os/lmde` (docs/os-branches.md).

**Status (2026-12-26):**

- Written: the bootstrap `testvm/realworld/lmde-bootstrap.sh`, its QEMU
  rehearsal `testvm/realworld/lmde-bootstrap-qemu.sh`, and their unit tests
  `testvm/test2/tests/test_lmde_bootstrap.py`.
- **Not run: the bootstrap itself.** No LMDE 7 has been installed or booted
  for this work. The rehearsal, BackShot1 and the restore comparison are all
  still to do.

**Read or seen running.** Everything below comes from *reading* the ISO's
files and the installer's code, without root and without running any of it,
unless the text says "tried" and how. "Unverified assumptions" lists what
only a run can show.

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
   restore has to reproduce it.
2. **LUKS on p3** (`create_partitions`): `echo -n PASS | cryptsetup luksFormat
   -c aes-xts-plain64 -h sha256 -s 512`, then `luksOpen` as `lvmlmde`.
   cryptsetup 2.7's defaults make that LUKS2 with argon2id.
3. **LVM:** `pvcreate`, `vgcreate lvmlmde`, `lvcreate -n root -L 1GB`,
   `lvcreate -n swap -L <RAM>MB`, `lvextend -l 100%FREE /dev/lvmlmde/root`,
   `mkfs.ext4 -FF`, `mkswap`, `swapon`.
   - The swap is `round(MemTotal in KiB / 1024)` MB: always the whole RAM.
   - `100%FREE` has no `+`. lvextend(8) reads that as the new size, not as an
     addition, so root becomes as big as what was free and about 1 GiB of the
     volume group stays unused (assumption 3).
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

**What the code says** (read, not run):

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

## Hibernation, BackShot1 and R3

The installer always sets hibernation up: a swap volume as big as the RAM and
`resume=/dev/mapper/lvmlmde-swap`.

- **BackShot1:** the bootstrap keeps both as the installer makes them.
  bs1-adopt stops the testbed from sleeping, as on every system. The swap
  volume takes the RAM's size from the disk, so the bootstrap refuses a disk
  that would leave `/` under 12000 MB.
- **R3 (`--reformat /=btrfs`):** bko-holt's `swap_refused`
  (`holt/src/load/reformat.rs`) refuses a swap *file* on the file system
  being reformatted, because `resume_offset=` would no longer match. Here the
  swap is a volume with no offset, so there should be nothing to refuse, and
  no need for the smaller swap Mint 27's bootstrap uses. btrfs-progs is in
  the image. Not tried (assumption 7).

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
- **It closes what it opened:** swap off, volume group deactivated, LUKS
  mapping closed.
- **For BackShot1 only, after the installer's steps:** openssh-server, root
  by key, the fixed host key, avahi. The debs are kept beside the ISO in
  `lmde-7-cinnamon-64bit.debs/`. If they are missing, the live root's apt
  downloads them before the disk is erased, which needs the network.

The user is `tester`, the language en_US, the time zone Europe/Paris, the
keyboard us.

### The rehearsal (not run yet)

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

## bko-holt

## Unverified assumptions

1. **The code read is what runs.** The layout and the texts are read from the
   installer, not from a system it installed.
2. **The purge succeeds, and gives `update-initramfs` back** ("live-tools and
   the initramfs", above).
3. **About 1 GiB of the volume group stays free.** Read from lvextend(8). The
   rehearsal prints the size and doesn't fail on it.
4. **p3 starts at sector 2593750 on a real disk too.** Tried only on files. A
   disk that reports another optimal I/O size could change it.
5. **LUKS's sector size.** On a disk with 4096-byte physical sectors,
   cryptsetup may choose 4096-byte encryption sectors, or 512 because of p3's
   start. The bootstrap prints which.
6. **The NVRAM entry is `debian`,** for `\EFI\debian\shimx64.efi`. On a
   testbed that already has an entry for that path, grub-install may reuse it.
7. **R3 isn't refused** ("Hibernation, BackShot1 and R3", above).
8. **bs1-luks's keyscript works on this crypttab line** with LVM inside, as
   for other family D systems.
9. **The `resume=` volume doesn't slow or stop the boot.** After bs1-adopt
   remakes the initramfs on the running system, its resume hook may also
   write the volume's name into it.
10. **openssh-server's debs install cleanly** on the image's openssh-client
    1:10.0p1-7; apt may bring a newer client along.
11. **`cryptdevice=` and the second `root=` are harmless,** as seen on Mint
    27: initramfs-tools reads only the last `root=`.

## Open points

- Run the rehearsal, then BackShot1. Neither has a date.
- `testvm/realworld/backshot1/bs1-all/rows.json` has no LMDE row yet.
