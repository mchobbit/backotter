# GNU Guix System support

2026-11-14. Asked for by the user: support GNU Guix System, one of the eight
distributions added in parallel sessions (Proxmox, Guix, openSUSE Leap 16,
Vanilla OS, Slackware, Solus, OpenIndiana, Kali), the way AnduinOS, KDE
neon, elementary, PikaOS, BigLinux and Garuda were added. **Status: approved 2026-11-14 by the user with every recommended decision
(the last section). GX1-GX7 done 2026-11-14 (4b193b8, the generation check after it); GX8
done 2026-11-14: BackShot1 PASS on the Thinkpad, both generations booted ("What GX8 found"); BIOS GRUB is
written by `grub-bios-setup` from the source's own images, not from the
store ("What GX1-GX5 found").**

**Conventions.** est. marks an estimate. *Check* marks a fact the sources
don't settle, to be settled on the first guest (GX1) before the code that
depends on it. The steps are **GX1-GX8** (Gentoo already has G1-G7).
Guix's facts come from the GNU Guix 1.5.0 release (announced on the Guix
blog 2026-01-23, the first release in three years) and the Guix reference
manual (System Installation, Manual Installation, Bootloader Configuration,
File Systems, Mapped Devices, Shepherd Services, Invoking `guix system`).
Nothing has been downloaded or installed yet. Code references are to local
`main` at 1edb4b5.

## Summary

- Guix System 1.5.0, kept current by `guix pull` and `guix system
  reconfigure`, becomes a supported system for bko-holt and both archivers,
  with two QEMU guests (`guix15`, UEFI, and `guix15-bios`, BIOS on Btrfs
  subvolumes), a SticTest1 entry each, a place in HoltTest1 **1Obscure**
  beside NixOS, golden plans and the Test2 registrations. BackShot1 on the
  Thinkpad is optional and later.
- It is NixOS's model with different names. The system is a store
  (`/gnu/store`, not `/nix/store`), the generations are profiles
  (`/var/guix/profiles/system-N-link`), the current one is
  `/run/current-system`, and the tools are in
  `/run/current-system/profile/{bin,sbin}`, not `.../sw`. There is no
  `/usr` and no package database: only `/bin/sh` and `/usr/bin/env` live
  outside the store.
- Two things are new to bko:
  - **GRUB reads the kernel and initrd straight from the store.** NixOS
    copies them to `/boot/kernels`; Guix doesn't. Each `menuentry` in the
    generated `grub.cfg` names `/gnu/store/...-linux-libre-K/bzImage` and
    `/gnu/store/...-raw-initrd/initrd.cpio.gz`, after a `search` by
    file-system UUID or label. A restore that keeps the root's UUID (and the
    subvolume, on Btrfs) keeps every menu entry valid. Nothing is
    rebuilt.
  - **Shepherd** is the init, not systemd, OpenRC, dinit or s6. bko-holt
    load never starts services, but HoltTest1's boot check and reboot do
    (`systemctl` today), and they need a `herd` arm.
- Most of the rest is already built for NixOS: the system tools on the
  dump's path (`sys.rs:43`), "nothing runs in the chroot" on UEFI
  (`load/commands.rs:2707-2719`), BIOS GRUB installed from the store's own
  GRUB (`:2654-2660`), the skipped SELinux step (`:2784`), `/etc` files that
  are links into the store (`vm-mount:442`, `vm-chroot:40`), and
  `nixos_removable`.
- ~3.65 d (est.) without BackShot1, ~4.15 d with it.

## Why

- **A second store-based system.** NixOS's support hard-codes
  `id == "nixos"` in five places, plus `/run/current-system/sw` and
  `/nix/store`. Guix would be a sixth case beside each of these. GX2 turns
  them into one "store system" predicate with per-system paths, so a third
  such system costs a table row, not another round of edits.
- **A kernel on the root file system, read by GRUB.** No supported Linux
  system boots a kernel that lives only on `/` and outside `/boot`. bko-holt
  must say so in the plan, and keep `grub.cfg`'s searches valid.
- **A new init.** Shepherd is the fifth init family in HoltTest1.
- **A store deduplicated by hard links.** guix-daemon deduplicates by
  default: identical store files are hard links through
  `/gnu/store/.links`. A minimal system has tens of thousands of inodes
  with nlink ≥ 2 (*check* the count). NixOS leaves `auto-optimise-store`
  off, so nixos2605 never tested this at scale. It is Bazzite's case
  (docs/design/bazzite.md, "Hardlinks") in another tree.

## What Guix System is (as far as bko cares)

| | Guix System 1.5.0 | Nearest supported system |
|---|---|---|
| Release | 1.5.0, 2026-01-23; between releases a rolling channel (`guix pull` to any commit). The installed system is whatever its last `reconfigure` built | NixOS 26.05 (pinned nixpkgs) |
| os-release | `ID=guix`, `NAME="Guix System"`, `PRETTY_NAME="Guix System"`, and, as far as the sources say, **no `VERSION_ID`** (*check*). `/etc/os-release` is a link into the store | Arch (`""`), Chimera (`*`) |
| Libre kernel | **linux-libre** only: no firmware blobs (nonguix is a third-party channel). virtio needs none, so the guests are fine. The Thinkpad's Wi-Fi isn't, but the rescue is wired anyway ([[rescue-wired-only]]) | none |
| Packages | No database. The system's packages are in the generation's `profile/manifest` (an S-expression: name, version, output, store path). `guix package -p /run/current-system/profile -I` lists them on a running system. In an offline dump, `/run` is empty, so it goes through `/var/guix/profiles/system` (*check* the link chain) | NixOS (the store closure) |
| Store | `/gnu/store`, made read-only by a bind mount at boot. The daemon's database is `/var/guix/db/db.sqlite`. Store files have mtime 1 (1970-01-01 00:00:01), their modes have no write bit, and they are deduplicated by hard links in `/gnu/store/.links` | `/nix/store` |
| Generations | `/var/guix/profiles/system` → `system-N-link` → `/gnu/store/...-system`. Each has `kernel`, `initrd`, `parameters` (an S-expression: kernel arguments, boot loader, root device) and `profile`. `guix system list-generations`, `roll-back`, `switch-generation`, `delete-generations` | NixOS's `system-N-link` |
| Init | **GNU Shepherd** (1.0.x; *check* the version 1.5.0 ships), PID 1, written in Guile. `herd status` lists the services as started, stopped or failed. Services come from `operating-system`'s `services` field. `reboot` and `halt` are Shepherd's own. No `/run/systemd`, no `systemctl`. `%base-services` gives an agetty on the kernel's `console=` device, so `console=ttyS0` gives a serial login | Artix dinit/s6 (a non-systemd arm in ht1) |
| Kernel and initrd | Built into the store. The initrd is Guix's own: a Guile `raw-initrd` or `base-initrd`, which mounts `/`, then `/gnu/store` and the rest from `file-systems`, and loads `gnu.load=`. No mkinitcpio, dracut or initramfs-tools | NixOS ("nothing to rebuild") |
| Kernel arguments | `--root=<UUID or label>`, `--system=/gnu/store/...-system`, `--load=/gnu/store/...-system/boot`, plus the config's `kernel-arguments`. Older releases also write `gnu.system=` and `gnu.load=` (*check* 1.5.0's) | none |
| Boot loader | `grub-bootloader` (BIOS, `grub-install` from the store onto the MBR) or `grub-efi-bootloader` (`grub-install --efi-directory=/boot/efi --bootloader-id=Guix`, *check* the id), or `grub-efi-removable-bootloader`. Also `extlinux`, `u-boot` and `depthcharge` on other boards: out of scope | NixOS GRUB (store GRUB) |
| grub.cfg | `/boot/grub/grub.cfg` (a link into the store? *check*), written by `install-bootloader` on each `system init`, `reconfigure` and `switch-generation`. The first `menuentry` is the current generation ("GNU with Linux-Libre K"). A `submenu "GNU system, old configurations..."` lists every other generation by number and date. Each entry does `search --fs-uuid --set UUID` (root identified by UUID), `--label` (by label), or `--file` (by device name; *check* which form each `file-system` spelling gives). Then come `linux .../bzImage --root=... --system=... --load=...` and `initrd .../initrd.cpio.gz`. On a Btrfs subvolume root, the store paths carry the subvolume's prefix (`/@/gnu/store/...`) | NixOS (BIOS), but with the kernel paths in the store |
| /etc | Mostly links into `/etc/static` → `/gnu/store/...-etc`. `/etc/fstab` is generated from `file-systems` (*check* that it exists, which entries it has, and that the root is among them). `/etc/config.scm` is ours, by convention | NixOS |
| Users | `guixbuilder01`…`10` in group `guixbuild` (the daemon's build users); `/etc/passwd` is rebuilt at activation from the config | NixOS (`nixbld`) |
| Install | The installation ISO (`guix-system-install-1.5.0.x86_64-linux.iso`, with a GPG `.sig`) runs the TUI installer on tty1 and a passwordless root shell on the other ttys. The manual's "manual installation" is partition, mount on `/mnt`, `herd start cow-store /mnt`, write `/mnt/etc/config.scm`, then `guix system init /mnt/etc/config.scm /mnt` (substitutes from `ci.guix.gnu.org` and `bordeaux.guix.gnu.org`). The binary tarball `guix-binary-1.5.0.x86_64-linux.tar.xz` (with `.sig`) puts the same tools on another distribution's live system | NixOS (`nixos-install` from a live system) |
| Firmware | BIOS and UEFI; Secure Boot unsupported (Guix's GRUB isn't signed) | |

## What GX1-GX5 found (2026-11-14)

**The ISO.** `guix-system-install-1.5.0.x86_64-linux.iso`, 1,188,261,888
bytes, SHA-256 `107e0a8082f03a10b15c1fb9383d2d752c1cdeda41b8db575a15550e1c2d8b4a`
(pinned in `make-guix.sh`); its `.sig` is a good signature by Efraim
Flashner's key `A28BF40C3E551372662D14F741AAE7DCCA3D8351` from GNU's keyring
(`gnu-keyring.gpg`, kept beside it in `/bkoscratch/rebuild-inputs/guix15/`
on Chopin and Cinqcent). Read offline:

- os-release: `ID=guix`, `NAME="Guix System"`, **no `VERSION_ID`**
  (Decision 5's `""` holds). `/etc/fstab` exists, generated, a link into
  the store.
- grub.cfg's entries boot with **`root=`, `gnu.system=`, `gnu.load=`**
  (not `--root=`); a top-level `search --fs-uuid`/`--label` before the
  entries, and a commented `# search --file` line for the locales.
- `parameters` is `(boot-parameters (version 1) ...)`; its
  `kernel-arguments` hold only the configuration's own; the root is
  `root-device`.
- Shepherd 1.0.9; the profile has wget, sfdisk, parted, mkfs.*, btrfs,
  cryptsetup, `grub-install` (package **`grub-pc-2.12`**, manifest name
  `grub-pc`), `halt` and `reboot` but **no `poweroff`** (vm-update,
  vm-lib.sh's `vm_halt` and ht1.sh's `vm_down` fall back to `halt`).
- **No serial login:** the installation image's Shepherd has
  `term-tty1`-`tty6` only (the installer on tty1, the manual on tty2,
  mingetty root logins with no password on tty3-tty6), no `term-console`.
  So Decision 1's path 1 runs as: QEMU boots the ISO's kernel and initrd
  with `console=ttyS0` for the kernel's messages, and
  `guix/console-type.py` logs in on tty3 by the QEMU monitor's `sendkey`,
  confirms by a marker echoed to `/dev/ttyS0`, and types the line that
  fetches `guix/install.sh`, its output sent to the serial console.
- Without a virtio RNG the image's activation sat for minutes at
  `ssh-keygen`'s "gathering entropy": the install VM has one.

**The guests** (`make-guix.sh FLAVOR WORK_DIR`; `guix system init` with
1.5.0's substitutes in ~5 min, the whole build ~6 min; 1.4 GiB store, 1.8-1.9
GiB qcow2; built on /bkoscratch with a 1 GiB RAM-disk reservation, the RAM
disks being full):

| | `guix15` | `guix15-bios` |
|---|---|---|
| qcow2 SHA-256 (both hosts) | `ede38aaa...0c8e` | `91d722e2...f9df` |
| Layout | GPT: ESP vfat `/boot/efi`, swap, / ext4 | GPT: BIOS boot, swap, Btrfs `guixroot` with `@` (256), `@home` (257), `@gnu` (258) |
| grub.cfg | `search --fs-uuid --set U`; `linux /gnu/store/...-linux-libre-6.17.12/bzImage root=U gnu.system=... gnu.load=... console=tty0 console=ttyS0,115200n8` | `search --label --set guixroot`; paths `/@gnu/store/...`; **`root=guixroot`** (the bare label) |
| Boot loader | `EFI/Guix/grubx64.efi` (+ our `EFI/BOOT/BOOTX64.EFI` copy); NVRAM `Boot0001 "Guix"` in `uefi-vars.fd` (grub-install wrote it: no efibootmgr on the image or the guest) | GRUB in the MBR and BIOS boot partition; `/boot/grub/i386-pc` holds **`boot.img` and `core.img`** |
| fstab | root and ESP by UUID | the three subvolumes by label, **no swap line** (swap by UUID in config.scm only) |
| `/gnu/store` | `ro,noatime` bind of `/gnu/store` | `ro,noatime` bind of `@gnu`'s `/store` |

- **No GRUB in the installed store.** `guix system init` ran the
  installation image's `grub-install`, and a reconfigure's GRUB is
  garbage. So Decision-time "BIOS GRUB from the store" can't work on
  Guix: **load runs the rescue's `grub-bios-setup --directory
  /boot/grub/i386-pc`** on the restored source's own `boot.img` and
  `core.img` (the rescue's Ubuntu 26.04 base has it), which writes Guix's
  own GRUB at the new disk's sector addresses; a dump without them is a
  plan problem. NixOS's arm is unchanged.
- **BIOS: / keeps its partition number** (a limit for users, found
  2026-11-24 by BackShot2's review). Guix's BIOS `core.img`, as
  grub-install made it with `/` a plain partition, finds `/boot/grub` by
  that partition's number: guix15-bios's prefix is `(,gpt3)/@/boot/grub`.
  It is in the LZMA-compressed kernel and modules, followed by
  Reed-Solomon redundancy, and load can't remake it (the store's GRUB is
  gone; grub-bios-setup patches only its sector addresses). So a restore
  onto a layout that numbers `/` (or `/boot`) otherwise would stop in
  `grub rescue`. Since 2026-11-24 `bko-holt dump` decodes the prefix
  (`load/grubprefix.rs` `core_prefix`, `lzma.rs`) and records the number
  as `boot.store.core_img_part` (`"gpt3"`; null when the prefix searches
  instead, or there is no core.img), and load refuses, as a plan
  problem, a layout whose `/boot` (else `/`) partition has another
  number. A dump from before has no `core_img_part`, and load can't
  check it. UEFI has no such limit (load renumbers grubx64.efi's prefix,
  above).
- Shepherd's `herd status` sections: `Started:`, `Stopped:`, `Failed:`,
  `Running timers:`, `One-shot:`, one ` X NAME` line each.
- 28,503 store files with nlink > 1 (deduplication), as expected.
- `compress=zstd` on `@gnu`'s fstab line has no effect (Btrfs takes the
  first mount's options); kept as the configuration says.
- **vm-update:** the first `guix system reconfigure` after `guix pull`
  aborts as a "downgrade": 1.5.0's commit `d58da8a` is on its release
  branch, not an ancestor of master's. `in-guest.sh` passes
  `--allow-downgrades` (the pull just took the head).

**GX3 (golden plans):** `holt/tests/corpus/guix15` and `guix15-bios`, from
dumps of the live guests (run `gx3`, Chopin, a static bko-holt 0.2.6 from
this tree), the same bytes from two builds, 0 leak findings; both plans
have no problems. `guix15`'s boot stage runs nothing in the chroot and
makes the `\EFI\Guix\grubx64.efi` entry; `guix15-bios`'s is one
`grub-bios-setup`, with three subvolumes and the swap from the partition
table.

**GX5 (SticTest1):** `testvm/stictest1/guix15` and `guix15-bios` (one
`inner.sh`), both archivers, both hosts: guix15 23 PASS / 5 LIMIT / 0
FAIL, guix15-bios 24/5/0 (run `gx5b`). A store-like tree (mtime 1,
0444/0555, a `.links` of 1285 entries, 4285 linked files) and a 200 MiB
copy of the real store came back with every link count, inode grouping,
mtime and mode, with restic-bko too. Guix has no python3, getfattr,
setfacl, setcap, setpriv or runuser: sockets are made by guile, the
non-root run is `chroot --userspec`.

**GX6 (HoltTest1, 1Obscure):** `guix15` PASS `gx6-2` (Chopin) and
`gx6-4` (Cinqcent), `guix15-bios` PASS `gx6-5` (Chopin) and `gx6-6`
(Cinqcent); RAM-disk peaks 5.6 and 4.7 GiB (`ram-sizes.tsv` D 7 and 6, MEM
4). Found on the way: Guix has no efibootmgr, so ht1.sh reads the booted
NVRAM entry from efivarfs (`nvboot-efivars.sh`); `herd status` is the boot
state (Shepherd arm); `gx6-3` (Cinqcent) once lost one 4 KiB hole in a
hard-linked store file in rustic-bko's restore, not seen again in `gx6-4`
(a rustic-bko follow-up). **The previous generation boots too:** the
source, then the restored disk alone, boot the generation before the
current one, picked on GRUB's serial menu ("GNU system, old
configurations...", Down, Enter, Enter) and compared by GUIX_STATE (booted
and current store system, the profile's link, root= and where gnu.system=
leads): `guix15` `gx6-14` (Chopin) and `gx6-16` (Cinqcent), `guix15-bios` `gx6-15`
(Chopin) and `gx6-17` (Cinqcent), PASS.
`guix system switch-generation` was tried first and dropped: it rebuilds
the boot loader's files from substitutes (gx6-11/12 waited past 10 min),
writes the profile link relative and grub.cfg's `gnu.system=` by the
profile's link.

## What GX8 found (2026-11-14): Guix on the Thinkpad, by bootstrap

The Thinkpad runs Guix System 1.5.0, installed the manual's foreign-distro way
(Decision 1's path 2) from the BackOtter rescue stick, not from Guix's ISO:
`testvm/realworld/guix-bootstrap.sh` (as root on the stick: `SERIAL TARBALL
KEYS_DIR HOSTNAME`). CachyOS before it is in the library
(`cachyos-20261113-223735`, PASS).

- **Hardware under linux-libre:** both wired NICs need no firmware: the
  onboard Intel I219 (`8086:0d4f`, e1000e) and the USB ASIX AX88179
  (`0b95:1790`, cdc_ncm, the one plugged in). Wi-Fi (AX201, iwlwifi) and
  Bluetooth have no firmware and don't work; the images are wired-only
  anyway. Secure Boot is off on the laptop (Guix's GRUB is unsigned).
- **The tarball:** `guix-binary-1.5.0.x86_64-linux.tar.xz`, 135,985,908
  bytes, SHA-256 `aa41025489c5061543e9c48873eaa829b900b2da75d40f9648913622f5f47817`,
  a good signature by the ISO's signer (`A28BF40C...8351`, GNU's keyring);
  in `/bkoscratch/rebuild-inputs/guix15/` on Chopin and
  `backshot1/guix/` on mybig512. Its Guix calls itself `1.5.0rc1` (`guix
  --version` on the installed system too).
- **The bootstrap:** the tarball unpacks into
  `/mnt/var/tmp/bko-guix-bootstrap` on the target, bound onto `/gnu` and
  `/var/guix`, so the daemon's store is on the NVMe, not the stick's 3.8 GiB
  RAM overlay (it peaked at 1.4 GiB); ten `guixbuilder` users, the daemon
  backgrounded, the `ci` and `bordeaux` keys from the tarball's
  `share/guix/`. `guix system init` took 779 s (524 MB of substitutes;
  `ci.guix.gnu.org` "somewhat slow" at times). The script deletes the
  bootstrap store at the end. The stick has every tool it needs but `fuser`.
  The first try stopped at `guix system init` ("missing root file system":
  a `set -u` slip left `/` and `/home` out of `config.scm`); the fix is in
  the script, and that run was resumed from the config step by hand. Since
  then the script also turns the swap off and unmounts the target at the
  end, and `guix-bootstrap-qemu.sh TEST_IMG TARBALL WORK_DIR` rehearses it
  end to end in QEMU: a `--test` rescue image and a blank 40 GiB NVMe disk
  (serial `BKOGUIXTEST`), then that disk alone from its NVRAM entry. PASS
  on Cinqcent 2026-11-14 (224 s; SSH with the fixed host key, `ID=guix`, no
  Shepherd service stopped or failed, `/gnu` on `@gnu`, BootCurrent the
  `\EFI\Guix\grubx64.efi` entry).
- **Layout (the user's OK):** GPT, 1 GiB ESP (vfat `GUIXESP`) at
  `/boot/efi`, 8 GiB swap, the rest Btrfs `guixroot` with `@` (256) at `/`,
  `@home` (257) and `@gnu` (258) at `/gnu` (`needed-for-boot?`), all
  `compress=zstd` and by UUID; no encryption, no desktop. GRUB
  (`grub-efi-bootloader`) wrote `EFI/Guix/grubx64.efi` and NVRAM `Boot000F
  "Guix"`, first in BootOrder, with the stick's own grub-install. The boot
  entry reads the kernel and initrd at `/@gnu/store/...` (the top level's
  path), `root=` the Btrfs UUID; `/gnu/store` is the `ro,noatime` bind of
  `@gnu`'s `/store`. This is the one combination the guests don't have: UEFI
  with the `@gnu` subvolume.
- **The configuration:** `/etc/config.scm` (dhcpcd, avahi, openssh with root
  by the BackShot1 key only, python, efibootmgr, btrfs-progs; Europe/Paris,
  `us`); the fixed host key put in `/mnt/etc/ssh` before the first boot, so
  the controller's pinned `bs1-thinkpad` key matched at once. First boot from
  NVRAM by itself; `thinkpad.local` resolved over mDNS; `herd status` has no
  stopped or failed service. Guix 1.5's sshd is inetd-style (`sshd -i` per
  connection).
- **`bs1-adopt`'s Guix arm** (by `os-release` `ID=guix`): writes
  `/etc/backshot1/system.scm`, which `load`s `/etc/config.scm` and returns
  it with the hostname, openssh, avahi and the three packages (any openssh or
  avahi service of its own gives way), and runs `guix system reconfigure
  --allow-downgrades` on it, then restarts `ssh-daemon`. That made
  generation 2, which booted by itself from the same NVRAM entry. **The first
  reconfigure took 17 min:** even with `--allow-downgrades` it checks the
  channel's history, which clones Guix's repository into
  `~root/.cache/guix/checkouts` (a 464 MB pack, then libgit2 indexing it,
  CPU-bound); later ones reuse it. A reconfigure from `/etc/config.scm` alone
  would drop BackShot1's settings.
- **BackShot1's scripts on Guix:** `bs1-common`'s PATH adds
  `/run/current-system/profile/{sbin,bin}` and `/run/privileged/bin`;
  `package_list` is the system generation's closure (`guix gc --requisites
  /run/current-system`, 387 items), as NixOS's; `failed_units` reads `herd
  status`'s `Failed:` section; `bs1-manifest` has Guix's own lists (the
  account files and `/etc`'s links remade at each activation, the daemon's
  `var/guix/db`, gcroots and temproots), picked when the baseline has
  `var/guix/profiles/system` (and `/run`'s state, below); `bs1-qemu.py` reboots with `reboot` and powers
  off with `halt` where there is no systemctl or poweroff. `preflight` is
  OK, `UNLOCK=none`; it lists `/gnu/store` beside `/gnu` (the bind, since
  every Btrfs FSROOT counts), a redundant mount in the tree, as NixOS's
  `/nix/store`. The runs will be named `guix-STAMP` (no `VERSION_ID`).
- **bko-holt for BackShot1:** a static-pie glibc build (`RUSTFLAGS="-C
  target-feature=+crt-static"`, `--target x86_64-unknown-linux-gnu`) of main
  9718f04, 0.2.6, SHA-256 `80ee6a4d...9161`, staged in `backshot1/bin/`
  (the old one in `bin.prev-20261114`); its `dump --only-disk nvme0n1` on the
  Thinkpad reads the GRUB on UEFI, both generations' entries and the ESP.
  rustic-bko 0.11.4+backotter.11 is unchanged. Rebuild from main before the
  run if holt has moved.
- **BackShot1: PASS** (run `guix-20261114-114854`, restore
  `20261114-115247`). Phase 1: 111,534 files, 5.3 GiB (1.3 GiB added to the
  repository), `check --read-data` OK, 57 s in all. Plan: three subvolumes,
  nothing run in the chroot, one `efibootmgr --create` ("Guix", which
  became `Boot0028` beside the old identical `Boot000F`: cosmetic, as on
  CachyOS). Phase 2 about 2 min. Verify: every check ok, 124,651 files
  compared. **The first verify failed** on 547 paths, all a boot's runtime
  state: Guix mounts no tmpfs on `/run` or `/var/run`, so udev's database,
  `/run/setuid-programs`, `/run/privileged`, `current-system`, PID files and
  nscd's caches are on `/` and in the backup, and the restored boot rewrote
  them. `GUIX_EXPECTED` gained `run/*`, `var/run/*`, `var/db/nscd/*`; then
  0 unexpected.
- **Both generations boot from the restored disk.** Guix's `grub.cfg` reads
  no grubenv and the system has no `grub-reboot`, so as the ostree check
  does, the default was pointed at the submenu's entry for one boot (`set
  default="1>0"`), and the file put back byte for byte (SHA-256 and mtime)
  afterwards: generation 1 booted (`/run/booted-system` its store system,
  the profile still on generation 2, no service stopped or failed), then
  generation 2 again, and a second verify passed. The firmware took
  `Boot000F` (the identical entry) both times.
- **Rehearsal after the fact:** `bs1-qemu.py --virtio` on `guix15` PASS on
  Cinqcent 2026-11-14 (run `guix-20261114-134825`, the pinned Test2
  `--test` rescuer, static bko-holt 0.2.6): adopt, preflight, backup,
  refusals, plan, restore, boot from NVRAM, avahi, and verify with 261,547
  files and 0 unexpected. The real run went first.

## guix15-luks (2026-11-24)

Asked for by the user on 2026-11-24 (Decision 3's "add `guix15-luks`"):
an encrypted Guix guest, tested hands-free, and a BackShot1 drive unlock
for Guix.

**What Guix's own installer makes** (read in 1.5.0's sources on the ISO,
`gnu/installer/parted.scm`, `gnu/packages/cryptsetup.scm`,
`gnu/bootloader/grub.scm`, `gnu/system/mapped-devices.scm`):

- The guided "encrypted" schemes run `cryptsetup -q luksFormat FILE
  KEY-FILE` and nothing more. Guix's cryptsetup is configured
  `--with-default-luks-format=LUKS1`, so that is **LUKS1** (PBKDF2,
  aes-xts-plain64, the iteration count cryptsetup benchmarks). Guix's GRUB
  2.12 has no Argon2 (its `luks2.mod` says "Argon2 not supported"): LUKS2
  with Argon2id, cryptsetup's usual default, wouldn't boot.
- The volume is a `mapped-device` by its LUKS UUID, target `cryptroot`,
  type `luks-device-mapping`; the file systems on it are named
  `/dev/mapper/cryptroot` with `(dependencies mapped-devices)`.
- `/boot` and the store are inside the volume, so GRUB opens it:
  `grub-install` runs with `GRUB_ENABLE_CRYPTODISK=y`, which puts a
  `cryptomount -u UUID` in the core image, and `grub.cfg` starts with
  `insmod luks`, `insmod luks2` and `cryptomount -u UUID` for each store
  device. Then the initrd opens it again with `cryptsetup open` (a key
  file first when `#:key-file` is given, the prompt when that fails or
  there is none). **So the passphrase is typed twice per boot** unless the
  configuration adds a key file to the initrd (`bootloader-configuration`'s
  `extra-initrd`, a cpio GRUB reads from the opened volume).
- GRUB 2.12's `cryptomount` takes a key file (`-k FILE`), which is what the
  BackShot1 drive unlock below uses.

**The guest** (`make-guix.sh guix15-luks`, the installer's layout with what
our other guests have):

| | `guix15-luks` |
|---|---|
| Firmware | UEFI (`--uefi --no-secure-boot`), `grub-efi-bootloader`, NVRAM entry "Guix" in `uefi-vars.fd`, and the `EFI/BOOT/BOOTX64.EFI` copy as `guix15`'s |
| Layout | GPT: 512 MiB ESP (vfat) at `/boot/efi`, 2 GiB swap (plain, by UUID: the installer's encrypted scheme makes none, ours has one so that the swap checks have something), the rest **LUKS1** opened as `cryptroot` |
| In the volume | Btrfs `guixroot` with `@` (/), `@home`, `@gnu` (`/gnu`, `compress=zstd`, `needed-for-boot?`), each by `/dev/mapper/cryptroot`: the Thinkpad's Guix layout (UEFI with `@gnu`), which no guest had |
| Unlock | typed twice, on the serial console: GRUB's "Enter passphrase for hd0,gpt3 (UUID):" (OVMF's console, which QEMU's serial carries) and the initrd's cryptsetup. `console-passphrase` (letters and digits); `console-boot.py` types it at both |

**What load must do:**

- **The volume:** load makes LUKS1 again with the dump's cipher, key size,
  hash, payload offset and UUID (commands.rs `luks()`), and opens it as
  `cryptroot` (the dump's dm name), so every `/dev/mapper/cryptroot` in
  the configuration, the generations' `root=` and grub.cfg's
  `cryptomount -u` stay valid. The passphrase is `--key-file
  cryptroot=FILE` (ht1's `console-passphrase`), or typed. It must stay
  something GRUB opens: LUKS1, PBKDF2. The keyslot's PBKDF2 iterations
  are the source's (the dump's `keyslot_iterations`, `luksFormat
  --pbkdf-force-iterations`, as LUKS2's keyslot cost already was), not a
  count benchmarked in the rescuer: GRUB's cryptomount spends on it what it
  did on the source (since 2026-11-24; before, load gave LUKS1 no count).
  So is the volume key digest's (the header's mkDigestIterations, the
  dump's `mk_iterations`: 394795 on the guest): luksFormat sets it itself,
  to 1000 whenever the keyslot's count is forced, and no option names it,
  so load gives luksFormat a volume key of its own (`--volume-key-file`,
  in its run directory) and then `bko-holt luks1-digest` sets the count
  and a digest to match (PBKDF2-HMAC-SHA-256, the header's salt), checks
  the key against the header first, and the key file goes (HoltTest1
  glk3/glk4 found the 1000; SHA-256 headers only, another hash keeps
  cryptsetup's count with a note).  A SHA-256 count past 10,000,000
  (`luks1digest::ITERATIONS_MAX`; cryptsetup's own are about 1e5 to 1e6)
  is a plan problem, so a damaged or crafted dump can't hold the
  assemble stage for hours after luksFormat (ext-audit 013).
- **GRUB:** nothing to remake. `grubx64.efi`'s prefix names the volume
  (`(cryptouuid/HEX)/@/boot/grub`, HEX the LUKS UUID without dashes, read
  in the built guest's image), not a partition number, so
  `store_grub_prefix` (which does nothing when `/boot` is on LUKS) is
  right to leave it. The NVRAM entry is made as `guix15`'s.
- **No crypttab:** Guix has none, so load knows no key file of the
  system's own (a configuration with `#:key-file` would lose that keyslot:
  see the BackShot1 design, which avoids needing one).

**Tests:** HoltTest1 (1Obscure), then Test2 as `guix15`'s: `classes.json`
(uefi, Obscure), `holt/spec.json`, `guest/spec.json`, SticTest's manifests
and limits, the corpus golden plan, `ram-sizes.tsv`, estimates. ht1's
previous-generation check picks GRUB's menu with `console-keys.py
--passphrase`, which types the passphrase before and after the menu.

**BackShot1's drive unlock, family G** (bs1-luks; [[bs1-luks-unattended]]):
both of Guix's unlocks must take the key with nobody typing, and the
restored system must too.

- **GRUB, from the drive:** a `bootloader` of our own in
  `/etc/backshot1/system.scm` (adopt's Guix file, which loads
  `/etc/config.scm`), inheriting `grub-efi-bootloader` with an installer
  that runs Guix's own first and then writes `EFI/Guix/grubx64.efi` again
  with `grub-mkimage` from the same GRUB, its embedded configuration
  `search --label` for the backup drive, `cryptomount -k
  (DRIVE)/backshot1/keys/disk-passphrase -u UUID`, and, when there is no
  drive or the key fails, Guix's own `cryptomount -u UUID` (the prompt).
  Every `guix system reconfigure` writes it again, and the restore brings
  it back with the ESP (load runs nothing in the chroot on Guix UEFI).
- **The initrd, from the opened volume:** `extra-initrd`, a cpio holding
  the same bytes as `disk-passphrase`, kept on the root (mode 600), and the
  mapped device's `#:key-file` naming it. GRUB reads it only after the
  volume is open (by the drive or typed), so without the drive the
  passphrase is typed once, at GRUB. The key is the passphrase's bytes, so
  the restore's new header (formatted with `--key-file
  cryptroot=disk-passphrase`, bs1-common's `layout_keys`) opens with it:
  no keyslot of its own to keep.
- **Evidence:** GRUB's configuration records how it opened the volume
  (`save_env` to a 1 KiB environment block on the ESP), which
  `bs1-verify --unlock` reads.

## What guix15-luks found (2026-11-24)

The guest, its Test2 registration and BackShot1's family G, built and
tested on 2026-11-24.  What the runs found, in order:

- **vm-mount lost /gnu and /home** (HoltTest1 `glk1`, Chopin): every
  fstab line is `/dev/mapper/cryptroot`, the root's own device, which
  vm-mount didn't take for the root's, so it mounted / alone and the
  backup had no store; the restored GRUB stopped at "file not found".
  Fixed in 4b66165 (an fstab spec equal to /'s is on the root's device).
- **LUKS1's volume key digest iterations** (`glk3` Cinqcent, `glk4`
  Chopin, each one judged field): the header's `mkDigestIterations`
  came back 1000, not the source's 394795.  luksFormat sets that count
  itself (1000 whenever `--pbkdf-force-iterations` is given, which
  11e57a1 gives LUKS1 for the keyslot) and no option names it.  Fixed in
  c2e9302: load gives luksFormat a volume key of its own
  (`--volume-key-file`, in its run directory) and `bko-holt luks1-digest`
  sets the count and a PBKDF2-HMAC-SHA-256 digest to match, after
  checking the key against the header; the key file goes before `open`.
  SHA-256 headers only (another hash keeps cryptsetup's count, with a
  note).  HoltTest1 `glk5` Cinqcent and `glk6` Chopin then PASS: both
  generations booted on each side, 0 differences.
- **Harness, Test2:** Shepherd lists `sshd-N`, one finished connection of
  the inetd-style sshd, as stopped, which ht1.sh read as a down service
  (HoltTest2 t2h-20261124T1449-d9fd's first attempt; 752fa85 leaves them
  out); the shared SticTest1 inner.sh printed guix15-bios's BIOS
  whole-system LIMIT on this UEFI guest (LIMIT-NEW; 752fa85).
  GuestTest2's first runs classed the guest's new boot and update lines
  (LUKS prompts, Btrfs on dm-N, Shepherd's shutdown), read one by one.
- **BackShot1 family G** (`bs1-qemu.py --virtio --luks-typed`, Cinqcent):
  five rehearsals failed before the PASS (`guix-20261124-154640`), each at
  a different step:
  1. the LUKS step's `guix repl` stopped with "record ABI mismatch":
     `load` takes a compiled copy of `/etc/config.scm` from Guile's cache
     (`~/.cache/guile/ccache`) while it is newer than the file, and that
     copy was another Guix's.  `system.scm` and the LUKS step now use
     `primitive-load` (bs1-adopt, bs1-luks).  The same could have stopped
     a guix15 reconfigure after a `guix pull`;
  2. the second reconfigure built `cryptsetup-static` and the build
     failed: bs1-common's PATH took the system profile's `guix` (the guix
     package of whatever Guix built the system, an older pinned commit),
     so the first reconfigure downgraded the system and the next had no
     substitutes.  bs1-common now puts root's own `guix` (the pulled one)
     first;
  3. adopt's initrd check said the key's name wasn't in the initrd when
     it was: `gzip -dc | grep -q` under `pipefail`, gzip killed by SIGPIPE
     (now `grep -c`; `unlock_how G`'s `tr | grep -q` too);
  4. `grub-mkimage` makes an image with a memdisk say prefix
     `(memdisk)/boot/grub`, whatever `-p` says (GRUB 2.12, checked on
     Debian's too), so the second adopt found no `(cryptouuid/...)` prefix
     in BackShot1's own image, and the image would have looked for
     `grub.cfg` in the memdisk.  The memdisk script now sets the prefix
     to Guix's own before `configfile` (normal reloads its module lists
     on a prefix change), and adopt reads it back from there;
  5. GRUB didn't find the drive at all ("search --label: no such
     device"): OVMF connects only the devices QEMU's bootorder names, and
     only the internal disk had a bootindex.  The rehearsal now gives the
     drive the last bootindex on those boots (a laptop's firmware connects
     its USB disks); on real firmware with a fast boot that skips USB
     storage, GRUB would ask instead, as without the drive.
  Then: the source unlocked by the drive with nothing typed (GRUB with the
  drive's key, the initrd with the cpio's), asked once without it, backed
  up, restored from the stick, booted from NVRAM unlocked by the drive,
  and asked once without it.  The real Thinkpad wasn't touched.
- **The image:** `bko-holt` in the Linux rescue image must carry 11e57a1
  and c2e9302 for a LUKS1 restore to keep both iteration counts; the
  image of 2026-11-24 (d001100) has neither.  `HoltTest2 guix15-luks+img`
  on it (t2h-20261124T1616-385b, Cinqcent, from a copy with guix15-luks
  added to `holt.img_panel.linux`; both attempts) failed on that alone:
  `mk_iterations` 394795 -> 432580 and 425558, the image's cryptsetup
  benchmark.  So guix15-luks wasn't put in ImgTest2's panel on that
  image.  The image of that evening, `20261124.ca71b73` (holt-bin
  promoted from ca71b73 after HoltTest2 t2h-20261124T1720-8aa2, 100 of
  100 cells, and haiku6 in t2h-20261124T1839-f86e), carries both:
  ImgTest2 linux t2i-20261124T1901-90ae PASS (four boot modes), and the
  whole Linux panel t2h-20261124T1905-f91b PASS, 9 of 9, guix15+img,
  guix15-bios+img and guix15-luks+img (cinqcent-20261124T191725Z-bb50e85a,
  both counts kept by the image's own cryptsetup) among them.  guix15-luks
  joined the panel in 1f2e990 (classes.json, estimates, test2.md,
  README, test_plan's count, as cbd6ec6 did for guix15 and guix15-bios).
- **Runs that passed** (2026-11-24): HoltTest1 `glk5` Cinqcent, `glk6`
  Chopin; HoltTest2 t2h-20261124T1548-1919 Chopin (with guix15 and
  guix15-bios, re-keyed by 332e612, 4b66165 and 752fa85: both PASS) and
  t2h-20261124T1604-3d90 Cinqcent; SticTest2 rel14
  t2s-20261124T1521-bb61 Chopin (with guix15 and guix15-bios) and
  t2s-20261124T1541-4c77 Cinqcent; GuestTest2 t2v-20261124T1449-a1fd
  Copland and t2v-20261124T1521-79fd Cage (each a PASS once its new log
  lines were read and classed); BackShot1 rehearsals
  `guix-20261124-154640` (guix15-luks) and `guix-20261124-155839`
  (guix15), Cinqcent.
- **BackShot2 leaves it out, for now.**  bs2's LUKS model is LUKS2's only
  (`edits.LuksGeometry` and `geometry.luks2` refuse LUKS1: its header
  could never drift, and nothing models a LUKS1 payload offset or what
  `luks1-digest` keeps), and taking a third Guix source means its shape in
  the family's fixtures and golden (`tests/corpus_cases.py`,
  `tests/golden/guix.json`), HOME's host assignment (Test2's
  `test_split_hosts` holds it), and a first round of tier 0 to 2 runs that
  type the passphrase at each boot: about half a day, real new work, for
  a later lane (testvm/backshot2/README.md).  HoltTest1 and HoltTest2
  cover its restore meanwhile.

## The Thinkpad on LUKS: guix-bootstrap.sh --luks (2026-11-25)

The user asked for Guix System 1.5.0 on the A100 with its root encrypted,
installed from the stick, and then BackShot1 on it (family G).
`guix-bootstrap.sh --luks` gives it `guix15-luks`'s layout: the ESP and the
8 GiB swap stay plain, and the third partition (`guixcrypt`) is LUKS1 opened
as `cryptroot`, holding Btrfs `guixroot` with `@`, `@home` and `@gnu`.  The
configuration has one `mapped-device` (by its LUKS UUID,
`luks-device-mapping`), and the file systems are on `/dev/mapper/cryptroot`
with `(dependencies mapped-devices)`.  `grub-efi-bootloader`, no
`extra-initrd`, and everything else as the plain install (root by key, the
fixed host key, avahi, dhcpcd), which is what bs1-luks's `lk_guix` takes for
family G.  The passphrase is never in a file: `prepare` partitions and
prints the `cryptsetup luksFormat --type luks1 --cipher aes-xts-plain64
--key-size 512 --hash sha256` and `open` line (the guest's cipher and key
size), the person runs it (typing `keys/disk-passphrase`'s bytes), and
`install` wants `cryptroot` open on that partition.  It checks that GRUB's
image has the prefix `(cryptouuid/HEX)/@/boot/grub`, and closes the volume
at the end.  The plain mode's `config.scm` is byte for byte what it was.
The tarball (checked again with gpgv on 2026-11-25) is on mybig512 in
`backshot1/guix/`, beside the script, the `.sig` and `gnu-keyring.gpg`: the
drive's re-staging of 2026-11-16 had dropped that directory.

`guix-bootstrap-qemu.sh --luks` rehearses it: prepare, then the printed lines
with a throwaway passphrase from a file, install's two refusals (not LUKS1,
not open), install, then the disk alone under `console-boot.py`, which
types at GRUB's prompt and the initrd's.  `BKO_GUIX_KERNEL_ARGUMENTS` puts
`console=ttyS0` last there only, so the initrd's prompt reaches the serial
console.  It checks both prompts, `cryptroot` open, `/` on it, the plain
swap, and bs1-luks's own `lk_guix_eval` on `/etc/config.scm`.  **PASS** on
Cinqcent 2026-11-25, first run: install 236 s; GRUB and the initrd each
asked and were answered; SSH with the fixed host key; `/` the `@` of
`/dev/mapper/cryptroot`; no Shepherd service stopped or failed; Boot0003
`\EFI\Guix\grubx64.efi`; `lk_guix_eval` read `bootloader grub-efi`,
`extra-initrd -` and `md 1 luks UUID cryptroot -`.

## guix15-lvm and guix15-zfs (2026-12-01)

Asked for by the user on 2026-12-01 (items 1 and 2 of that day's Guix
list; item 3 is Decision 10). Built by `make-guix.sh` from the same 1.5.0
ISO, `rebuild-one.sh` recipes beside the other three (both share
`rebuild-inputs/guix15`), the guix15-luks way: a build, then the first
`vm-update`, then vm-store.

| | `guix15-lvm` | `guix15-zfs` |
|---|---|---|
| Firmware | UEFI, `grub-efi-bootloader`, NVRAM "Guix" in `uefi-vars.fd` plus the `EFI/BOOT/BOOTX64.EFI` copy | the same |
| Layout | GPT: 512 MiB ESP, 2 GiB plain swap, the rest **LUKS1** (`cryptroot`, as guix15-luks's: the installer's `luksFormat`, PBKDF2) holding an **LVM PV**: VG `guixvg`, LV `root` 10 GiB **ext4** `/`, LV `home` 4 GiB **XFS** `/home`, 3.5 GiB of the VG left free | GPT: 512 MiB ESP, 2 GiB swap, 9 GiB **ext4** `/` by UUID, the rest (8.5 GiB, type Solaris /usr & Apple ZFS, name `zfs`) the pool **`guixzfs`**: `guixzfs` (mountpoint none, canmount off, lz4, xattr=sa, posixacl, atime off, ashift 12), `guixzfs/home` at `/home`, `guixzfs/data` at `/data` (zstd) with `guixzfs/data/projects` |
| config.scm | `mapped-devices`: the LUKS volume by UUID (`luks-device-mapping`), then `(mapped-device (source "guixvg") (targets (list "guixvg-root" "guixvg-home")) (type lvm-device-mapping))`; the file systems by `/dev/mapper/guixvg-root` and `-home` with `(dependencies mapped-devices)` (the manual's LVM form); `lvm2` in `packages` | `(kernel linux-libre-lts)`, `(kernel-loadable-modules (list (list zfs "module")))`, `zfs` in `packages`, a one-shot Shepherd service `zfs` (below); tester `(create-home-directory? #f)` |
| Boot | the passphrase typed twice on the serial console, GRUB's ("Enter passphrase for hd0,gpt3 (UUID)": `load.cfg`'s `cryptomount -u UUID`) and the initrd's ("Enter passphrase for /dev/vda3"); `console-boot.py` types both. **`grubx64.efi`'s prefix is `(lvmid/VG-UUID/LV-UUID)/boot/grub`**: the LVM ids of guixvg and its root LV, not a partition number (no renumbering, as guix15-luks's `cryptouuid`), so a restore must keep both LVM UUIDs as well as the LUKS UUID, or GRUB stops in rescue | nothing typed; the kernel is linux-libre-lts 6.12.62 |
| What it adds | LVM-on-LUKS (Guix's initrd does it: `lvm vgchange -ay` from `lvm2-static` after `cryptsetup open`, both boot mapped devices since `/` depends on them, in list order), `root=/dev/mapper/guixvg-root` and grub.cfg's **`search --file`** (the store device is a `/dev` name, which `ensure-not-/dev` drops: no `--fs-uuid` or `--label`), ext4 store paths without a subvolume prefix, XFS on an LV, free extents | a ZFS pool that Guix itself never sees in `file-systems` or fstab (imported and mounted by a service), linux-libre-lts, a kernel module outside the kernel package |

**Guix's ZFS, as the channel has it (read 2026-12-01):** 1.5.0 has the `zfs`
package (`gnu/packages/file-systems.scm`, OpenZFS **2.3.4**;
`zfs-auto-snapshot` 1.2.4 beside it) and nothing else: **no
`zfs-service-type`, `zfs-configuration` or ZFS loader service**, in 1.5.0 or
at the channel's head (Codeberg master: `gnu/services/linux.scm` has no ZFS,
and there is no `gnu/services/file-systems.scm`; the 2021 series that would
have added one, bugs 45643 and 45692, was never merged). `base.scm` only maps
the file-system type `"zfs"` to the zfs package for fsck utilities. The
package is `#:substitutable? #f` ("the license terms don't allow for
distributing it"), so every system that has it **builds it locally** (in
the install: inside `guix system init`'s 550 s), and `#:linux
linux-libre-lts`: its module is built against **linux-libre-lts** (1.5.0:
6.12.62; head: 6.18.64, with zfs 2.4.4), which is therefore the newest
kernel the package builds against and the kernel the guest must run
(`(kernel linux-libre-lts)`; the default linux-libre, 6.17.12 in 1.5.0,
7.3.5 at head, wouldn't load the module). The module is the package's
`module` output, given as `(list zfs "module")` in `kernel-loadable-modules`.
What a ZFS service would do is a `simple-service` in config.scm: a one-shot
Shepherd service `zfs` (requirement `udev`, `file-systems`) that runs the
kernel's modprobe helper (`/proc/sys/kernel/modprobe`, as
`kernel-module-loader` does) on `zfs`, `zpool import -a -N`, then `zfs mount
-a`. Guix can't put `/` on ZFS (its initrd has no ZFS), so `/` stays ext4.
The installation image's kernel (6.17.12) has no ZFS either, so the pool is
made by `make-guix.sh` on the first boot over SSH (`zfs-setup.txt`), with
tester's home on it (from `/etc/skel`, made writable), and the guest is
rebooted once so that `first-boot.txt` is a boot that imported and mounted
the pool by itself (since 2026-12-02 the build compares the two boots'
`/proc/sys/kernel/random/boot_id` and fails if they match; the published
image predates that check). The pool's hostid is 0 (Guix writes no `/etc/hostid`).

**vm-update:** `in-guest.sh#Guix`'s hold (a head whose packages the servers
haven't built) leaves `zfs-*` out of the packages it counts: zfs is never
substituted, so counted it would hold guix15-zfs forever; each reconfigure
that moves zfs or linux-libre-lts builds it in the guest. **The first update
of a fresh Guix guest never reached head** (found on these two, and so
true of every Guix guest's first update until now): before the first pull
`/root/.config/guix/current` doesn't exist, so the shell found and hashed
the system profile's `guix` (the 1.5.0 release's guix package, commit
230aa37), and `describe`, the dry run and the reconfigure all ran it, which
says "rolling back channel 'guix' from d58da8a... to 230aa37..." and
reconfigures to that commit's packages, not the pull's (061ec46 that day).
The run still passed (a new generation, 3 packages changed). in-guest.sh
now does `hash -r` after the pull; a later update was already right (the
link exists then).

**Built 2026-12-01** (`rebuild-on build`, hosts by pick-host, the checkout's
testvm/ by `--testvm`):

- `guix15-zfs` on Cinqcent: install 635 s (`guix system init` 550 s, zfs
  2.3.4 built in it, linux-libre 6.12.62 and its module builder from the
  servers), the build with the pool's first boot and reboot 701 s; 3.0 GiB
  qcow2. The pool's first-boot import: Shepherd's `zfs` one-shot done,
  `/home`, `/data`, `/data/projects` mounted, ONLINE. This build copied
  tester's skeleton files read-only (mode 444, as the store has them);
  make-guix.sh now makes them writable, as activation would, from the next
  build on.
- `guix15-lvm` on Cage, the third try: install 240 s (`guix system init`
  153 s, 16 MB downloaded: the ISO's store had the rest), the build 365 s;
  2.1 GiB qcow2; GRUB's and the initrd's prompts each typed once. The first
  try (Chopin) stalled 15 min in a 26.5 MB substitute download at 8.4%
  (stopped; a network flake, as `bordeaux.guix.gnu.org: host not found` in
  the zfs install the same minute); the second (Czerny) booted fine but
  failed make-guix.sh's own check (lsblk shows no FSTYPE for dm devices:
  the checks now read findmnt).
- Shipped to Chopin's `vms/` (`rebuild-on ship`, SHA-256 checked), then
  two real `vm-update`s on Chopin (`--hosts ''`): the first (25 min) the
  rolled-back one above, the second after the `hash -r` fix took head
  061ec46 (70 packages changed each): **guix15-zfs** to linux-libre-lts
  **6.18.64** with **zfs 2.4.4 built in the guest** (the pool stays at
  2.3.4's features, not upgraded), **guix15-lvm** to linux-libre **7.3.5**,
  each with generations 2 and 3 (in-guest.sh keeps two). Test2 ledger
  rows chopin-20261201T222347Z-70cda025 and -222646Z-42c6b5d6 (first),
  chopin-20261201T225835Z-35faa28b and -225333Z-601c06ca (second). Both
  host mounts (vm-mount --ro) found every file system: guix15-zfs five
  (ext4 /, the ESP, the pool's three datasets), guix15-lvm three (the
  LUKS volume opened by console-passphrase, guixvg's two LVs, the ESP).
- vm-store (published from Chopin, relinked on cinqcent, cage, czerny and
  choubox; not yet pushed to Bigfoot): **guix15-zfs g85d6e544315895d7**,
  **guix15-lvm g2bec4f6187df5865** (the first update's gf2b2579162852d8e
  and ga498964bac8a1f13 before them).
- Dumps for the corpus: `bko-holt dump` of each published guest live on
  Czerny (its vm-run-options, a copy of its install's UEFI variables, the
  disk under `--snapshot`, the image's SHA-256 the same before and after;
  holt-bin's static bko-holt 0.2.6, `8d6c4c2f...`), no warnings, run
  `gxnew2`: `czerny:/bkoscratch/holttest1d/gxnew2/GUEST/dumps/src.json`
  (collect-dumps.sh's place; `logs/layout.txt` beside it). Both dumps have
  `boot.store` with generations 2 and 3; guix15-zfs's has the pool from
  its labels and from `zpool` (the profile's tools), guix15-lvm's the VG
  with its ids (their golden plans and registration: below).
- `vm-update`'s fingerprint dump fails on both ("bko-holt dump supports
  only ..."): `/bkoscratch/holttest1d/bin`'s bko-holt (VM_UPDATE_HOLT_BIN)
  predates Guix's row, as on the other Guix guests; not a failure of the
  update.

**Registered 2026-12-02** (Test2, HoltTest1, SticTest1, the corpus; no run
of any of them yet):

- Corpus (holt/tests/corpus/guix15-lvm, guix15-zfs, index.tsv run `gxnew2`,
  result `dump`): the two dumps above, built twice on Czerny from a private
  directory (provenance.tsv by hand, as gentoo's), the same sha256 both
  times (src.json `9691ec11...` and `ff5ea8db...`), check_plan ok (21 and
  17 identifiers); leakscan 0 findings on all five default hosts (Czerny
  with the raw dumps' identifiers) and on the Mac with the git e-mail.
  Golden plans blessed from HEAD's load (a clean copy, not the working
  tree): only these two were new, no invariant broken. guix15-lvm's plan
  makes LUKS1 again (the source's cipher, offset, UUID and keyslot
  iterations, then `luks1-digest` for the digest's 452753), then
  `pvcreate --uuid` and `vgcfgrestore` with the source's VG and LV ids, so
  grubx64.efi's `(lvmid/...)` prefix still names the restored LV (a
  HoltTest1 run is what proves it boots); only the `Guix` NVRAM entry at
  boot. guix15-zfs's makes the pool with the source's features, properties
  and GUID (`zpool reguid -g`), its three datasets, mounts them, and exports
  the pool at close for the guest's `zfs` service to import.
- Test2: classes.json holt family Obscure, `uefi`, the Linux `img_panel`
  (19 +img cells), and guix15-zfs in `needs_host_zfs` (vm-mount reads its
  pool with the host's zpool); guest/spec.json and holt/spec.json (the
  harness of guix15-luks; guix15-zfs without console-boot.py: nothing
  typed); SticTest manifests.json and limits.json; estimates.tsv, all est.
  from guix15-luks's and guix15's figures; counts 88 -> 90 sources, 95 ->
  97 guests (plan.py, README, tests, world.py; the p2 goldens re-blessed:
  each gains the two cells, no other cell's key moved).
- HoltTest1: ram-sizes.tsv est. (D 6 and 8, MEM 4), README 1Obscure,
  holttest1all.batch's h1obscure line. ht1.sh needs no change: its Guix
  path (two generations, the passphrase from `console-passphrase` at GRUB
  and the initrd) keys on /var/guix, not the name, and the boot state's
  `zpool status -x` holds the pool on both sides.
- SticTest1: stictest1/guix15-lvm and guix15-zfs (guix15-luks's check.sh,
  the shared guix15/inner.sh, which gives each its own whole-system LIMIT
  line); the fixture stays on ext4 scratch disks like their roots, so the
  ZFS pool's datasets aren't in SticTest.
- BackShot2: both are the Guix family's (tests/golden/guix.json draws
  them), but `classify()` skips them without an edit: guix15-lvm "later"
  (LUKS1, as guix15-luks), guix15-zfs A3 (its pool).

**Their first SticTest2 (t2s-20261204T0357-996b, Cage): HARNESS, grub
rescue on both.** OVMF on vm-run's fresh variable store took the
removable-media path `EFI/BOOT/BOOTX64.EFI`, which `guix/install.sh` copies
from `EFI/Guix/grubx64.efi` once, at the install. Their updates took head
(the first time a Guix guest did: before `hash -r`, every update rolled
back to the release's guix), whose GRUB is 2.14: the reconfigure rewrote
`EFI/Guix/grubx64.efi` and `/boot/grub/x86_64-efi`'s modules, never the
copy, so 1.5.0's GRUB 2.12 core loaded 2.14's modules: "error: symbol
`grub_memcpy' not found." On an overlay of guix15-zfs the copy differed
from the binary (dated the install, 22:26, against the update's 23:56) and
booted to grub rescue; with the binary's bytes at the copy it booted to
sshd with its pool ONLINE. vm-update's reboot hid it: that boot keeps the
run's variable store, where the reconfigure's grub-install had just written
a `Guix` entry (`Boot0007 "Guix" ... \EFI\Guix\grubx64.efi` in vmu2's
serial.log). guix15, guix15-luks and guix15-bios hadn't taken head yet, so
still boot; guix15 and guix15-luks would have broken the same way at their
next update (guix15-bios's GRUB is in the MBR, rewritten by every
reconfigure).

Fixed in `update/in-guest.sh`'s Guix: after everything that installs GRUB
(the reconfigure, `delete-generations`), a copy at `EFI/BOOT/BOOTX64.EFI`
that differs from `EFI/Guix/grubx64.efi` takes its bytes, a `step:` line, so
the update merges. The two images were repaired by an update that boots
through the install's own NVRAM entry: `vm-update --ship --guest-vars`
(the guest's `uefi-vars.fd`, on a copy), which the broken copy can't stop.

With both booting, their SticTest2 on Chopin (t2s-20261204T0459-8358)
FAILed 9 checks each on "No space left on device": the fixture lives on the
guest's root (`/var/tmp/st1`), and `compare/torture.sh`'s 1 GiB of random
data, which neither compresses nor deduplicates, landed seven times (the
source, four restores, two repositories at 1.1 GiB each) on roots of 9.8
GB (guix15-lvm's LV) and 8.8 GB (guix15-zfs's partition) that also hold
the store and /root. torture.sh's `TORTURE_BIG_MB` (default 1024) sets its
size; guix15-lvm's and guix15-zfs's check.sh set 128, while guix15,
guix15-bios and guix15-luks keep the 1 GiB case on Guix. inner.sh records
the size in `st1/info`, with the root's use at the start, at its peak (all
of the fixture still in place) and at the end, and the blocks the sparse
file and big-random take in the source and each restore.

## What already works, and what doesn't

**bko-holt `dump`:**

- `osrel.rs` `SUPPORTED` (`:121` is NixOS's row) has no `guix` row, so
  dump refuses it. It needs `("guix", "", "Guix System")` if there is no
  `VERSION_ID` (or `"*"` for a future one, as Chimera: Decision 5). The
  `refuses_other_systems()` list string and the doc comment get a line too.
- `sys.rs:43` `SYSTEM_PATH` has `/run/current-system/sw/{sbin,bin}`
  (NixOS), not Guix's `/run/current-system/profile/{sbin,bin}`. Without it
  a Guix dump finds no `btrfs`, `cryptsetup` or `efibootmgr`, which was
  NixOS's subvolume bug (a8d84e1). Add both. Also check
  `/run/setuid-programs`, which nothing needs. HoltTest1's dumps run on
  the source as well as in the rescuer (`--disk`), so both paths matter.
- `boot.rs:186` `installed_packages()` returns nothing on Guix. That's not
  fatal (NixOS's dump has the same gap), but `PACKAGES` drives the plan's
  notes and the judge. Proposed: a `guix_packages()` reading the current
  generation's `profile/manifest`, by `/var/guix/profiles/system` resolved
  under the dump's root, never `/run`. It needs a small S-expression reader
  for its entries, which are positional: `("grub" "2.12" "out"
  "/gnu/store/...-grub-2.12" (propagated-inputs ...) ...)` (*check* the
  manifest version 1.5.0 writes). `PACKAGES` gains
  Guix's names: `grub`, `grub-efi`, `linux-libre`, `cryptsetup`,
  `btrfs-progs`, `e2fsprogs`, `efibootmgr`, `shepherd`. `fingerprint.py`
  mirrors them.
- `kernels_json()` knows `/boot/vmlinuz-*`. Guix has none. Proposed: on a
  store system, record each generation's number, kernel store path,
  initrd store path and kernel arguments from its `parameters`, so the
  plan can name them and the judge can check they came back. This also
  covers NixOS, which records nothing like it today.
- `detect_loader()`: BIOS GRUB from the MBR works as for NixOS. For UEFI,
  `EFI/Guix/grubx64.efi` (*check*) is GRUB by the ESP check that already
  knows `grubx64.efi`. Record `/boot/grub/grub.cfg`'s `search` lines (the
  kind, UUID or label) for the plan's check below.
- Btrfs subvolumes: the subvolume list now works on NixOS, given the tools
  on the path. The `fstab` `subvol=` fallback (a8d84e1) needs Guix's
  `/etc/fstab` (*check*).
- The read-only `/gnu/store` bind mount shows in a live dump's mount table
  as a second mount of the root file system. It must be recorded as a bind
  mount and never planned as a file system (*check* what `mounts.rs` makes
  of it; NixOS has the same mount on `/nix/store`, so it probably already
  works).

**bko-holt `load`:**

- **Initramfs:** nothing to rebuild. Each generation's initrd is a store
  item, restored with `/`. This is the NixOS note
  (`load/commands.rs:2639-2640`) with Guix's wording.
- **UEFI GRUB:** nothing runs in the chroot. The chroot has no
  `/run/current-system`, and nothing needs to run: `grubx64.efi` comes
  back with the ESP, and `grub.cfg` and the store's kernels come back
  with `/`. (Corrected 2026-11-24, BackShot2: the image's core doesn't
  find `/boot/grub` by the root's UUID; its embedded prefix is
  `(,gpt3)/boot/grub`, the partition by number, since grub-install ran
  with the ESP on `/`'s disk. A layout that numbers `/` otherwise ended
  in grub rescue, BackShot2's `fail-006`; load now sets the prefix's
  partition to `/`'s in the image, and in its EFI/BOOT copy when the
  dump's ESP inventory says that is a copy (`same_as`; on a shared ESP
  the fallback can be another system's GRUB, left as restored), `bko-holt
  grub-prefix`, `load/grubprefix.rs`. On BIOS the same prefix is in
  core.img, compressed, and isn't renumbered: see "BIOS: / keeps its
  partition number" below.) Only the NVRAM entry is made (`efi_entries`), plus
  `nixos_removable`'s copy to `EFI/BOOT/BOOTX64.EFI` under `--removable`.
  This is NixOS's arm (`:2716`).
- **BIOS GRUB:** the boot code is installed from the store's own GRUB, as
  NixOS's arm does (`:2660`). The changes are the path,
  `/gnu/store/*-grub-2.*/sbin/grub-install` (`sbin`, not `bin`; *check*),
  and the choice of GRUB: the one the current generation's boot loader
  names, not the newest in the store. Guix can hold several GRUB builds,
  and `grub-efi` has no `i386-pc`. The current generation's `parameters`
  or provenance names it (*check*). Failing that, the newest one with
  `lib/grub/i386-pc`, as NixOS does. `grub.cfg` stays as restored.
- **A check, not a command:** every `search --fs-uuid`/`--label` in the
  restored `grub.cfg` must name a file system the layout will make with
  that UUID or label. A `search --file` entry is fine as long as the path
  exists. One that doesn't is a problem in the plan, as PikaOS's
  `check_refind_uuids()` does for `refind_linux.conf`. Also each
  generation's `--root=` argument, for the same reason.
- The SELinux `setfiles` step (`:2784`) is skipped for Guix, as for NixOS.
  The atimes and LVM-devices steps are harmless: `chroot $t sh -c` works
  because Guix has `/bin/sh`.
- `guix system reconfigure` and `switch-generation` are never run by load.
  They need the daemon, and they would reinstall GRUB onto the source's
  device names, which is NixOS's `switch-to-configuration` problem.

**The archivers:**

- **Hard links:** rustic-bko restores regular-file hard links by (device,
  inode) (docs/design/bazzite.md). restic's restorer has a hardlink index
  too (*check* that a whole-store restore comes back linked, by comparing
  `find /gnu/store -type f -links +1 | wc -l` before and after). A restore
  that breaks them still boots: the daemon tolerates `.links` entries with
  nlink 1 (*check*). But the store would grow by the deduplicated bytes,
  and SticTest1's node-parity check would show it. Memory: one map entry
  per linked inode, est. 50-100 k on a minimal system. That's far below
  Bazzite's ~240 k, but [[openbsd-restore-oom]] is a reminder to measure
  it in the rescuer.
- **mtime 1, read-only modes:** every store file has mtime 1 and modes
  0444/0555, and the directories are 0555. Both archivers already restore
  mtimes exactly and set directory modes after their contents (NixOS's
  store passes). SticTest1's fixture adds such a tree anyway, since it's
  every file on the system here.
- `/var/guix/db/db.sqlite` must match the store. A dump of a stopped or
  offline system (HoltTest1's `--disk` dump, BackShot1's phase1) is
  consistent. A live backup while the daemon writes isn't, which is the
  same as any database.

**`redact.rs`:** `guix` joins `release_label()`'s `SYSTEMS` (the ISO's
volume label is `Guix_image`, *check*), and `gnu` and `guix` join
`GENERIC_HOSTS` if the installer suggests either (*check*; our guests set
their own hostnames). Our partition labels are generic (`esp`, `root`,
`swap`) and need nothing. These are shared lines ("Shared lines").

**The rescue image:** no change ([[one-kernel-rescue]]). linux-libre
doesn't matter to it, since the rescue's own kernel runs the restore.

**bko-holt on Guix itself:** HoltTest1 runs the static (`+crt-static`)
bko-holt. Guix has no `/lib64/ld-linux-x86-64.so.2`, so a dynamic glibc
binary won't start. A static one will (*check*: a static glibc binary that
does NSS lookups for names looks for `nss` modules it won't find; bko-holt
reads `/etc/passwd` itself, *check*). If it doesn't run, the fallback is
the static musl build NixOS's BackShot1 got (`--target
x86_64-unknown-linux-musl`, [[nixos-backshot1]]). **No musl build is
proposed unless GX1 shows it's needed** (Decision 7).

## Guests

Two (Decision 2). Both are built from the 1.5.0 installation ISO
(Decision 1), then moved to the current channel by `vm-update` (GX1's
`--try`), so the guest has two generations from the start: the install
and the update. The ISO, its `.sig` and the signer's key fingerprint go in
`/bkoscratch/rebuild-inputs/GUEST/`, with the SHA-256 pinned in the script
on first download. GPG checks the `.sig` against a pinned fingerprint (the
release signer's, *check*), the way Mint's signed sums are checked.

| Guest | Layout | What it covers |
|---|---|---|
| `guix15` | UEFI (`--uefi --no-secure-boot`), GPT: 512 MiB ESP at `/boot/efi`, 2 GiB swap, / ext4 by UUID. `grub-efi-bootloader`. Two generations | the manual's default layout: UEFI GRUB kept from the ESP, `grub.cfg`'s `search --fs-uuid`, store kernels, Shepherd, the hard-linked store |
| `guix15-bios` | BIOS, GPT with a 1 MiB BIOS boot partition, 2 GiB swap, / **Btrfs** with subvolumes `@` (/), `@home`, `@gnu` (`/gnu`, `compress=zstd`). The root is identified by label, `grub-bootloader` on `/dev/vda`. Two generations | the store GRUB's `grub-install` on BIOS, `search --label`, subvolume-prefixed store paths, the subvolume list from `/run/current-system/profile/sbin/btrfs`, `/gnu` on its own subvolume (the read-only store bind mount over it) |

How they are built (Decision 1):

1. **Guix's own installation ISO, unattended over the serial console**
   (recommended). A new `testvm/make-guix.sh FLAVOR ISO WORK_DIR` boots
   the ISO under QEMU (OVMF for `guix15`, SeaBIOS for `guix15-bios`;
   `MEMORY=4096`; `DISK_SIZE=20G`). It uses the ISO's own kernel and initrd
   (paths read from the ISO's `grub.cfg`), with that entry's arguments plus
   `console=ttyS0,115200n8`. `%base-services`' agetty then gives a root
   login on ttyS0 with an empty password (*check*). `console-boot.py` logs
   in and runs `curl http://10.0.2.2:PORT/install.sh | sh` (*check* that
   curl or wget is on the image; else Guile's `(web client)`). A new
   `testvm/guix/install.sh` partitions, makes the file systems (and the
   subvolumes), mounts on `/mnt`, `herd start cow-store /mnt`, and writes
   `/mnt/etc/config.scm` from a template (`testvm/guix/config-FLAVOR.scm`).
   The template has: the layout, the boot loader, `openssh-service-type`
   with root's key and `PermitRootLogin prohibit-password`,
   `kernel-arguments` with `console=ttyS0,115200n8`, the host name, a
   `tester` user, `dhcp-client-service-type`, and swap. Then `guix system
   init /mnt/etc/config.scm /mnt`, then BACKOTTER-INSTALL-OK, as
   `arch/install-live.sh` does. That gives the manual's own path, the
   release's Guix, cow-store (so the closure is copied to the target, not
   held in the live system's RAM), and the boot loader as Guix installs
   it. est. 20-40 min per build, mostly substitute downloads (~1.5-2.5 GiB,
   *check*).
2. **`make-bootstrap.sh guix` from the Arch live ISO**, as nixos2605 is
   (the fallback). The binary tarball unpacked on the live system, its
   build users and daemon, the substitute keys authorized, then `guix
   system init`. The store either sits in the live system's tmpfs (≥6 GiB
   RAM) or on a bind mount of the target, a hand-made cow-store. That's
   more of Guix's setup to copy by hand, but no console to drive. +0.25 d.
3. **The TUI installer by hand once**, kept as a pinned image: not
   rebuildable by `rebuild-one.sh`, so not recommended.

Each guest gets `rebuild-one.sh` lines (and the ISO check), the rebuild
inputs on both hosts, `holttest1d/ram-sizes.tsv` rows (est. D 6-8, MEM 4;
measured in GX6), `classes.json` entries (`uefi`/`bios` and the
`Obscure` group, in the batched Test2 pass), both hosts by `vm-store`
publish ([[four-host-farm]]: Guix needs no OpenZFS, so all four hosts can
run it), and a GuestTest1 grade.

**vm-update:** a new `# t2-section: Guix` in `update/in-guest.sh`, before
the other package managers, as NixOS's is:

- `guix pull`, then `guix system reconfigure /etc/config.scm`.
- `guix system delete-generations` keeps the newest two, then `guix gc`.
  It runs before the reconfigure (all but the current one): it writes
  grub.cfg from Guix's default bootloader-configuration (gfxterm,
  timeout 5), not config.scm's serial terminal, so run after it, it
  left guix15-lvm and guix15-zfs with no serial menu (2026-12-05).
- `herd restart` isn't needed; the next boot runs the new generation.

`guix pull` builds Guix itself from the channel (est. 10-20 min and
~1 GiB on the first pull, less from substitutes, *check*). So an update
costs more than NixOS's. `trim.sh` should allow for a large overlay, as it
does for nixos2605. Other updates:

- **Pin or not:** Decision 6. Recommended: no pin, the channel's head, as
  every rolling guest. A broken head stops the update and names it, as
  Gentoo's source builds do.
  - *Head ahead of the substitute servers (2026-11-24).* A head whose
    packages ci.guix.gnu.org and bordeaux haven't built yet isn't broken:
    on 2026-11-21 master's guix-1.5.0-7.5ceffb6 (with linux-libre 7.3.5,
    qemu-minimal, grub-pc, dwarves and libcap-ng) had no substitute, so
    the reconfigure built guix here until the daemon gave up after 3600 s
    of silence (guix15-bios, t2v-20261121T1624-bd34) or t2 stopped the
    run at 7200 s (t2v-20261121T1316-3466). `in-guest.sh#Guix` now runs
    `guix system reconfigure --dry-run` after the pull; when its "would be
    built" list has a package (NAME-VERSION: not the system's own
    derivations, sources or locale directories), it runs `guix pull
    --roll-back`, says `held back: the substitute servers have no build yet
    of head's ...: kept the previous pull (guix pull --roll-back), no
    reconfigure`, skips the reconfigure and exits 0. Still head, no pin:
    the next update pulls head again and takes it once the servers have
    built it. Exit 0, not 3: vm-update reboots it, its package listing is
    unchanged ("nothing changed; no merge") and GuestTest2's try is a
    PASS, as any update that found nothing to take; 3 means "nothing
    updates this guest" (no reboot, the try a SKIP). The hold's lines are
    in `known-lines.json#guix`. Left open: a package the servers never
    build (CI failing on it) holds the guest for as long, named by that
    line in every run's update.log, with no FAIL.
- `pkgset.sh`: `guix-pkg NAME VERSION` lines from the system profile's
  manifest, and `guix-system PATH`.
- `fingerprint.py`'s `LINUX_KINDS`: `guix`.
- GuestTest2: a store-kernel rule in `t2lib/guest_judge.py` (no
  `/boot/vmlinuz`; the kernels are the generations'), and
  `guest/known-lines.json` lines for Guix's `/etc/static` links.

## Tests

**SticTest1** (`testvm/stictest1/guix15`, `guix15-bios`): one `inner.sh`
and `check.sh` for both, from nixos2605's, reading the layout from the
guest. The scratch disk is laid out like the guest's: ext4, or Btrfs with
the three subvolumes. Its fixture adds a store-like tree with the
following, and the judge checks link counts, mtimes and modes after each
restore:

- files with mtime 1
- 0444/0555 modes and 0555 directories
- a `.links` directory hard-linking a few thousand files

It runs with both archivers on both hosts. `stic/manifests.json`,
`limits.json` and `check-manifests.py`'s count go up by two (51 today;
whoever lands last sets the number).

**HoltTest1:** both guests join **1Obscure** (Decision 4): `classes.json`'s
group, the README's row and HoltTest1All's members. Changes to `ht1.sh`:

- `BOOTSTATE`: a Shepherd arm before `unknown init`, when `herd` is on the
  path. It prints `shepherd`, then `down NAME` for each service that is
  stopped and `failed NAME` for each that failed, sorted. The source's
  lines excuse the restored ones, as the other arms' do (*check* `herd
  status`'s format in the version 1.5.0 ships, and whether `herd status
  --format` or similar is steadier to parse).
- `vm_reboot`: `systemctl reboot || reboot`. Shepherd's `reboot` is the
  command on Guix (*check* how the OpenRC and dinit guests reboot today;
  if they already fall back, nothing changes).
- `HEALTH`: `findmnt`, `mountpoint` and `awk` are in Guix's
  `%base-packages` (util-linux, gawk). It reads `/etc/fstab` (*check* that
  it lists the swap, since "no swap" fails).
- The boot stage boots the restored disk alone: on `guix15` from the
  recreated NVRAM entry, on `guix15-bios` from the MBR.
- **The older generation boots too:** after the default one passes, `guix
  system switch-generation N-1 && reboot`, the same checks, then
  `switch-generation N && reboot`. This is the NixOS rollback check
  (`systemctl reboot --boot-loader-entry=nixos-generation-2.conf` there).
  It runs on the restored system, not by load (*check* that
  `switch-generation` rewrites only `grub.cfg` and doesn't run
  `grub-install` on the BIOS guest; if it does, that's fine on the
  restored disk, whose device name is the same).

`judge.py`: Guix's boot stage writes nothing but `var/log/bko-holt`, so
there are no new `BOOT_STAGE` excuses. `boot/grub/grub.cfg`,
`boot/efi/EFI/Guix/*`, and every file under `gnu/store` and
`var/guix/profiles` must be byte-identical to the source's, which tests
that nothing was regenerated. The store's link counts are checked as
SticTest1's are.

**Test2:** golden plans in `holt/tests/corpus/guix15/` and `guix15-bios/`
(`src.json`, `plan.txt`, their `index.tsv` rows, the corpus README line)
from `bko-holt dump` of each guest. These are made by this work. The
registrations wait for the sibling sessions' **one batched Test2 pass**,
as PikaOS's did: `classes.json` (`uefi`/`bios` lists, `Obscure`),
`holt/spec.json`, `guest/spec.json`, `estimates.tsv`, `t2lib/plan.py`'s
counts, `tests/fixtures/p2/world.py`, and the re-blessed goldens. Done when
two corpus builds have the same sha256, the leak scans are 0 on both
hosts and the Mac, no other plan changes, and Test2's own tests pass. A
holt fake tree in `holt/src/scenarios.rs` (a Guix root with a store,
generations, a `grub.cfg` with store paths) covers the plan in `cargo
test`.

**BackShot1** (optional, later, GX8): the Thinkpad reinstalled with Guix
from the TUI installer. It needs a wired NIC that linux-libre drives
(*check* the Thinkpad's Ethernet). Expected fixes, est.:

- `bs1-adopt`: a Shepherd arm (openssh and avahi are added to
  `/etc/config.scm` and reconfigured, not installed with a package
  manager).
- `bs1-common`'s `package_list`: Guix's manifest.
- BackShot1's own bko-holt: static, as above.
- Rollback check: boot an older generation from GRUB's "old
  configurations" submenu.

A `bs1-qemu.py --virtio` rehearsal on `guix15` on both hosts comes first.

## Shared lines (with the seven sibling sessions)

Per the shared notes folder's `elementary-shared-lines.md`:

- Each system its own row in `osrel.rs` `SUPPORTED` (the second to land
  rebases).
- `redact.rs`'s `GENERIC_HOSTS` and `SYSTEMS` are edited once per session,
  re-read first.
- `classes.json`, the holttest1d README's 1Obscure row and HoltTest1All,
  and `check-manifests.py`'s count are edited one session at a time.

Guix also touches lines nobody else does: `sys.rs`'s `SYSTEM_PATH`,
`load/commands.rs`'s NixOS arms (made into "store system" arms), and
`ht1.sh`'s `BOOTSTATE` and `vm_reboot`. ht1.sh is shared with every
guest, so its edits are additions, re-read right before. Guix doesn't
touch `update_grub()`'s list or `make-from-live.sh`. Before editing any
shared line, append to that note who holds which line.

## Pieces to build (ordered, est.)

| # | Piece | Effort |
|---|---|---|
| GX1 | Fetch the 1.5.0 installation ISO (~1.5 GB, *check*), its `.sig` and the signer's key into rebuild-inputs on Chopin (the user's OK first); verify and pin the SHA-256. Read it offline: os-release, the `grub.cfg` boot entry and kernel arguments, Shepherd's version, the serial agetty, curl or wget, the volume label. Then `make-guix.sh guix15` by Decision 1's path, `rebuild-one.sh`, the `vm-update` Guix section (`--try`: generation 2), and a copy to Cinqcent (the same SHA-256). Settle every *check* that the guest can answer (`/etc/fstab`, `grub.cfg`'s `search` form, `parameters`, the GRUB store paths, hard-link count, `herd status`'s format, whether the static bko-holt runs) and write "What GX1 found" here. Done when it boots alone on both hosts, SSH works, two generations are listed, and `vm-update --try` is ok | 1.25 d (+0.25 d on path 2) |
| GX2 | bko-holt (High-effort subagent): the "store system" predicate with NixOS's and Guix's paths (`SYSTEM_PATH`, the store, the profile root), with NixOS's plans unchanged (its golden plan byte-identical). Also: `SUPPORTED`'s row and tests; `guix_packages()` from the manifest; `PACKAGES` and `fingerprint.py`; generations in the dump; the UEFI and BIOS GRUB arms (the generation's GRUB, `sbin/grub-install`); the `grub.cfg` search and `--root=` check; the SELinux skip; `redact.rs`'s words; and a Guix fake tree in `scenarios.rs`. Done when `cargo test` passes, and the scenario's plan has no initramfs command, no chroot `grub-install` on UEFI, one store `grub-install` per MBR on BIOS, the notes, and the NVRAM entry | 0.75 d |
| GX3 | `guix15`'s golden plan (`holt/tests/corpus/guix15`, its `index.tsv` row); Test2 registrations to the batched pass | 0.3 d |
| GX4 | `guix15-bios`: the build (BIOS, Btrfs subvolumes, label), `rebuild-one.sh`, `vm-update --try`, its golden plan and `index.tsv` row. Done as GX1 and GX3 are | 0.4 d |
| GX5 | SticTest1 entries (the store-like fixture) and runs: both guests, both archivers, both hosts, 0 FAIL; the hard-link counts kept | 0.35 d |
| GX6 | `ht1.sh`'s Shepherd `BOOTSTATE` arm and `vm_reboot` fallback (with `judge-test.py`/shell tests where ht1 has them), and judge.py's byte-identical store and GRUB check. Then HoltTest1 runs (1Obscure) on both hosts: the boot alone, the older generation's boot, RAM peaks in `ram-sizes.tsv` | 0.5 d |
| GX7 | Docs: holt/README.md's supported list, `osrel.rs`'s comment, HoltTest1's 1Obscure row and HoltTest1All, SticTest1's README, `layload.md`'s boot stage (the store system arms), memory (holttest1d index, a guix-support note) | 0.1 d |
| GX8 | *Optional, later:* BackShot1 on the Thinkpad, with the fixes above, the rehearsals, then the run. Done when phase1, plan, phase2 and verify PASS with 0 unexpected, and the current and an older generation boot | 0.5 d + ~1 h of the user's time |
| | *≈ 3.65 d without GX8 (+0.25 d on path 2), ≈ 4.15 d with it* | |

GX2 can start beside GX1 from the facts above, but its golden plan (GX3)
waits for GX1's dump. Each piece is committed on main when its tests pass
and the user says to commit. Nothing is pushed until the user says so.
Source-code changes go to High-effort subagents
([[effort-max-when-it-pays]]). Heavy work runs in `/mnt/bko-ram` under
`cmp-run.sh` reservations (WEAR_TAG `build:guix15` etc.), with finished
guests moved to disk, since Chopin's RAM disk is contended.

**Costs** (est.):

- GX1 and GX4: a 20-40 min build each (`--reserve 8 4`), plus the first
  `vm-update` (10-30 min: `guix pull`).
- Disk: a qcow2 of ~4-6 GiB per guest per host, and the ISO ~1.5 GB per
  host.
- GX5 and GX6: about 1 h of queue per host.
- The user's time: none but the OKs, until GX8.

## Risks

- **Substitute servers.** The install and every update download from
  `ci.guix.gnu.org`/`bordeaux.guix.gnu.org`. If they're slow or missing a
  substitute, Guix builds from source (hours). The rebuild inputs can't
  hold a store. A failing build stops and names the package.
- **`guix pull`'s cost.** Each update first builds Guix itself, so a
  CarpetBeater refresh of these two guests costs more than any other
  Linux guest's (est. 20-40 min each).
- **The serial console path.** If the ISO's agetty doesn't come up on
  ttyS0, or root needs a password there, Decision 1 falls to path 2
  (+0.25 d).
- **Hard links under restic.** If restic restores the store unlinked, the
  guest still boots, but it's larger and SticTest1 marks it. That would be
  a LIMIT for restic, like the courtesy rules in
  [[cross-tool-compat-courtesy]], not a bko-holt failure (bko-holt uses
  rustic-bko).
- **Refactoring NixOS's arms.** Turning `id == "nixos"` into a store-system
  predicate could change nixos2605's plan. GX2's done-condition is
  nixos2605's golden plan byte-identical, plus a HoltTest1 rerun of
  nixos2605 on one host in GX6.
- **A future `VERSION_ID`.** If Guix starts writing one, `""` would refuse
  it. `"*"` accepts any (Decision 5).

## Out of scope

- LUKS: since 2026-11-24 in scope, as `guix15-luks` ("guix15-luks"
  above; Decision 3's "add it", the user's 2026-11-24).
- Secure Boot (unsupported by Guix), nonguix's kernel and firmware, and
  the Hurd.
- Boot loaders other than GRUB (extlinux, U-Boot, depthcharge), and arm64
  and RISC-V.
- Guix the package manager on another distribution: a `/gnu/store` on,
  say, Debian is just files there, and already backed up as such. Only
  Guix System is claimed.
- Home profiles (`guix home`) and per-user profiles: files in `/var/guix`
  and `~`, restored as files, with nothing special.
- BackShot2 cases on Guix: later, through BackShot2All.

## Decisions for the user

1. **How the guests are built:**
   - **Guix's installation ISO, unattended over the serial console**, with
     `herd start cow-store` and `guix system init` (recommended: the
     manual's own path and the release's own tools).
   - Or **`make-bootstrap.sh guix` from the Arch live ISO** with the
     binary tarball, as nixos2605 (+0.25 d: the daemon and cow-store set
     up by hand).
   - Or **one TUI install kept as a pinned image** (not rebuildable).
2. **Guests:**
   - **`guix15` (UEFI, ext4) plus `guix15-bios` (BIOS, Btrfs subvolumes
     with `/gnu` on its own, root by label)** (recommended: the second
     covers the store GRUB's `grub-install`, `search --label`,
     subvolume-prefixed store paths and the Btrfs tools on the profile
     path, for 0.4 d).
   - Or only `guix15`.
3. **LUKS:**
   - **Not now** (recommended: GRUB-unlocked LUKS needs two typed
     passphrases and its own guest; nothing else in this spec needs it).
   - Or add `guix15-luks` now (+0.5 d).
4. **HoltTest1's group:**
   - **Join 1Obscure, beside NixOS** (recommended).
   - Or a new **1X** ("1N" for NixOS and Guix, moving nixos2605 too).
5. **The supported version:**
   - **`("guix", "", "Guix System")`** if GX1 confirms there is no
     `VERSION_ID` (recommended: like Arch and Void; a release that starts
     writing one is checked before it's claimed).
   - Or `"*"`, as Chimera and AerynOS.
6. **vm-update's channel:**
   - **The channel's head, unpinned**, as every rolling guest
     (recommended, [[images-take-os-updates]]). Since 2026-11-24 a head
     the substitute servers haven't built yet is held back for that run,
     not built here (Other updates, "Pin or not").
   - Or a pinned commit, moved by hand (steadier, but stale).
7. **A static musl bko-holt:**
   - **Only if GX1 shows the static glibc build fails on Guix**
     (recommended: HoltTest1's static bko-holt probably runs as is).
   - Or build musl from the start, as NixOS's BackShot1 did.
8. **NixOS's arms:**
   - **Generalized into one store-system arm**, with nixos2605's golden
     plan unchanged as the guard (recommended: one code path, and a third
     such system is a table row).
   - Or Guix arms beside NixOS's, `id == "guix"` everywhere (smaller diff,
     two copies).
9. **BackShot1:**
   - **Later and optional, after the guests pass** (recommended: it needs
     a Thinkpad reinstall and Ethernet that linux-libre drives).
   - Or now, with GX1.
   - Or not at all.
10. **Install guests after 1.5.0** (decided by the user, 2026-12-01):
    no guest installed from a release after 1.5.0 until **Guix 1.6
    ships**. Then the guests are rebuilt from 1.6's installation ISO, and
    one 1.5.0 guest is kept as the upgrade case (a system installed from
    1.5.0 and brought to head by `vm-update`). Until then every Guix guest
    is a 1.5.0 install moved to the channel's head by `vm-update`.
