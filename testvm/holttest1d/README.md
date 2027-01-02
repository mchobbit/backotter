# HoltTest1D: a whole-machine round trip of bko-holt on Debian 13

Status: 2026-11-07.  The plan below is the goal.  What runs today is
`ht1.sh`, an interim driver with its own rescuers; see "Running it today".
It runs HoltTest1D and its siblings, the same test on other systems; see
"The HoltTest1 family".  Runs work in RAM under a reservation, and a pass
keeps only its records (decision 10 of `docs/design/test2.md`, approved
2026-11-07); see "Where a run works, and what it keeps".

HoltTest1D checks that bko-holt can describe a Debian 13 machine and build it
again on blank disks, well enough that a rustic-bko restore onto them boots and
is the same machine.  It covers the disk layout, partition tables, RAID,
encryption, volume management, pools, filesystems with their features, and the
boot loader.  It is the "whole machines" layer of `docs/design/layload.md`'s
Testing section.

`testvm/compare` already does a round trip like this, but its Python
`recreate()` reads the layout off the source's disks directly.  HoltTest1D
gets the layout only from `bko-holt dump`'s JSON, as a real bare-metal
restore must.

## The HoltTest1 family

Each test is HoltTest1D, the same steps and verdicts, with other guests as the
source.  The user named them; a run of one runs `ht1.sh` on each of its
guests.  A guest passes only when every check passes.  Status is as of
2026-11-05, with the Debian (BIOS) and Ubuntu (UEFI) rescuers of
`make-rescuer.sh`.

| Test | Systems | Guests | Status |
|---|---|---|---|
| 1D | Debian 13, Debian 14 (forky, testing), Proxmox VE 9, TrueNAS 25.10 | `debian13`, `debian13-zfs`, `debian13-stack`, `debian13-hostile`, `debian13-4kn`, `debian14`, `proxmox9`, `proxmox9-mirror`, `truenas25`, `truenas25-mirror` | passes (the Proxmox guests on Chopin and Cinqcent only, 2026-11-14: `proxmox9` runs `pve6-10` Chopin and `pve6-12` Cinqcent, `proxmox9-mirror` `pve6-11` Chopin and `pve6-13` Cinqcent, the mirror's disks also booted alone; the ESPs judged by content, `judge.py esp`; docs/design/proxmox.md; the TrueNAS guests on Chopin and Cinqcent only, 2026-11-14: `truenas25` runs `tn6-8` Chopin and `tn6-7` Cinqcent, `truenas25-mirror` `tn6-6` Chopin and `tn6-5` Cinqcent: every boot environment by tree (the inactive ones at `run/bko-be/V`, as dump's backup sources), `judge.py bes`, the ESPs by content, grub.cfg's menu, the config databases, the oldest BE activated and booted; the mirror with `HT_POOLS=boot-pool`, its data pool's disk kept, each boot disk booted alone; docs/design/truenas.md; `debian13-hostile` and `debian13-4kn` since 2026-12-04, HoltTest2 sources only (testvm/make-debian-hostile.sh: GPT names with `"` and `, `, duplicate names and labels, a 0xf0 ESP, LUKS1 with /boot inside and a key file in the initramfs; and a 4096-byte-sector disk, `vm-run --disk-block-sizes`, whose rescuer gives every target and the decoy the source's sector size); `debian14` (Debian 14 forky: make-debian14.sh around debian14-bootstrap-qemu.sh, LUKS2 XFS /, LUKS2 btrfs /home and a LUKS2 ZFS data pool tank, the last two opened by key files, shim and GRUB, the root's passphrase typed on ttyS0 by `console-boot.py`): run `deb14a` on Cinqcent, 2026-12-15, with os/debian14's bko-holt, fsmeta 0 differences and one judged diff (the key-file key slots' argon2 cost on /home and tank) approved by the user 2026-12-15; registered in Test2 2026-12-16, held until its first HoltTest2 run gives its corpus dump; docs/design/debian14.md "The farm guest (debian14)") |
| 1M | Linux Mint | `mint22` | passes |
| 1U | Ubuntu, KDE neon, AnduinOS, elementary OS, Kubuntu, Lubuntu, TUXEDO OS | `ubuntu24`, `ubuntu24-uefi`, `ubuntu24-luks`, `ubuntu26-uefi`, `ubuntu26-zfsmirror`, `ubuntu26-raid` (and `degraded`), `ubuntu26-luks`, `neon24`, `anduinos2`, `elementary8`, `elementary8-luks`, `kubuntu2604`, `lubuntu2604`, `tuxedo` | passes (`neon24`: run `ht1u` on both hosts, 2026-11-14; `anduinos2`: runs `a5-3` Chopin and `a5-4` Cinqcent, 2026-11-14, under Secure Boot with its MOK-signed GRUB kept), but for the elementary OS guests (docs/design/elementary.md, "The elementary OS guests" below): both registered, neither yet run to a PASS. `elementary8`'s first runs, `elem6c2` Chopin and `elem6q2` Cinqcent (2026-11-14), passed every load stage, fsmeta, the lone boot and health, and FAILed "the dumps differ" only on grub.cfg entries os-prober had leaked from the build host into the guest, fixed in make-from-live.sh (1677865); `elementary8-luks` has had no run; `kubuntu2604` (make-kubuntu.sh, Calamares's LUKS2 Btrfs layout, docs/design/kubuntu.md) wired 2026-12-10, held until built and run (ram-sizes.tsv est.); `tuxedo` (make-tuxedo.sh, tux-install.sh's LUKS2 + LVM layout behind an ext3 /boot, docs/design/tuxedo.md) passed HoltTest1 `tux1` on Cinqcent 2026-12-12 with os/tuxedo's bko-holt (fsmeta and judge 0 differences, approved by the user 2026-12-13), wired 2026-12-13, held until published and its corpus dump is in (ram-sizes.tsv from tux1's peak) |
| 1Z | Zorin OS | `zorin18` | passes |
| 1F | Fedora, Rocky Linux, Fedora Kinoite (ostree, Bazzite's base), Ultramarine Linux | `fedora44`, `fedora44-uefi`, `fedora44-raid`, `rocky10`, `rocky10-lvm`, `rocky10-thinlvm`, `rocky10-raid5`, `kinoite44`, `kinoite45`, `ultramarine45` | passes (`rocky10-thinlvm` (`make-rocky.sh --thinlvm`: BIOS, Anaconda's autopart --type=thinp, / XFS on a thin LV in pool00, swap linear, 2026-12-21): not built or run yet, held in Test2; `fedora44-raid` and `rocky10-raid5`: run `raid022`; `kinoite44`: run `bzb6a`; both below; `kinoite45`: run `p3k2` on Clementi, 2026-12-28, 0 differences, approved by the user the same day, no HoltTest2 run yet, below; `ultramarine45` (Ultramarine 45, a Fedora 45 remix: make-ultramarine.sh around ultramarine-bootstrap-qemu.sh, Anaconda's LUKS2 + btrfs with an ext4 /boot, shim and GRUB with BLS entries, its passphrase typed on ttyS0 by `console-boot.py`): run `um1` on Cinqcent, 2026-12-14, with os/ultramarine's bko-holt, fsmeta 0 differences and judge 0 of 819 fields, approved by the user 2026-12-15; registered in Test2 2026-12-15, held until its first HoltTest2 run gives its corpus dump; docs/design/ultramarine.md "The farm guest (ultramarine45)") |
| 1A | Arch, Alpine (3.24, 3.25), AerynOS, Artix (dinit, s6) | `arch`, `alpine324`, `alpine325`, `aerynos`, `artix-dinit`, `artix-s6` | passes; `alpine325` since 2026-12-07 (HoltTest2 t2h-20261207T2305-5977, chopin; its ram-sizes.tsv row is still an estimate) |
| 1C | CachyOS, MX Linux | `cachyos`, `mx25`, `cachyos-zfs` | `cachyos` and `mx25` pass; `cachyos-zfs` (UEFI, Limine, / on ZFS; `make-cachyos-zfs.sh`, 2026-11-13) not run yet: it needs a host with OpenZFS (`needs_host_zfs`) |
| (1All only) | EndeavourOS, Manjaro, Garuda Linux, BigLinux, pearOS | `endeavouros`, `endeavouros-grub`, `manjaro`, `garuda`, `biglinux` (`make-arch.sh --live`: each one's own live ISO, with its installer's defaults), `pearos2611` (make-pearos.sh: its Calamares's LUKS1 layout with /boot inside, docs/design/pearos.md) | passes on both hosts (runs `eosmj1` to `eosmj5`; `garuda`: `ga4-4` Chopin and `ga4-5` Cinqcent, 2026-11-14, with snap-pac's 4 snapshots restored as shared ones; it needs rustic-bko 0.11.4+backotter.11 or later, since rel6's .9 restores the first shared snapshot wrong (`HT_ROUND=t2r-58a6955-3bb01f1-99b9b56` for those runs); the shipped set has it since rel8 (.13); `biglinux`: `bl4-2` Chopin and `bl4-3` Cinqcent, 2026-11-14, with `HT_SOURCE_PREP=prep/biglinux-timeshift.sh`'s 3 Timeshift snapshots left out); `pearos2611` wired 2026-12-12 (os/pearos), held until built and run (ram-sizes.tsv est.) |
| 1V | Void Linux (musl; glibc on ZFSBootMenu) | `void-musl`, `void-zbm`, `void-zbm-enc` | passes (`void-musl`: run `z7a` on all four hosts, 2026-11-15; the ZFSBootMenu guests on Chopin and Cinqcent only, the hosts with OpenZFS: `void-zbm` runs `z7a` on both, `void-zbm-enc` (native encryption, ZBM's passphrase typed by `console-keys.py --passphrase`) `z7b` on both, 2026-11-15, and again as `z7c` (2026-11-16: `void-zbm-enc` on both, `void-zbm` on Chopin) under `judge.py zbm-boot`, which checks the prompts and the key file per boot; both boot environments judged by tree and booted from ZBM's menu on the source and on the restored disk; docs/design/zfsbootmenu.md) |
| 1G | Gentoo Linux | `gentoo`, `gentoo-systemd`, `gentoo-btrfs`, `gentoo-sdboot`, `gentoo-uki`, `gentoo-luks`, `gentoo-ugrd` | passes on both hosts (2026-11-12, bko-holt 7760c9e7c497 and rel6's rustic-bko: `gentoo` runs `g5-3` Cinqcent and `g5-4` Chopin, with GRUB's embedded lvmid that of the restored vg0/root; `gentoo-systemd` `g5-2` Cinqcent and `g5-5` Chopin); both passed again on 2026-12-26, after gentoo-finish.md's GF1 dropped judge.py's Gentoo initramfs mode excuse (cee883b5): `gentoo` on Cage and Czerny, `gentoo-systemd` on Cage and Clementi; the other five are built and pass on two hosts each (2026-12-26 and 27, gentoo-finish.md "Status 2026-12-26"): `gentoo-btrfs` (GF4), `gentoo-luks` (GF6a) and `gentoo-ugrd` (GF7) on Cage and Copland, `gentoo-sdboot` (GF5) and `gentoo-uki` (GF8) on Czerny and Clementi; not published yet, held |
| 1Obscure | Pop!_OS, NixOS, Guix System, Omarchy, Sculpt OS, Redox, openSUSE Tumbleweed, openSUSE MicroOS, openSUSE Aeon, openSUSE Leap 16, Debian 12, Chimera Linux, PikaOS, Kali Linux, Parrot OS, Vanilla OS, Solus, Slackware, Qubes OS, PCLinuxOS, Mageia, KDE Linux, GNOME OS, SteamOS, Tiny Hat, EasyOS, deepin, openKylin | `pop24`, `nixos2605`, `guix15`, `guix15-bios`, `guix15-luks`, `guix15-lvm`, `guix15-zfs`, `omarchy`, `sculpt2610`, `redox`, `tumbleweed`, `microos`, `aeon`, `leap16`, `debian12`, `chimera`, `chimera-uefi`, `chimera-zfs`, `pikaos4`, `pikaos4-luks`, `kali`, `parrot7`, `vanilla3`, `solus49`, `slackware15`, `slackware15-uefi`, `qubes43`, `pclinuxos`, `pclinuxos-bios`, `mageia10`, `mageia10-luks`, `kdelinux`, `kdelinux-luks`, `gnomeos51`, `gnomeos51-tpm`, `steamos3`, `tinyhat64` (plus `tinyhat64+bigger` and `+smaller`: cells c and d), `easyos`, `deepin25`, `openkylin` | passes, but for `steamos3` (wired 2026-12-14, no PASS yet, its HoltTest1 not in Test2 until S8: UEFI, steamcl and two slots, each a read-only btrfs image with its own var and efi, both booted by SteamOS's own `--reboot-other`; docs/design/steamos.md, S7; "The SteamOS guest" below; ram-sizes.tsv from its first run's peaks) and for `gnomeos51` and `gnomeos51-tpm` (on two hosts, 2026-12-09: `gnomeos51` runs `gn7a` Cinqcent and `gn7b` Chopin, `gnomeos51-tpm` `gn7d` Cinqcent and `gn7e` Chopin, all PASS; docs/design/gnome-os.md "What GN7 found": UEFI, shim and systemd-boot with GNOME OS's UKIs, two /usr slots as raw erofs and dm-verity partitions, staged for the backup by `bko-holt rawpart-stage`, the btrfs top level as /; each version booted (the older by `bootctl set-oneshot`), cells a and b; `gnomeos51-tpm` under Secure Boot with its root in LUKS2 sealed to its TPM: cell c, a restored boot on a copy of the source's TPM and uefi-vars.fd that must unlock unattended, and cell d, a new TPM and a setup-mode store, the recovery key typed by `console-boot.py`, GNOME's re-seal, then an unattended boot; docs/design/gnome-os.md, GN7; "The GNOME OS guests" below; ram-sizes.tsv est.) and for `kdelinux` and `kdelinux-luks` (wired 2026-12-09; on two hosts, 2026-12-12: `kdelinux` runs `k7e` Chopin and `k7f` Cinqcent, on /bkoscratch, `kdelinux-luks` `k7d` Cinqcent and `k7g` Chopin, all PASS, docs/design/kde-linux.md "What K7 found": UEFI, systemd-boot with KDE Linux's UKIs, the btrfs top level with an erofs image file and an /etc layer per version, `kdelinux` two versions, each booted (V1 by `bootctl set-oneshot`), `kdelinux-luks` one under gpt-auto's LUKS2 with its passphrase typed by `console-boot.py`; docs/design/kde-linux.md, K7; "The KDE Linux guests" below; ram-sizes.tsv from the runs' peaks) and for `parrot7` (wired 2026-12-12 on branch os/parrot; run `p7a` Cinqcent PASS 2026-12-12, one KNOWN key-slot cost difference, accepted by the user 2026-12-12: Parrot OS 7.5 as BackShot1's `parrot-bootstrap.sh` installs it, UEFI, GRUB 2.14 without shim in EFI/Parrot, LUKS1 holding btrfs `@` and `@home` with /boot inside, the passphrase typed at GRUB's prompt by `console-boot.py` on the source and on the restored disk, the initramfs opening / with `/crypto_keyfile.bin`; unpublished and not in Test2: `HT_GUEST_DIR` names its folder; `logs/judge-parrot.txt` holds its boot chain (`judge.py parrot`), with load's key slot numbers as a KNOWN note; docs/design/parrot.md "The parrot7 guest"; ram-sizes.tsv est.) and for `openkylin` (openKylin 3.0 SP1 as its installer lays it out encrypted, built by `openkylin-bootstrap-qemu.sh`'s GUEST_OUT; run `oky3` Chopin PASS 2026-12-13, fsmeta and judge 0 differences, approved by the user 2026-12-21: UEFI, ostree with two deployments, both booted, LVM in a LUKS2 volume with SM4, which vm-mount opens in a helper VM (`vm-luks-vm`) as the farm hosts' kernels have no SM4; the passphrase typed by `omarchy/type-luks-passphrase.py`; on Chopin alone, unpublished, on /bkoscratch; registered in HoltTest2 2026-12-26, held until its first run there gives its corpus dump; `openkylin-custom`, the unencrypted custom layout, by hand only: run `okc1` PASS 2026-12-20; docs/design/openkylin.md "HoltTest guest") and for `guix15-lvm` and `guix15-zfs` (wired 2026-12-02, not run yet: UEFI, LUKS1 holding LVM with ext4 / and XFS /home, the passphrase typed at GRUB's prompt and the initrd's as on `guix15-luks`; and ext4 / with a ZFS pool for /home and /data that the guest's own `zfs` Shepherd service imports, so `needs_host_zfs`; docs/design/guix.md "guix15-lvm and guix15-zfs"; ram-sizes.tsv est.) and for `aeon` (wired 2026-11-15, not run yet: systemd-boot BLS, LUKS2 sealed to its own TPM; docs/design/aeon.md, A4; "The transactional-update guest" below) and for `qubes43` (on Chopin alone, 2026-12-27: runs `qf7a`, `qf7b` and `qf7c`, all PASS, on /bkoscratch: `ht1-offline.sh`'s Qubes path, below; docs/design/qubes.md "What F6 found"; ram-sizes.tsv from the runs' peaks) and for `slackware15` and `slackware15-uefi` (BIOS with LILO, UEFI with ELILO; docs/design/slackware.md, S6), wired 2026-11-15 and not run yet, and `leap16` (UEFI with Secure Boot through SUSE's shim, btrfs with snapper, SELinux enforcing; docs/design/leap16.md), wired 2026-11-15 and not run yet: `prep/tumbleweed-snapper.sh` is its default prep, and its restored disk must boot under Secure Boot, Enforcing, with no AVC denial beyond ht1.sh's `SELINUX_KNOWN` (`mageia10` on two hosts, 2026-12-03: runs `mga5a` Cinqcent (on the SSD) and `mga5b` Cage, UEFI, GRUB 2 without shim in an ESP at /boot/EFI, booted alone through its own NVRAM entry, docs/design/mageia.md "What M5 found"; `--reformat /=xfs` is refused by design (run `mga5r` Czerny: GRUB reads /boot from /), so it has no reformat cell; `pclinuxos` on two hosts, 2026-12-02: runs `pc6a` Chopin and `pc6b` Cage (UEFI, GRUB 2 without shim in an ESP at /boot/EFI, booted alone from the EFI/BOOT fallback), `pclinuxos-bios` `pc6a` Chopin and `pc6b` Cage (BIOS, an ext4 /boot, XFS / with metadir, the UEFI rescuer's kernel booted by SeaBIOS), and with `HT_VARIANT=reformat-ext4` `pc6r` Chopin and `pc6s` Cage, with a bko-holt built from main (holt-bin's refuses PCLinuxOS until it is promoted), docs/design/pclinuxos.md "What PC6 ran"; `solus49` on both hosts, 2026-11-14: runs `s5-3` Cinqcent and `s5-4` Chopin, under Secure Boot with Solus's MOK, the ESP at /boot out of fstab held byte for byte, booted alone through shim and systemd-boot, docs/design/solus.md; the Chimera guests on both hosts, 2026-11-12: `chimera` runs `c5-1` Cinqcent and `c5-2` Chopin, `chimera-uefi` `c5-3` Cinqcent and `c5-4` Chopin, `chimera-zfs` `c5-5` Chopin and `c5-6` Cinqcent; the PikaOS guests on both hosts, 2026-11-14: `pikaos4` runs `p6-4` Chopin and `p6-5` Cinqcent, `pikaos4-luks` `p6-6` Chopin and `p6-7` Cinqcent, booted alone from the EFI/BOOT fallback, `pikaos4-luks` with its passphrase typed by `console-boot.py`; rEFInd's ESP files and `refind_linux.conf` byte-identical, docs/design/pikaos.md; `kali` on both hosts, 2026-11-14: runs `k5-1` Chopin and `k5-2` Cinqcent, booted alone from the EFI/BOOT fallback with fresh OVMF variables, docs/design/kali.md; `vanilla3` on both hosts, 2026-11-14: runs `v7-1` Chopin and `v7-2` Cinqcent, on /bkoscratch ("The ABRoot guest" below), both roots booted alone, the other picked on GRUB's serial menu by `console-keys.py`, docs/design/vanillaos.md; the Guix guests on both hosts, 2026-11-14: `guix15` runs `gx6-2` Chopin and `gx6-4` Cinqcent (UEFI, booted alone through Guix's NVRAM entry, read from efivarfs by `nvboot-efivars.sh`: Guix has no efibootmgr; `gx6-3` Cinqcent FAILed once on one 4 KiB hole rustic-bko didn't keep in a hard-linked store file, not seen again), `guix15-bios` `gx6-5` Chopin and `gx6-6` Cinqcent (BIOS, GRUB written by `grub-bios-setup` from the source's own images); `guix15-luks` `glk5` Cinqcent and `glk6` Chopin, 2026-11-24 (UEFI, LUKS1 cryptroot holding Btrfs `@`, `@home`, `@gnu`, GRUB's and the initrd's passphrase typed by `console-boot.py`, both generations booted on each side; with bko-holt c2e9302's LUKS1 volume key digest: `glk3`/`glk4` before it FAILed on `mk_iterations` 394795 -> 1000 alone, `glk1` on vm-mount's missing `/gnu` and `/home` before 4b66165; docs/design/guix.md guix15-luks); with the previous generation booted too, picked on GRUB's serial menu ("GNU system, old configurations...") on the source and on the restored disk alone: `guix15` `gx6-14` Chopin and `gx6-16` Cinqcent, `guix15-bios` `gx6-15` Chopin and `gx6-17` Cinqcent, docs/design/guix.md; `microos` on both hosts, 2026-11-14: runs `aeon2c` Cinqcent (a whole run) and `aeon1` Chopin (verify rerun after the fixes; a whole run there still to do), "The transactional-update guest" below, docs/design/aeon.md); `tinyhat64` (Tiny Hat 1.0.9, UEFI: cells a-d by ht1.sh's Tiny Hat block, HoltTest1 passes on chopin and cinqcent 2026-12-07 per docs/design/tinyhat.md TH6; Test2 registered by TH7, 2026-12-08, no HoltTest2 run yet); `easyos` (EasyOS 7.5.3, passes on Czerny alone (run `eo3`, 2026-12-12, bko-holt bba54f10d687; judge result approved by the user), "The EasyOS guest" below); `deepin25` (deepin 25.3.0, immutable, LUKS2 + LVM: make-deepin.sh around deepin-bootstrap-qemu.sh, its passphrase typed on the keyboard, an NVMe disk and virtio-vga; registered 2026-12-14 as a HoltTest2 source only, held until its first run gives its corpus dump: no HoltTest run yet; ram-sizes.tsv est.; docs/design/deepin.md "The farm guest") |
| 1H | Haiku | `haiku6` | passes (run `haiku024`, rustic-bko 0.11.4+backotter.7, which restores the volume root's metadata: Tracker's empty `trash` had made a new BFS volume look used) |
| 1I | illumos | `omnios60`, `omnios60-mirror`, `oi2610`, `oi2610-bios` | all pass, and restore the inactive boot environments as full copies (FO3, 2026-12-03: `omnios60` and `omnios60-mirror` runs `fo3b` Chopin and `fo3c` Cage, `oi2610` `fo3e` Chopin and Cage, `oi2610-bios` `fo3e` Cage and Cinqcent; before, with `omnios58` for `omnios60`: `omnios58-mirror`: run `raid6`, the restored `rpool` ONLINE on both disks; OpenIndiana's two: runs `o5d` on chopin, `o5e`/`o5f` on cinqcent; updated, with two boot environments, `o6a` (`oi2610`) and `o6c-oi` (`oi2610-bios`) on chopin, and `oi2610+img` from the 2026-11-16 illumos image, `o6img2` on chopin and `o7img-oi` on cinqcent; docs/design/openindiana.md) |
| 1BSD | FreeBSD, OpenBSD, NetBSD, GhostBSD, HardenedBSD, DragonFly BSD, AlpineBSD | `freebsd15`, `freebsd15-ufs`, `freebsd15-mirror`, `freebsd15-geli`, `freebsd15-geli-bios`, `freebsd15-geli-ufs`, `openbsd8`, `netbsd11`, `ghostbsd26`, `ghostbsd26-zfs`, `hardenedbsd15`, `hardenedbsd15-zfs`, `dragonfly6`, `dragonfly6-uefi`, `alpinebsd` | passes; `freebsd15-geli` (root pool on GELI, docs/design/geli.md) passes since G5 (`geli3`); `freebsd15-geli-bios` (bsdinstall's BIOS GELI default, onetime swap) and `freebsd15-geli-ufs` (UFS root on GELI with key slot 1, an authenticated key-file `/data`; docs/design/geli2.md) pass on cinqcent (`geli2a`, `geli2b`), cage and copland (`geli2c`), 2026-11-17; `hardenedbsd15-zfs` (ZFS root, `hardenedbsd15`'s twin, 2026-11-15) not run yet; `dragonfly6-uefi` (dragonfly6 on GPT, started by UEFI, 2026-12-28) passes on czerny (`dflygpt2`, 2027-01-01) |

**SteamOS 3** (`steamos3`, docs/design/steamos.md) is wired in ht1.sh and
judge.py (S7, 2026-12-14; "The SteamOS guest" below), and its one run so far
(s7a, Chopin, 2026-12-14) FAILed on one difference between the dumps; Test2's
HoltTest1 doesn't list the guest (S8), so it isn't in `holttest1all.batch`:
run it by hand.  The guest is in Chopin's and Cinqcent's caches only, not in
the vm-store (Decision 13: Valve's EULA).

**The EasyOS guest** (`easyos`, docs/design/easyos.md) is EasyOS 7.5.3 as
`realworld/easyos-bootstrap.sh` installs it, made by `testvm/make-easyos.sh`
from the QEMU rehearsal's disk (copied, then re-keyed offline: the
bootstrap's host key and root's `authorized_keys` in the session layer
rewritten in place).  It is in Czerny's guest cache alone, never in the
vm-store (no vm-update, no publish; the user, 2026-12-12), so it isn't in
`holttest1all.batch`: run it by hand on Czerny.  UEFI without Secure Boot
(Limine), its disk on NVMe as the install's (`--disk-bus nvme`: bko-holt's
tree is `/mnt/nvme0n1p2` and the FAT at `/run/easyos/esp`; ht1.sh maps
`nvme0n1` to the rescuer's `vdb`).  `prep/easyos-overlay.sh` makes a
whiteout and an opaque directory in the session.  ht1.sh's EasyOS block
holds both boots to EasyOS 7.5.3 with the session on the disk
(`.zramtl.flg` 0, the overlay's upper `.session/session1`), sshd, the
marker `/root/bko-persist`, nothing asked and SSH under 240 s from
power-on; the restored MBR code and gap byte for byte, the dumps' kernel,
initrd, sfs, `limine.conf` and `BOOTX64.EFI`, and both file systems' ids,
labels and features (`encrypt` among them) the source's.  `judge.py fs`
excuses only load's log in `/mnt/<dev>/bko-holt` and `.session/tempwork`,
which load restores empty, and, the source's dump being of the running
system (`--easyos-dump`), load's reset of the working directory's running
flags (the user's decision, 2026-12-12): `.XLOADED` `true` written
`false`, its times kept, and a `.fsckme.flg` of `DEV,ext4,` removed (the
guest's snapshot, of its cleanly shut down disk, has none), each required.

**Cinqcent's old runs.** On 2026-11-13 every run dir and run log in
Cinqcent's `/bkoscratch/holttest1d` moved to
`chopin:/bkoscratch/archive/cinqcent-20261113/holttest1d/`, among them
`raid022`, `bzb6a`, `lk1`, `chim3`, `r4all` and the `t2h-*` runs. `bin/`,
`rescuer/`, `queue/`, `ht1-queue.sh`, `peaks.tsv` and the `build-holt-*`
and rescuer build logs stayed. Their qcow2 overlays were flattened first,
so they don't need Cinqcent's guests. The omnios `rescuer.qcow2` and
`rescuer-try.qcow2` overlays in `raid1-firsttry`, `raid3` and `raid5` were
already unreadable, because their backing file
`rescuer/omnios58-reguid.qcow2` had been deleted.

**The RAID guests** (2026-11-07, run `raid1`; `fedora44-raid` and
`rocky10-raid5` again in run `raid022` on Cinqcent, in RAM, with bko-holt
0.2.2), each with a `fresh-install` snapshot on every disk:

- `fedora44-raid` (`make-fedora.sh --uefi --raid`): two disks, /boot/efi
  on md RAID1 with metadata 1.0, /boot on md RAID1, / on btrfs RAID1
  (data and metadata).  Passes.  In `raid1` it failed at `assemble`:
  `load` passed metadata 1.0 `--data-offset=0K`, which mdadm refuses
  (`invalid data-offset: 0K`); fixed in 78018db.  A btrfs RAID1 member's
  own device UUID is new (`mkfs.btrfs --device-uuid` sets it only for a
  single device), and `judge.py` ignores it.
- `ubuntu26-raid` (`make-ubuntu.sh --uefi --raid`): four disks, an ESP on
  each (GRUB kept on all four), md RAID10 (near-2) holding LVM with / ext4
  and swap.  Passes, and passes `degraded`.
- `rocky10-raid5` (`make-rocky.sh --raid5`): three disks, BIOS, /boot on md
  RAID1 across all three, md RAID5 (left-symmetric, internal bitmap) holding
  LVM with / XFS and swap.  Passes.  In `raid1` it failed the dump check:
  `load`'s mkfs.xfs gave `agcount` but neither the data size nor the AG
  size, so the rescuer's xfsprogs made another geometry (AG 458496 blocks,
  not 458368) and filled the LV, where the source's XFS stopped 4 MiB short
  of its end; fixed in 78018db.  Its first try in `raid022` stopped at the
  backup's read-only mount: Cinqcent's udev assembled the RAID5 from
  `vm-mount`'s copy-on-write members and its LVM activated the group on it,
  so the array was busy.  `vm-mount` now takes down what the host's LVM
  activated before stopping such an array, for RAID5 and 6 as it already
  did for RAID1 and 10.

For these, `vm-mount --ro` reads a RAID10 of two near copies as a RAID0 of
one member of each pair (dm's striped target, no md: the hosts' Linux 6.12
won't take a superblock Linux 7 wrote), and a RAID5 through throwaway dm
snapshots of its members, assembled read-only.  `judge.py` calls a named
md array (`/dev/md/boot`) by its name, not its kernel number (md126, md127
are handed out in the order the arrays come up at boot), and ignores an md
member's device number (mdadm numbers members in order; a RAID5 made
without `--assume-clean` numbers its last member after the others).

**The encrypted LVM guest** (2026-11-10, run `lk1` on Cinqcent, in RAM,
bko-holt 0.2.4): `ubuntu26-luks` (`make-ubuntu.sh --uefi --luks`) is what an
Ubuntu install with "Encrypt the LVM group with LUKS" ticked lays out,
Subiquity's guided LVM: GPT, an ESP, /boot (ext4), and LUKS2 holding
`ubuntu-vg`, whose 10 GiB `ubuntu-lv` is / (ext4), 3.5 GiB of the group left
free; a swap file.  Its initramfs asks for `console-passphrase` on the
serial console.  Passes: `load` recreates the LUKS2 header with the
source's cipher, key derivation and offset, opens it as `dm_crypt-0` (the
crypttab name), restores the group with `vgcfgrestore`, and the restored
disk boots with the passphrase typed.

**The 24.04 guests** (2026-11-14, run `u24c` on Chopin and `u24d` on
Cinqcent, in RAM): `ubuntu24-uefi` (`make-ubuntu.sh --uefi`, 24.04.5) is the
installer's default, GPT with an ESP and one ext4 /, under Secure Boot;
`ubuntu24-luks` (`--uefi --luks`) is the same guided LVM on LUKS as
`ubuntu26-luks`, on 24.04's initramfs-tools (the prompt "Please unlock disk
dm_crypt-0:", which console-boot.py answers).  Both pass on the 6.8 GA
kernel.  `ubuntu24` stays the ZFS-root guest.

**The elementary OS guests** (registered 2026-11-15, not yet run to a PASS;
docs/design/elementary.md): `elementary8` (`make-from-live.sh elementary`,
elementary OS 8.1 with distinst's layout) is UEFI under Secure Boot, shim and
Ubuntu's signed GRUB in `EFI/ubuntu` with distinst's grub.cfg on the ESP;
GPT with a 278 MiB ESP at /boot/efi and one LVM PV, VG `data` with LV `root`
(ext4 /) and a 4 GiB LV `swap`.  `elementary8-luks` (`--luks`, a 20G disk)
adds an ext4 /boot of 1 GiB and puts the PV in LUKS2 as `cryptdata`; its
initramfs asks "Please unlock disk cryptdata:" and console-boot.py types
`console-passphrase`, which also reaches vm-mount's `--key` and load's
`--key-file` as for every console-passphrase guest (nothing in ht1.sh is
theirs).  load's grub-install rewrites the ESP's stub `EFI/ubuntu/grub.cfg`
to point at /boot/grub, and elementary's update-grub, which remakes
/boot/grub/grub.cfg, writes the same bytes to distinst's second one,
`EFI/ubuntu/grub/grub.cfg`: `judge.py fs` has a rule for each, the dump
judge's ESP size rule covers both (`elem6c2`: 0 fsmeta differences, the
ESP's two changed sizes ignored).  Both
guests' group is `data`, distinst's name for every install: like the
`ubuntu-vg` guests they may share a host, by vm-mount's own LV names, but
that is untried, and the spec runs them one after the other first.
`elementary8` was rebuilt with 1677865's os-prober fix, and `elementary8-luks`
at 1677865's 20G disk (2026-11-15, the same SHA-256 on Chopin and
Cinqcent; corpus run `e4` dumped it), so neither needs a rebuild before its
first run.

**The ostree guest** (2026-11-11, run `bzb6a` on both hosts, in RAM,
B6's static bko-holt from main, `HT_HOLT`): `kinoite44`
(`make-fedora.sh --ostree`; docs/design/bazzite.md) is Fedora Kinoite 44,
an image-mode system: UEFI with Secure Boot off, GPT, an ESP, ext4 /boot
with bootupd's static GRUB config, and btrfs subvolumes `root` (ostree's
repository and deployments under a composefs `/`), `home` and `var`.  It
has two deployments of one commit, `.1` (the default, with the karg
`bko.rollback=1` and an `/etc/bko-deployment`) and `.0` (the rollback).
ht1.sh boots both, on the source and on the restored disk:

- **The source's baseline.**  On a source with `/run/ostree-booted`, the
  source phase first wants exactly two BLS entries.  It then boots the
  rollback entry (a reboot) and the default again (a new QEMU, so on a
  fresh NVRAM, as the restored disk's first boot is: bootupd's
  `bootloader-update.service` adds a "Fedora" NVRAM entry at a first
  boot, which a reboot would boot through, and the dumps' `BootCurrent`
  would differ), and only then dumps.  Each boot
  writes the booted deployment (`CHECKSUM.SERIAL`), `/proc/cmdline`,
  `/etc/bko-deployment`, the root's type and source, SELinux's mode and
  `ostree admin status` (`logs/source-ostree.txt`,
  `source-ostree-rollback.txt`), and the rollback's boot state.  The
  rollback must boot another deployment, the default must show the same
  as its first boot, and grubenv must be byte for byte as it was.
- **The restored disk's two boots.**  After the default boot's checks and
  its dump, the rollback entry boots in the same QEMU.  Each boot must
  show exactly what the source's did, and the rollback's boot state may
  have no line the source's lacked.
- **How the rollback is picked.**  bootupd's `grub.cfg` loads grubenv but
  never reads `next_entry`, so `grub2-reboot` does nothing there.  ht1.sh
  sets `default` in grubenv instead, to the ID of the one entry whose
  `ostree=` leads to the deployment not booted (`ostree-1`, the BLS file's
  name).  `grub2-editenv unset default` in the rollback boot then puts
  grubenv back as it was.
- **What the file check allows.**  `judge.py fs` lets a hardlinked
  symlink come back as separate symlinks, since both archivers relink
  regular files only: 95,521 paths, ostree's symlink objects and their
  links in each deployment.  It also lets btrfs's own no-compress flag
  through: 7,159 files restored onto fstab's `compress=zstd:1` by the
  Ubuntu rescuer's kernel (7.0) gained it.  The regular objects keep their
  links.
- **Results.**  It passes on both hosts: 0 file differences, 0 dump
  differences, all of load's stages, and both restored boots the
  source's.  The RAM-disk peak was 11.8 GiB (Chopin; Cinqcent 11.5) in
  the rebuild phase, and the run took 645 s.  So ram-sizes.tsv's D is 14,
  one of ht1-queue.sh's big guests.
- **bko-holt.**  The default, holt-bin's (built from 5b2fe9d of
  2026-11-12), has ostree support; bin/'s (0.2.4 of 2026-11-07), which
  only `HT_HOLT` takes now, has none.
- **`kinoite45`** (2026-12-28, docs/design/bazzite45-aurora.md) is Fedora
  Kinoite 45 with the same layout, tested the same way.  It mounts /boot `ro`,
  so ht1.sh makes it writable while it writes grubenv.  It passed as `p3k2` on
  Clementi, on the SSD: 0 differences, a disk peak of 12.3 GiB, 23 min 20 s.

**The ABRoot guest** (2026-11-14, runs `v7-1` Chopin and `v7-2` Cinqcent,
on /bkoscratch, a static bko-holt from main's tree, `HT_HOLT`): `vanilla3`
(`make-vanilla.sh`; docs/design/vanillaos.md) is Vanilla OS 3: UEFI with
Secure Boot on, two btrfs roots `vos-a` and `vos-b` on LVM thin LVs, an
`init` LV with each root's kernel, initramfs and `abroot.cfg`, and a master
grub.cfg whose literal `set default=1` boots B ("Current State (B)"); its
entry 0, "Previous State (A)", boots A.  ht1.sh boots both roots, on the
source and on the restored disk, each boot alone:

- **The source's baseline.**  On a source with
  `/usr/share/abroot/abroot.json` and `abroot`, the source phase boots its
  default, then the other entry, then its default again, and only then
  dumps.  Each boot records the root `abroot status` calls present and
  the one it marks ✓ (it never says "previous"), the booted root's label,
  its `/abimage.abr` digest, `/etc/bko-root`, `/proc/cmdline` and the
  master grub.cfg's and grub.cfg.future's sha256 (`logs/source-abroot.txt`,
  `source-abroot-other.txt`); the other boot's boot state too.  The other
  entry must boot the other root, the default must show the same as its
  first boot, and no boot may change grub.cfg.
- **How the other root is picked.**  The master grub.cfg reads `default`
  literally, so `grub-reboot` would do nothing: vm_up's `GRUB_PICK` runs the
  guest under `testvm/vanilla/console-keys.py`, which types GRUB's
  one-byte Up or Down (`^` or `v`, not an arrow's escape sequence: under
  UEFI two readers share COM1) toward the other entry twice and Enter once
  its title shows on GRUB's serial menu.
- **mount-sys.**  ABRoot's init hook mounts /var and /etc's overlay and
  repairs the root's integrity when it finds it broken; it prints to the
  console only (before systemd).  Each boot's console log must have its
  success line and no repair, and its journal no ABRoot repair.
- **The restored disk's two boots.**  After the default boot's checks and
  its dump, the other entry boots in a fresh `--snapshot` QEMU.  Each must
  show exactly what the source's did (so grub.cfg unwritten), and its boot
  state may have no line the source's lacked.  `FLAKY_UNITS` leaves out
  `systemd-networkd-wait-online.service`, which fails on some boots of the
  guest and not others (`logs/bootstate-raw.txt` has each boot as it was).
- **What the file check holds.**  `judge.py fs` gives no boot-stage excuse
  to the master grub.cfg and grub.cfg.future, init's `abroot.cfg`s,
  kernels, initramfs, configs and System.maps, or EFI/vanilla and EFI/BOOT
  (24 paths), and wants them in the source's record: load regenerates
  nothing on ABRoot.  The dump check compares device-mapper devices by
  name when the restored machine numbers them otherwise (it activated
  vos-var first on Cinqcent), and lets the thin pool's LVs, made anew by
  lvcreate, have new UUIDs, the rescuer's host and their own place on
  the PV.
- **Results.**  Both pass: 0 file differences, 0 dump differences, all of
  load's stages, both restored boots the source's.  The run's peak was
  27.0 GiB on /bkoscratch (`HT_RAM=0` under `cmp-run.sh --reserve 0 5`),
  in rebuild, so ram-sizes.tsv's D is 30, over every host's RAM-disk
  ceiling: ht1-queue.sh runs it on /bkoscratch with `DISK_OVER=1` and
  leaves it queued without.  By hand, on the host `testvm/pick-host
  --reserve 0 5 --guest vanilla3 --class big` prints (a disk-mode run: only
  the big hosts have `holt_disk_mode`) (testvm/HOSTS.md, "Placing work by
  hand"):

      cd ~/backotter-work && WEAR_TAG=ht1:RUN:vanilla3 HT_PORT=2690 HT_RAM=0 setsid -f ./cmp-run.sh --reserve 0 5 \
        sudo -E testvm/holttest1d/ht1.sh vanilla3 RUN >/bkoscratch/holttest1d/RUN-vanilla3.log 2>&1 </dev/null
- **bko-holt.**  holt-bin's bko-holt (5b2fe9d of 2026-11-12) has no
  ABRoot support (docs/design/vanillaos.md, V2-V4), so until holt-bin is
  promoted again a run needs `HT_HOLT` or `HT_HOLT_BIN` naming a build
  from main.

**The KDE Linux guests** (wired 2026-12-09, PASS on Chopin and Cinqcent
2026-12-12, runs `k7d`-`k7g`; docs/design/kde-linux.md, K7): `kdelinux` and `kdelinux-luks` (`testvm/kdelinux/install.sh`,
`testvm/make-kdelinux.sh`) are KDE Linux: UEFI with Secure Boot off, an ESP and a
root-x86-64 partition holding a btrfs whose top level has `@system` (the
installer's root, the ESP at `@system/boot`), `etc.mstack.v` (an /etc layer
per version) and a `kde-linux_V.erofs` image file per version, which `/usr`
mounts directly (no loop device); systemd-boot boots a Type #2 UKI per
version.  `kdelinux` has two versions, V2 the default and V1;
`kdelinux-luks` one, in LUKS2 that gpt-auto opens as `root` (no crypttab),
its passphrase (`console-passphrase`) typed on the serial console by
`console-boot.py`, Plymouth kept off it by the guest's console addon.  The
backup goes through vm-mount's KDE Linux tree (the top level, the ESP at
`@system/boot`), as compare.py's does.

- **The two-version boot.**  On a source with `/system/etc.mstack.v` and an
  image file, the source phase records its default boot, boots each other
  version once with `bootctl set-oneshot kde-linux_V.efi` over SSH (a
  reboot in the same QEMU: no console needed), then its default again in a
  new QEMU (a fresh NVRAM, as the restored disk's first boot), and only then
  dumps.  Each boot writes its IMAGE_VERSION, `/usr`'s type and source (the
  image file), `/etc/bko-version`, `/proc/cmdline` and the versions that
  have both an image file and a UKI (`logs/source-kdelinux-V.txt`); each
  must be its own version's with an `/etc/bko-version` of its own, and the
  default must show the same as its first boot (`judge.py
  kdelinux-baseline`).  The restored disk boots its default (dumped as
  ever), then each other version by set-oneshot in the same `--snapshot`
  QEMU; each boot must show exactly what the source's boot of that version
  did (`judge.py kdelinux-boot`), and each other version's boot state may
  have no line the source's lacked.  `judge.py kdelinux-others` picks the
  versions (newest first, the booted one left out) and `kdelinux-oneshot`
  makes the command.
- **What the file check holds.**  `judge.py fs --kdelinux V`, V the
  source's booted version, judges the top level's records by a system
  root's paths (V's /etc layer as `etc/`, `@system/X` as `X`, a UKI without
  its boot counter) and holds the loaders, every UKI and addon, the image
  files and `.caibx`, every /etc layer and `@system/etc` byte for byte:
  load runs no bootctl and no ukify.
- **Room.**  ram-sizes.tsv's rows are estimates until the first runs:
  `kdelinux` D 40 (over every host's RAM-disk ceiling, so on /bkoscratch
  with `DISK_OVER=1`, as `vanilla3`), `kdelinux-luks` D 24, MEM 5 each.

**The GNOME OS guests** (wired 2026-12-09; PASS on Chopin and Cinqcent the same day, gnome-os.md "What GN7 found"; docs/design/gnome-os.md,
GN7): `gnomeos51` (Secure Boot off, no TPM, unencrypted) and `gnomeos51-tpm`
(Secure Boot on with GNOME's keys in its `uefi-vars.fd`, the root in LUKS2
whose key is sealed to its own TPM, `--guest-tpm tpm`, with a recovery key)
are GNOME OS 51: an ESP at /boot (gpt-auto's automount), two /usr slots
(`gnomeos_usr_V`, an erofs, and `gnomeos_usr_v_V`, its dm-verity hashes,
raw partitions whose PARTUUIDs are the halves of the UKI's `usrhash=`), a
UKI per version (`EFI/Linux/gnomeos_V.efi`, profiles main and "Safe mode")
and a btrfs top level as /.

- **The backup.**  The source finds GNOME OS by `/usr/lib/os-release`'s
  `ID=org.gnome.os` and its `gnomeos_usr_*` partitions, and makes
  `/.bko-holt/rawpart` in its root before the dump.  vm-mount mounts the
  tree the dump backs up as files (`VM_MOUNT_GNOMEOS_USR=no`: no /usr), with
  the ESP's FAT time option load uses (`VM_MOUNT_GNOMEOS_ESP_OPTS`: the
  source dump's tz= or time_offset=, else `tz=UTC` for a `sys_tz` of 0), so
  FAT's local times read alike on any host; the backup, verify and the
  restored journal's mounts all take them (`gnomeos_env`).  Then
  `rawpart_stage` runs `bko-holt rawpart-stage --dev-dir` on the host, as
  root, from vm-mount's own nbd partitions (links by PARTUUID, never the
  host's `/dev/disk/by-partuuid`) into `R/rawpart-stage` (each image its
  dump's size and SHA-256, every non-empty raw partition there), binds it
  read-only at the tree's `.bko-holt/rawpart` for rustic-bko and fsmeta,
  and unbinds and deletes it before vm-umount (and in `ht_release` after a
  cut).  Any of that failing is a FAIL, and the backup stops.
- **Cells a and b: the two-version boot.**  As KDE Linux's (above): the
  source's default, the other version by `bootctl set-oneshot` (the entry
  ID `bootctl list` gives its UKI's first profile), the default again in a
  new QEMU; each boot's IMAGE_VERSION, /usr's slot (its dm-verity slaves'
  GPT names and PARTUUIDs, which must be its usrhash='s halves), usrhash=,
  LoaderEntrySelected, the UKIs and `/proc/cmdline` (`judge.py
  gnomeos-baseline`); the restored disk's default and other version must
  show the same (`judge.py gnomeos-boot`), with the source's Secure Boot
  state (efivarfs).
- **What the checks hold.**  `judge.py fs --gnomeos`: the whole ESP (shim,
  systemd-boot, the UKIs, `loader/`'s keys, credentials, random-seed) the
  source's bytes, no boot stage rule excusing it, a UKI's boot counter
  rename aside; the staged images and `/.bko-holt` may be missing (load
  writes them to their partitions), nothing else.  `judge.py rawparts`:
  each raw partition's SHA-256 and size in the restored dump the source's,
  an empty slot its GPT entry only.  `bko-holt gnomeos-check` in the
  restored guest must pass, and so must load's own (its line in
  `logs/rebuild-load.log`).
- **Cell c (`gnomeos51-tpm`): the same machine.**  The restored disk's
  boots are on a copy of the source's TPM (`R/restored-same.tpm`, as the
  source's boots left it) and of its `uefi-vars.fd`
  (`R/restored-same-vars.fd`): no recovery key prompt may show on its
  console, and the kept LUKS2 header's tokens (systemd-recovery,
  systemd-tpm2) must be the source's.  The TPM policy of the source and
  the restored boot is recorded (`logs/*-tpm-policy.txt`, `judge.py
  gnomeos-tpm`: the token's PCRs and pcrlock flag, pcrlock.json's PCRs,
  the ESP's credentials, `systemd-pcrlock predict`), with a note of whether
  PCR 5 is in it.
- **Cell d (`gnomeos51-tpm`): a new machine.**  After the restored boots,
  the disk boots again (`--snapshot`) on an empty TPM (`R/restored.tpm`)
  and a fresh store in setup mode (`R/restored-setup-vars.fd`,
  `OVMF_VARS_4M.fd`, Secure Boot's firmware): systemd-boot must enroll the
  ESP's `loader/keys/auto` (SecureBoot 1, SetupMode 0), the recovery key is
  asked for and typed by `console-boot.py`, then GNOME's three re-seal
  commands run over SSH (`logs/restored-d-reseal.txt`; systemd-cryptenroll
  unlocks with the recovery key from a file in the guest's /run, removed
  after), a pcrlock credential must be on the ESP, and the reboot must ask
  for nothing.  `HT_GNOMEOS_D_NOSB=1` runs the cell with Secure Boot off,
  the fallback should the enrolment not run unattended.
- **Room.**  ram-sizes.tsv's rows are estimates until the first runs: D 20,
  MEM 10 each (the guests boot with 8 GiB).

**The SteamOS guest** (wired 2026-12-14, no PASS yet;
docs/design/steamos.md, S7): `steamos3` is SteamOS 3 as Valve's installer
puts it down, updated once: UEFI without Secure Boot, eight GPT partitions:
the ESP with steamcl, and for each slot, A (3.8.14) and B (3.9.5), an efi
(GRUB and the partsets), a rootfs (a read-only btrfs image) and a var (ext4:
/etc's overlay upper); home (ext4, casefold) holds /var/log, /root and more
as `.steamos/offload`, bind-mounted.  steamcl starts the slot that the ESP's
boot records (`SteamOS/conf/A.conf`, `B.conf`) choose: B, then A when asked.

- **Both slots' boots.**  On a source with
  `/usr/lib/steamos-atomupd/client.conf` and `holo-bootconf` (3.8:
  `steamos-bootconf`), the source phase records its default boot, reboots
  into the other slot with `holo-reboot --reboot-other` (3.8:
  `steamos-reboot`), records it, and reboots back the same way, all in one
  QEMU, then dumps.  Each boot (`STEAMOS_STATE`, `logs/source-steamos-A.txt`
  and `-B.txt`) shows bootconf's `this-image`, `/`'s GPT name and PARTUUID,
  its btrfs `ro` property, the manifest's buildid, version and variant,
  `/etc/bko-slot`, whether `holo-boot.service` (3.8: `steamos-boot.service`)
  marked the boot good (waited for: it starts after graphical.target), the
  slot's `boot-attempts`, `/proc/cmdline`, and the SHA-256 of GRUB, the
  partsets and steamcl's files.  `judge.py steamos-baseline` wants a good
  boot of each slot, each with a root, build, mark and command line of its
  own, and the default must show the same as its first boot.  The restored
  disk boots its default (dumped as ever), the other slot and the default
  again, in one `--snapshot` QEMU: a new one would drop the choice, which
  is on the ESP.  Each boot must show exactly what the source's of that slot
  did (`judge.py steamos-boot`), and its boot state no line the source's
  lacked (3.9.5 is `degraded` by `kdumpst-init.service` on the source too).
- **What the file check holds.**  `judge.py fs` finds SteamOS by
  `client.conf` in the source's record and drops every boot stage rule:
  load regenerates nothing there.  `STEAMOS_KEPT` is both rootfs trees
  whole, each efi's GRUB and partsets, and steamcl, its fallback copy and
  its flag files on the ESP; the rest of var, home, efi and the ESP (the boot
  records too) is held to the source's record as well, since it is made before the
  restored disk boots.  `STEAMOS_EXPECTED` is load's log
  (`home/.steamos/offload/var/log/bko-holt`) and its directory's times.
  btrfs's own no-compress mark may go from a file that keeps its compression
  property (609 in the guest: load writes with `compress-force=zstd`).  The
  source's record must have both slots' kernels, initramfs, GRUB, partsets
  and manifests, steamcl and both boot records.
- **The /etc overlays' origins.**  load rewrites each upper's
  `trusted.overlay.origin`, a file handle of the lower's inode, which the
  restore made anew.  While each tree is mounted, `judge.py steamos-origins`
  records what every origin in both uppers names there (37 in the guest),
  with bs1-manifest's marks (the source's dump says which the dump saw), and
  `judge.py fs --steamos-origins` wants each to name in the restored tree
  what it named in the source's: an upper root its own lower /etc, or the
  slot wouldn't mount it; an origin left as it was is judged too, which no
  record would show as a difference.
- **What the dump check lets by** (`steamos_dump_judge`): the booted slot's
  `boot-count`, `boot-time` and its comment's time, the handles, when the
  dump's walk started, and compsize's sizes.  The other slot's boot record,
  `boot-attempts`, `boot-other`, each origin's path and lower path, and all
  else in `boot.steamos` are compared.  The restored dump is made after the
  restored system booted, which may by then have rotated a copied-up file: an
  entry of the booted slot that the source's dump paired, gone or replaced in
  the restored one, is a counted note when `restored-steamos-origins.json`
  (made before that boot; `--steamos-preboot`) has it naming its own lower
  file, and a DIFF otherwise: also when the restored dump left it unpaired
  for a reason no replaced file gives (`STEAMOS_REPLACED_WHY`), and when more
  than 3 of the slot's paired entries changed (`STEAMOS_CHANGED_MAX`: the
  files cupsd rotates), or all.  The source runs on after its dump too: an
  entry it changed before its shutdown, so that `source-steamos-origins.json`
  (made from its disk; `--steamos-source`) has no origin there or another than
  the dump's, is a counted note when `restored-steamos-origins.json` has the
  same there (s7a: cupsd rotated `cups/subscriptions.conf.O`).  `judge.py fs`
  holds the files themselves to the source's disk either way.
- **Room.**  D 16, MEM 4, from the first run's peaks (s7a on Chopin: 14.2 GiB
  of RAM disk, 2.5 GiB anon).  Only Chopin
  and Cinqcent have the guest, and the archivers mustn't preallocate on
  btrfs (bko-bin's since 2026-12-03 don't; docs/design/steamos.md "What S5
  found"): an older one fills a 5 GiB rootfs.

**The transactional-update guest** (2026-11-14, docs/design/aeon.md, M5):
`microos` (`make-opensuse.sh microos`) is openSUSE MicroOS: UEFI with
Secure Boot on (the `kvm-and-xen` image is BIOS-bootable too: GRUB's core
in a BIOS boot partition), a read-only btrfs root that is a snapper slot,
each slot with its own writable `/etc` subvolume, GRUB with
grub2-snapper-plugin's "Start bootloader from a read-only snapshot"
submenu, and health-checker.  ht1.sh runs `prep/microos-tu.sh` on it by
default (`HT_SOURCE_PREP`), checks it with `ht1-tu.sh`, and a bko-holt
with the transactional arm (`HT_HOLT`, until holt-bin is promoted again):

- **The source's history** (`prep/microos-tu.sh`, 4 rounds, `AGAIN`
  between them): a chain of three `transactional-update run` transactions
  (slots 3-5, each with its `/etc/bko-slot`), a boot into 5, a forced
  health-checker rollback (slot 6 with a failing plugin, booted, rolled
  back to 5 by health-checker, which reboots by itself), `transactional-update
  rollback 3` and a boot into it, and slot 7 left pending: the dump sees
  booted 3, default 7.  `/var/lib/bko-prep/slots` names them.
- **The backup is the live system's view:** an update pending, the btrfs
  default is the pending slot, which `vm-mount` would mount at `/`; the
  backup and the file check mount the booted one instead
  (`VM_MOUNT_BTRFS_ROOT`, `tu_mount_root`), as a backup made on the
  running machine holds it.
- **The restored disk's first boot** must boot the pending slot as its
  default (booted = default = the source's default: a silent health-checker
  rollback would otherwise look like a pass), `/` read-only, SELinux as the
  source's, health-checker passed (and saving that slot), no failed unit,
  no AVC denial the source's boot hadn't, and
  transactional-update-sync-etc-state's sync into it (`/etc/bko-live`,
  edited after the slot was made, carried over).  health-check.state as
  load left it must name its `LAST_WORKING_SNAPSHOT` by that subvolume's
  restored ID, the rest of the file the source's.
- **The older slots**, the rolled-back one and the oldest the guest's SSH
  reaches (combustion's slot 2), each boot alone (a fresh `--snapshot`
  QEMU) from GRUB's snapshot submenu, walked by `grub-menu.py` on the
  serial console (its highlight read from GRUB's own drawing, GRUB's `v`
  and `^` for Down and Up; the slot's place from
  `/.snapshots/grub-snapshot.cfg`, and "bootable snapshot #N" in the
  slot's own menu), each with its own `/etc/bko-slot`, the default and
  health-check.state untouched.  The image's own slot 1, older than sshd
  and the key, must reach its login prompt on the console.
- **The boot stage's own fixes for this guest** (docs/design/aeon.md,
  "What M5 found"): the source's BIOS GRUB written back by its own
  `grub2-bios-setup` (the image is BIOS-bootable too), the protective MBR's
  disk signature kept, and the booted slot's mount points, which the backup
  can't see under their mounts, labelled.
- **health-checker's rollback**: the slot health-check.state names booted
  from the submenu (so no boot of the default saves another state first),
  a transaction there adding a failing plugin, a reboot: health-checker
  must set the default back to that slot by the ID load wrote and boot it.
- **What the file check holds.**  `judge.py fs` gives a source with
  `usr/sbin/tukit` no boot-stage excuse but load's log and
  `var/lib/misc/health-check.state`: the ESP and every slot's `/boot` and
  `/usr` must be the source's.  The dump check takes `boot.transactional`
  off both dumps and judges it itself (booted = default = the source's
  default, nothing pending, health-check.state naming it by its restored
  ID), reads the source's mounts at `/` and `/etc` with its default there
  (the restored machine booted it), lets the pending slot's
  `etc/etc.syncpoint` go (its first boot's `/etc` sync deletes it), and
  compares subvolumes in a slot by path, as the slots themselves.
- **BLS and the TPM (`aeon`, A4, wired 2026-11-15, not run yet):** `aeon`
  (`make-opensuse.sh aeon`, docs/design/aeon.md "What A1 found") is
  openSUSE Aeon: systemd-boot through shim with sdbootutil's entry per
  slot (`/aeon/KVER/` kernels on the ESP, boot counting), and its root in
  LUKS2 sealed to the guest's own TPM (vm-run-options' `--guest-tpm
  aeon.tpm`, systemd-pcrlock) with a recovery key and no passphrase.
  ht1.sh takes `--guest-tpm` out of the firmware options (`GTPM`): every
  source boot is on `R/source.tpm`, a copy of the guest's, and every
  restored boot on `R/restored.tpm`, a new machine's (`gvars`, vm-run
  `--tpm`, which wins).  The guest's `recovery-key` is its key for vm-mount,
  load (`--key-file aeon_root=`) and the console.  The dump keeps the
  LUKS2 headers (`--keep-luks-header` for each LUKS device, copied from
  `/run/bko-holt/luks-headers` beside the layout), so load restores them and
  the recovery key still opens the disk.  The restored first boot is the
  front-loaded passphrase boot: its TPM2 token can't unseal on the new TPM,
  so it must ask, and `console-boot.py` types the recovery key; then
  `tu_reseal` re-enrols over SSH (`sdbootutil unenroll`/`enroll
  --method=tpm2`, the key in sdbootutil's keyring from stdin), reboots, and
  that boot must unlock by the TPM with no prompt.  The older slots boot by
  `bootctl set-oneshot` (`tu_boot_slot_bls`, the entry by its
  `rootflags=subvol=` without its boot counter) and the rollback check is
  BLS's (`tu_rollback_bls`: a failing slot marked bad, the slot before it
  booted again); there is no health-check.state on either side.
  `judge.py` takes the entries' boot counters off on a BLS source
  (`bls_uncount`), lets the source dump's `storage.luks_headers` go, and
  holds `fde_seal_pcr_list` to the source's.  `ram-sizes.tsv`'s row is an
  estimate.

**HoltTest1All** (the user's definition, 2026-11-05): "like HoltTest1D
except that HoltTest1All targets every single guest OS we have": every guest
in `vms/` on the test hosts, 39 as of 2026-11-05 (the same set on Chopin and
Cinqcent), each with `ht1.sh`.  It is the union of the tests above plus the
guests no other test names yet: `devuan6`, `ubuntu26-zfs` and `freebsd14`.
A guest added since joins it with its group: among them 1G's `gentoo` and
`gentoo-systemd` (2026-11-12, docs/design/gentoo.md), 1Obscure's three
Chimera guests, 1F's `kinoite44` (and `kinoite45`, 2026-12-28, docs/design/bazzite45-aurora.md), 1C's `cachyos-zfs` and 1U's `neon24` and
`anduinos2` (docs/design/anduinos.md) and `elementary8` and
`elementary8-luks` (2026-11-15, docs/design/elementary.md: registered, not
yet run to a PASS), and 1Obscure's `pikaos4` and
`pikaos4-luks` (2026-11-14, docs/design/pikaos.md), 1D's `proxmox9` and `proxmox9-mirror` (2026-11-14, docs/design/proxmox.md) and `truenas25` and `truenas25-mirror` (2026-11-14, docs/design/truenas.md) and `kali` (2026-11-14, docs/design/kali.md) and `vanilla3` (2026-11-14, docs/design/vanillaos.md; on /bkoscratch: a queue needs `DISK_OVER=1`), and 1Obscure's `guix15` and `guix15-bios` (2026-11-14, docs/design/guix.md), and `garuda` and
`biglinux` beside EndeavourOS and Manjaro (2026-11-14, docs/design/garuda.md
and docs/design/biglinux.md), and 1Obscure's `microos` beside `tumbleweed` (2026-11-14, docs/design/aeon.md; "The transactional-update guest" below), and 1Obscure's `solus49` (2026-11-14, docs/design/solus.md), and 1Obscure's `slackware15` and `slackware15-uefi` (2026-11-15, docs/design/slackware.md; not run yet), and 1Obscure's `leap16` beside `tumbleweed` (2026-11-15, docs/design/leap16.md), and 1BSD's `hardenedbsd15-zfs` (2026-11-15: HardenedBSD 15-STABLE build 23 on a ZFS root, `hardenedbsd15`'s twin as `ghostbsd26-zfs` is `ghostbsd26`'s), and 1Obscure's `aeon` beside `microos` (2026-11-15, docs/design/aeon.md, A4; not run yet: Chopin only until it is copied to a second host), and 1Obscure's `qubes43` (2026-11-15, docs/design/qubes.md; `ht1-offline.sh`, on /bkoscratch: a queue needs `DISK_OVER=1`, and a host with nested KVM and 12 GiB of memory to reserve: Chopin or Cinqcent), and 1V's `void-zbm` and `void-zbm-enc` beside `void-musl` (2026-11-14, docs/design/zfsbootmenu.md; Chopin and Cinqcent only, the hosts with OpenZFS), and 1Obscure's `pclinuxos` and `pclinuxos-bios` (2026-12-02, docs/design/pclinuxos.md), and 1Obscure's `mageia10` (2026-12-03, docs/design/mageia.md).
Run `r1all` (2026-11-05): 16 pass, the 15 above plus `mx25` (MX 25 reports
`ID=debian`, `VERSION_ID=13`).  The rest fail where expected: dump's OS gate
(cachyos, devuan6, void-musl, nixos2605, tumbleweed, rocky10, rocky10-lvm,
pop24, debian12, ghostbsd26), a Linux binary on a BSD or illumos (freebsd14,
freebsd15, hardenedbsd15, netbsd11, openbsd8, dragonfly6, alpinebsd,
omnios58), no SSH (redox, sculpt2610, haiku6, and omarchy, whose LUKS
passphrase is typed at Plymouth), and `ubuntu26-zfs`, whose /boot is a
second pool (`bpool`) that `vm-mount` doesn't import, so the backup lacked
/boot and load's boot stage failed in dracut.

By 2026-11-06 every one of the 39 had passed (runs `r1all` to `r31`, the last
`omnios58` in `r31`).  Some of those passes were on builds before later
changes; the confirming full run `r32` was stopped when Chopin's /bkoscratch
filled.

**Run `r4all`** (2026-11-08, the confirming run, on one build: bko-holt 0.2.4
bef913e on every platform, the shipped rustic-bko of round rel4 with Haiku's
0.11.4+backotter.7, testvm at 6fff54b and then 7a322d1): every guest in
`vms/` but the build VM `freebsd15-builder`, 47, plus `ubuntu26-raid` and
`debian13-stack` `+degraded`, through ht1-queue.sh on both hosts in RAM
(Cinqcent 3 at a time, Chopin 2), in 55 minutes and 210 guest-minutes,
keeping 0.43 GB of records.  All pass but `freebsd15-geli`:
`fedora44-raid` failed first on Chopin ("no partition holds /etc/fstab":
the kernel still had its btrfs's second member at the nbd path of the day
before) and passed again after 7a322d1; `freebsd15-geli` waits at the
loader's GELI passphrase prompt, which ht1-bsd.sh can't type yet (ht1.sh's
console-passphrase is Linux's only), and was aborted in its source phase.

## Systems other than Linux: ht1-bsd.sh and ht1-offline.sh

`ht1.sh` hands a guest that isn't Linux to a driver of its own; the steps and
verdicts are HoltTest1D's.

**ht1-bsd.sh** (FreeBSD, HardenedBSD, GhostBSD, NetBSD, AlpineBSD, OpenBSD,
DragonFly, illumos, Haiku) runs bko-holt built for the guest's own system
(holt-bin's `PLATFORM/bko-holt` by default, as for Linux; `build-holt.sh
PLATFORM` builds one natively, in a throwaway copy of a guest of that
system, into `bin/PLATFORM/bko-holt`, for `HT_HOLT`) and the shipped
set's rustic-bko for it (`~/backotter-work/bko-bin/PLATFORM/rustic-bko`,
checked against the set's `SHA256SUMS`; `HT_BKO_BIN`, `HT_ROUND` or
`HT_RUSTIC` picks another, as for Linux).  The rescuer is a throwaway
copy of a guest of the same system, whose own disk comes first:

| Systems | Rescuer | Notes |
|---|---|---|
| FreeBSD, HardenedBSD, GhostBSD | `freebsd15-ufs` | UFS: nothing of its own clashes with a ZFS source's `zroot` |
| NetBSD, AlpineBSD | `netbsd11` | |
| OpenBSD | `openbsd8`, with a disklabel UID of its own | made once (`rescuer/openbsd8-newduid.qcow2`): two disks with one DUID and OpenBSD mounts neither |
| DragonFly | `dragonfly6`, also for `dragonfly6-uefi` | its fstab names its own disk (`vbd0s1d@ROOT`). DragonFly numbers GPT slices from 0: `dragonfly6-uefi`'s ESP is `s0` and its DragonFly slice `s1`. No fstab line names that ESP, so the script compares its files itself (name, size, SHA-256; the `dfly-esp` blocks) |
| illumos | `omnios60` (omnios58 until 2026-11-27; OpenIndiana's guests too: the illumos image is OmniOS-based) | its pool is `rpool` too: `load` makes the target's under another name until close (`zpool create -t`), and the script imports the source's as `ht1src`; the backup also mounts the boot environment's own children (OpenIndiana's `/var`), which `zfs mount -a` skips |
| Haiku | `haiku6` | logs in as `user` (Haiku's uid 0); its mount_server is stopped, or it mounts every BFS volume it sees |

Linux can't read most of these filesystems, so the rescuer does the backup
too: the source's disks attached, mounted read-only from the layout, backed up
into the rescuer's own disk (`R/rescuer.qcow2`, kept from backup to verify).
The file check is mtree(8)'s (a spec of the source, sockets left out, checked
against the restored tree), or on Haiku and illumos GNU find's listing and
every file's SHA-256.  On illumos that listing runs in the rescuer by itself
under a watchdog (`list_tree_watched`): when its find, sha256sum and sort use
no CPU and the pools but the rescuer's `rpool` read nothing for
`HT_LIST_STALL_SEC` (300) s, or it runs past `HT_LIST_MAX_SEC` (3600), the
run FAILs at once ("mtree: not compared: the listing of the restored files
in the rescuer: no progress for ...", or the backup's "the listing of the
source's files: exit 124, ...", a harness FAIL) with the rescuer's state in
`logs/verify-list-stall.txt` (`backup-list-stall.txt`): the listing's kernel
stacks and open files (mdb, which a process stuck in `zio_wait` can't stop
as pstack and pfiles would), `::stacks`, `::zio_state`, every vioblk queue's
ring indexes before and after a 4 KiB read of each disk, iostat, the system
log and `zpool status`.  A lost virtio notify is named in the FAIL ("the
rescuer's virtio queue lost a notify (illumos): vioblk#1 bkodisk-0: avail
idx ..., used idx ... until a read of the disk notified it again").  That
was the cause of t2h-20261127T1312-9ca9 (`omnios58-mirror` on copland, the
verify's listing hung, the rescuer idle, until the job's 30-minute stall),
caught 4 times in 1786 listings of its kept disks on 2026-11-27, all on
the M900s (copland twice, czerny, cage: 4 in 686; none in 1096 on cinqcent
and chopin), each time a 4 KiB read the
OmniOS r151058 vioblk driver put in its avail ring that QEMU never took
(`virtio_queue_flush_locked` has no full fence between its store of the
avail index and its test of the used ring's NO_NOTIFY flag), released by
the next request to that disk.  It is the guest kernel's, not bko-holt's,
and can strike any of the rescuer's I/O; only the listings have this
watchdog (the job's stall limit is the rest's).  It was fixed by illumos
18322 in r151060; the rescuer is omnios60 since 2026-11-27, so
HT1-LOSTKICK now means a regression: report it.  The rescuer's `uname -v`
goes in `logs/rescuer-kernel.txt` and in the lost notify's FAIL ("(illumos,
rescuer omnios-r151060-...)"), and an OmniOS rescuer older than r151060 is a
harness FAIL ("rescuer setup (... its kernel omnios-r151058-... is older
than r151060, ...)"); the illumos image's build refuses one too
(stick/illumos/platform.conf's `BASE_RELEASE_MIN`, and its build VM's
kernel in `build.sh info`).  The boot state is the enabled services that say they
aren't running (FreeBSD's `service -e`, OpenBSD's `rcctl ls failed`,
illumos' `svcs`, AlpineBSD's `s6-rc -da list`).  Haiku's is launch_daemon's
enabled services that don't run and, "up TEAM", the servers, sshd, the
Deskbar and the Tracker that do, read once three readings 5 s apart agree and
have the desktop in them (120 s at most, then as it is): one that lost its
desktop or a server FAILs with what is missing.  Left out are the three
services applications start on demand (notification, MIDI and print
servers).

The listings, mtree's comparison, the boot state and the health check each
prove that they ran to their end (`ask`): the guest says so, with the
script's exit status, in a last line that is taken off the record.  An
answer without it (a lost ssh, a timeout, a guest gone) is asked for 3 times
and is then a harness FAIL ("... no whole answer from the guest in 3 tries",
the run's class HARNESS when nothing else failed), never a PASS and never
the restore's FAIL.  What the tools say of themselves counts too: an mtree
that gave up (exit 1; 0 and 2 are its two verdicts), a find or sha256sum
that failed, a service tool that lists no service at all, or a health check
that ended before its last question is a FAIL that says so (a harness one on
the source, whose listing is then emptied: the verify compares with none),
and a comparison that doesn't name `var/log/bko-holt`, load's
own log and new in every restored tree, compared nothing: a FAIL.

Neither listing shows ACLs, extended attributes or (find's) hard links, so
`list_attrs` lists them after it, in lines `# HT1 KIND<TAB>PATH<TAB>VALUE` of
the same `src.listing` (comments to mtree), and `attrs_compare` holds the
restored tree's to them: "attributes: the source's N are the restored tree's
(...)", else a FAIL with what is missing and extra (`logs/attrs-compare.txt`).
Each source gets a file of every kind first, in `ht1-attrs` in root's home
(`/boot/home` on Haiku; `logs/source-attrs.txt` says which), before the dump
and the backup, and a source's listing without them is a harness FAIL: the
stock systems have next to none of most kinds.

| System | Listed and planted | Not compared, and why |
|---|---|---|
| FreeBSD, HardenedBSD, GhostBSD | `acl` (getfacl, of what `find -acl` names), `user` and `system` (extended attributes of both namespaces) | `acl` on a UFS root: none of the guests has ACLs on (`tunefs -a`, `-N`), and setfacl is refused there.  bko-holt records those two flags and turns them on again (`r2errors-1`, fixed on fix/ufs-tunefs); no Test2 guest tests it.  Two private copies of freebsd15-ufs did by hand (run acl1a, 2026-12-27, PASS), with a planting line for POSIX.1e ACLs, `setfacl -m u:1:rw`, that this script lacks |
| AlpineBSD | `user` and `system`, planted by the backup's rescuer (it has no tools of its own) | ACLs: its FFSv2ea root is mounted without them |
| NetBSD | | its root is FFSv2, which has neither ("Operation not supported"; FFSv2ea has) |
| OpenBSD, DragonFly | | their base systems have no tool that lists or sets ACLs or extended attributes (openbsd8, dragonfly6) |
| illumos | `acl` (`ls -V`), `xattr` (named attributes: mode, owner, checksum), `dos` (`ls -/c`, where it isn't a new file's `{A------m----}`), `link` (each further name of a file, with its first) | |
| Haiku | `attr` (BFS attributes, with type, size and hash, by testvm/haiku/attrs.py) | hard links: BFS has none |

Everything listed must come back; there is no excused difference.  Hard links
on the BSDs are mtree's `nlink`.

Of mtree's own differences, those of the entries the boot stage writes are
excused (`BOOT_STAGE_RE`: `var/log`, the `zpool.cache`s and their
directories, `.sujournal`), not a file below one of them, `var/log/bko-holt`
alone excepted.

The guest's disks are its image and its `vm-run-options`' `--disk` ones
(named relative to its directory), as `ht1.sh` takes them, and each goes
through every phase: attached in that order after the rescuer's own disk for
the backup, one blank target each (then the decoy) for the rebuild, mapped
with a `--map` and an `--erase` apiece, and all of them for verify's mount
and the restored boot.  A ZFS pool on more than one disk must import with
every one of them ONLINE, from the source's disks and from the restored ones.
The multi-disk guests are `freebsd15-mirror` (`make-freebsd.sh --zfs-mirror`:
`zroot` a mirror of two disks, each with its own gptzfsboot and swap
partition) and `omnios58-mirror` (`make-omnios.sh --rpool-mirror`: `rpool`
attached to a second whole disk, the loader on both); either disk of each
boots alone.

`freebsd15-geli` (docs/design/geli.md) has its root pool `zroot` on the GELI
provider `vtbd0p3.eli`, made with `-b -g` and a passphrase, which the loader
asks for on the serial console.  When the guest's directory has
`console-passphrase`, its source and restored disks boot through
`testvm/console-boot.py`, which logs the console where `--serial-log` would
and types the passphrase at each prompt.  The rescuer's loader may ask too (it
probes every disk's partitions; not yet seen), so the backup's and the
verify's rescuers boot the same way when the layout has a GELI provider; the
rebuild's targets are blank.
In the rescuer the passphrase is `/tmp/ht1-geli/passphrase`, mode 600 and
without its final newline, in a tmpfs mounted there for it (a default
install's `/tmp` is on its disk), removed before the rescuer goes down.  The mount
script attaches each provider read-only first (`geli attach -r -j`; one
already attached is left as it is), and the unmount script detaches it after
the pool's export.  `load` gets `--key-file vtbd0p3=/tmp/ht1-geli/passphrase`,
so the restored provider has the source's passphrase, and the restored boot
answering SSH means the loader took it.  mtree may see `/var/backups/*.eli`
(and `/var/backups` itself) change on such a guest only: load writes the
metadata backup again for the new provider (the design's D5).  judge.py
compares every field of the `geli` record, judges the probe inside it as a
partition's content, and lets `provsize` differ only where it is the
partition's size on both sides.  ht1-bsd.sh's `geli_provs` and judge.py's
`geli_records` are the two readers of the dump's GELI records.

GELI's round 2 (docs/design/geli2.md) adds two guests.
`freebsd15-geli-bios` is the installer's BIOS default: gptzfsboot asks for
the passphrase, and the swap is onetime (`/dev/vtbd0p2.eli` in fstab).
Verify checks that `swapinfo` on the restored guest lists the `.eli` device.
The BIOS rescuer's gptzfsboot probes the attached disks and asks for the
source's passphrase too (`GELI Passphrase for disk1p3:`), and console-boot.py
types it.
`freebsd15-geli-ufs` has a UFS root on GELI and uses key slot 1 as well
(`console-passphrase-slot1`, `/tmp/ht1-geli/passphrase-slot1` in the
rescuer). Its `/data` is an authenticated provider that only its key file
opens: `/etc/geli/p4.key` on the root, attached by rc.d/geli at boot. For
it:
- The mount script attaches each key-file provider read-only, with the key
  file from the mounted tree (`geli attach -r -p -k MP/etc/geli/p4.key`),
  after the file system that holds the key and before the one on the
  provider. The backup lists the provider's files with their SHA-256s
  (`logs/source-geli-files-PART.txt`).
- The rebuild first runs a plan without `--key-file vtbd0p3:1=...` and
  requires load's slot-1 refusal. It then loads with `vtbd0p3` and
  `vtbd0p3:1` and gives no key file for the key-file provider, which load
  makes with a temporary key and `setkey`s after the restore.
- Verify opens slot 1 read-only from the rescuer (`geli attach -r -n 1`)
  before anything else attaches the provider. On the booted guest it checks
  that `geli status` shows the key-file provider attached, that `/data` is
  mounted from it, and that its files match the source's.

`freebsd15-geli-bootpool` (`make-freebsd.sh --bootpool-geli`; F11 of
docs/design/freebsd-bs1.md, BackShot1's family F in QEMU) is the installer's
boot-pool layout: UEFI, a plain pool `bootpool` holding `/boot` (`/boot` a
link to `bootpool/boot`), onetime swap, and `zroot` on `vtbd0p4.eli`, made
with `-b` (no GELIBOOT) and keyed by both the passphrase and
`/boot/encryption.key` (`keyed_by: both`), which the loader preloads.  The
loader asks `GELI Passphrase:` itself (loader.conf's
`geom_eli_passphrase_prompt`), which console-boot.py answers.  For it:
- The rescuer can't read the key file before the attach (it is in bootpool,
  behind a link in the pool on the provider, and no fstab entry names it),
  so the source phase copies each such key file from the live source into
  `R/geli-keys` (mode 600; `geli_keycopy` says which), and the mount
  scripts attach with the copy (`geli attach -r -j PASS -k
  /tmp/ht1-geli/kf-vtbd0p4-0`), put in the rescuer's tmpfs beside the
  passphrase and gone with it.  A pass deletes `R/geli-keys`.
- The rebuild gives load `--key-file vtbd0p4=...`; load makes the provider
  with a temporary key and `setkey`s it with the restored key file, then
  writes `/boot/vtbd0p4.eli` (the installer's `geli init -B` backup) again
  for the new provider (geli.md load step 5), and both zpool.cache files
  (`/etc/zfs`'s, which imports bootpool at boot, and bootpool's) name the
  new pools, so mtree may see `bootpool/boot/*.eli`, `bootpool/boot/zfs`
  and the zpool.cache files change.
- Load mounts the ESP where the source had it, `/bootpool/boot/efi`
  (fstab says `/boot/efi`, through the link).
- No listing of the provider's own files and no fstab mount on it: it holds
  a pool, whose files are the tree's.  Verify checks that the restored
  system's kernel attached it at boot.
The guest isn't published and has no Test2 cell (2026-12-15): it was built
on cinqcent and on chopin, each in `/bkoscratch/freebsd15-geli-bootpool-build`
behind a link `~/backotter-work/vms/freebsd15-geli-bootpool`.  HoltTest1
run c1p3 PASS on both (2026-12-15).

`ht1-bsd-test.sh` (run by ht1-lib-test.sh) tests these readers and script
writers on synthetic layouts, and ht1-illumos-be.sh's functions (below).

On illumos a root mirror finds its other half by the physical path (the PCI
slot) in its label before the device id, so the disks keep their slots
(`vm-run --disk-slots`) and serials (`--disk-serials`) from the machine to
the rescuer.  A real rescue stick is on USB and takes no disk's slot: the
rebuild's rescuer has its own disk in slot 16.  Only the rebuild's, for the
rescuer's own `rpool` names slot 4 too, and with a real `rpool` there (the
source's, the restored one) the rescuer boots that one.  The verify's
rescuer, whose import is read-write, runs on `--snapshot`, so its slots don't
reach the restored labels.

**Inactive boot environments on illumos** (docs/design/openindiana.md, FO3;
`ht1-illumos-be.sh`, which ht1-bsd.sh sources for the illumos guests alone).
When the source's dump lists an inactive boot environment (BE) among its
`storage.backup_sources`, at `/var/run/bko-be/NAME`, load restores it as a
full copy (a plain dataset, also where the source's is a clone), and the run
checks it.  With a dump that lists none (a guest with one BE) there is
nothing more to do here than the first check:
- Right after the dump the running source is asked for its own list
  (`beadm list -H`, `logs/source-beadm.txt`), and an inactive BE of it that
  the dump lacks is a FAIL that names it, an older bko-holt's dump, which
  has none, included.  A list that couldn't be read is a harness FAIL.
- The mount script puts a tmpfs at `MP/var/run`, as the running system has,
  and each BE dataset on it as the dump's hint says: `bko-holt zfs-mount -r`
  (the run's bko-holt, put into the backup's and the verify's rescuers) or
  `mount -F zfs -o ro,...` for a legacy one.  Its mount points and the tmpfs
  are dated 1970 (GNU touch), so that both listings agree.  First it lists
  the directory the tmpfs hides: a note if the source's isn't empty, and a
  FAIL unless the restored one is empty (no `bko-be` left) with the mode,
  owner and time that were backed up.
- The file check is BE by BE, and with none of the boot stage's excuses: an
  inactive BE comes back file for file, its boot archive included.  Its lines
  are in `logs/fsmeta-compare-be.txt`.  A BE (or its `/var`) with nothing in
  the source's listing is a FAIL.
- `judge.py bes` holds the root pool's datasets, their mountpoint, canmount
  and local properties (`org.opensolaris.libbe:uuid`, `:policy`) and bootfs
  to the source's.  In the dump form a clone may come back plain; any other
  origin that differs is a DIFF.
- The oldest inactive BE (by `beadm list -H`'s creation time) is activated
  and booted: on the source right after its dump, in a second boot with
  `--snapshot`, and on the restored disk after its dump.  `beadm list`'s
  flags, bootfs, `/`'s dataset, `uname -v` and the boot state must be the
  source's (`logs/be-boot-source.txt`, `be-boot-restored.txt`).  A source
  that can't boot its old BE is a note, and the restored one is then held to
  the flags and bootfs alone.  The reboot is `shutdown -y -i6 -g0` under
  nohup (one on the ssh session is killed with it), seen by a new
  `kstat -p unix:0:system_misc:boot_time`.

`HT_BE_MODE` (by hand only: its row never counts) tests an activation
awaiting its reboot instead, which no plain run has.  The oldest inactive BE
is activated on the source before its dump and not rebooted into.  With
`HT_BE_MODE=pending` the restored disk must boot that BE, its bootfs, with the
services the source has in it, and `judge.py bes` must agree.  With
`HT_BE_MODE=pending-bare` the backup is made without the BEs' mounts: the
restored disk must boot the BE that was booted, and load must have warned that
the other came back empty.  Both replace the checks that compare with the
booted source's dump.  HoltTest2's corpus (testvm/test2/h1/collect-dumps.sh)
never takes such a run's dump.  The two runs FO3 wants of them:

    cd ~/backotter-work && for m in pending pending-bare; do
      HT_BE_MODE=$m ./cmp-run.sh --reserve 11 4 sudo -E testvm/holttest1d/ht1.sh oi2610 fo3-$m
    done

With `+img` the rescue image's own bko-holt does the load, so the image must
have been built with one that restores BEs; the dump and the checks are by
the same build, from the pin.

**ht1-offline.sh** (Redox, Sculpt OS) is for a system that can't run
bko-holt: Redox's sshd serves no logins, and Sculpt has no shell.  The
dumps are `bko-holt dump --disk /dev/vdb`, in the Linux rescuer with the
guest's disk attached; the backup and the file check mount the root
filesystem on the host, from a raw throwaway copy (RedoxFS through its FUSE
driver from `~/backotter-work/tools/redox`, so Redox runs where those tools
are: Cinqcent, Copland and Cage, not Chopin; Test2 pins it to Cinqcent,
`classes.json` `holt.pins`;
Sculpt's GENODE ext2 read-only); a boot is checked by logging in as root on
Redox's serial console (`redox/console.py`), and by `sculpt-check.sh` for
Sculpt, under SeaBIOS and then under OVMF (`--uefi`).  The rebuild is `ht1.sh`'s, in the Linux rescuer.  It takes
`HT_VARIANT=refuse` as well as `bigger` and `oneshot`: see "The fitting
variants".

**Qubes OS** (`qubes43`, docs/design/qubes.md Q7) goes to `ht1-offline.sh`
too: dom0 has no network, so no SSH.  Its dumps are bko-holt's Linux dump
chrooted into dom0's root in the UEFI rescuer, after the rescuer opened LUKS
with the guest's `console-passphrase` and activated `qubes_dom0`; the backup
mounts a throwaway overlay of the source with `vm-mount --key` (one Qubes
disk at a time per host: LVM activates `qubes_dom0` under its own name),
copies each raw volume the dump lists (`storage.backup_sources` of fstype
`raw`, the qubes' `vm-*` LVs) sparse into a scratch dir bind-mounted at
`/.bko-holt/raw` with its SHA-256 beside it (`IMAGE.sha256`, which load
checks it by), and backs it all up in one snapshot; load gets
`--key-file` and `--no-nvram`; a boot (source and restored, each on a copy
of `uefi-vars.fd`, with `vm-run --qemu-options` for Xen nested) is judged by
`bko-qubes-check.service`'s serial lines through `qubes/qubes-drive.py
check`, the restored one's against the source's (`judge.py qubes-check`);
the dumps by `judge.py` and `judge.py qubes` (thin snapshots made anew with
their origins, activation skip, pools' used data within 5 %, each raw
volume's SHA-256).  Its three PASSes (`qf7a`, `qf7b`, `qf7c`, Chopin,
2026-12-27; docs/design/qubes.md "What F6 found") used a bko-holt built from
the tree, named by `HT_HOLT_BIN`: it has the SELinux label rule for /boot and
/etc/kernel (docs/design/layload.md), which an older one lacks.  By hand, on Chopin or Cinqcent (`ram-sizes.tsv`'s row is measured: D 39, over the
RAM disk, so on /bkoscratch; it writes ~59 GB):

    cd ~/backotter-work && WEAR_TAG=ht1:RUN:qubes43 HT_PORT=2690 HT_RAM=0 setsid -f ./cmp-run.sh --reserve 0 12 \
      sudo -E testvm/holttest1d/ht1.sh qubes43 RUN >/bkoscratch/holttest1d/RUN-qubes43.log 2>&1 </dev/null

Other tools these runs need:

- `make-bcachefs-tools.sh` builds bcachefs-tools 1.13 (NixOS's root) for
  the Debian rescuer, which lacks them: the 6.12 kernel has bcachefs, Debian
  13 dropped the tools, and newer tools format a version 6.12 can't mount.
- A guest whose LUKS passphrase is typed at Plymouth (Omarchy's
  `luks-passphrase`) gets it typed on its keyboard through QEMU's monitor
  (`omarchy/type-luks-passphrase.py`), as compare.py does.

## Running it today: ht1.sh

**Which host.** Don't pick one by habit. `testvm/pick-host --reserve D M
--guest GUEST --needs rescuer --needs debs` (D and M from `ram-size.sh` or
`ram-sizes.tsv`) prints the default host with the most room now that can run
it, over every default amd64 host (one whose CPUs are overloaded only when it
fits on no other now). For a set of guests, `ht1-farm.sh` (below,
"Queues") spreads one queue over every default host instead.

`ht1.sh GUEST RUN [PHASE...]`, run as root on a test host under a
reservation of the RAM disk in cmp-run.sh's ledger (as `m`, which owns the
ledger's lock files), sized by `ram-size.sh`:

    cd ~/backotter-work && read -r _ D M _ < <(testvm/holttest1d/ram-size.sh mint22) &&
      WEAR_TAG=ht1:ht1m:mint22 HT_PORT=2690 setsid -f ./cmp-run.sh --reserve "$D" "$M" \
        sudo -E testvm/holttest1d/ht1.sh mint22 ht1m >/bkoscratch/holttest1d/ht1m-mint22.log 2>&1 </dev/null

`HT_PORT` is the guests' SSH port.  By-hand runs use 2690-2699, which
ht1-queue.sh never hands out (2690 is ht1.sh's default, 2698 and 2699
ht1-debug.sh's): give each by-hand run on a host a port of its own.  A run
refuses to start on a port that has a listener or another run's QEMU
forwarding it, and stops only its own VMs (the ones it started, with disks
in its directory: see "Where a run works, and what it keeps"), but it
holds the port only while one of its VMs is up: a second run started on
the same port during the first's backup would answer the first's ssh
later.
`WEAR_TAG` (`ht1:RUN:GUEST`, or `GUEST-VARIANT` for a variant) names the
run in the wear log; set it per command, not exported.  A failed run's
move from RAM to K goes in its line's `keep=` too (iolog.sh's
`--keep-mark`/`--keep-since`), which Test2's write stop rule leaves out.  The run works in
RAM and ends up in `/bkoscratch/holttest1d/ht1m/mint22/` (see "Where a run
works, and what it keeps"); for a queue of guests, see "Queues:
ht1-queue.sh".

It needs `/bkoscratch/holttest1d/bin/` with the
`f2fs-tools_*.deb` and `jfsutils_*.deb` (installed in a rescuer that lacks
those tools), and the rescuers that `make-rescuer.sh` builds (see below).
A run whose phases would use the debs (backup, rebuild) or the rescuer
(rebuild) refuses to start without them (exit 2), saying how to get them:
there is no fallback to the plain `vms/debian13` guest any more
(`HT_RESCUER_IMG=~/backotter-work/vms/debian13/debian13.qcow2` asks for it);
`+img` needs neither.  Chopin and Cinqcent have both; a new host gets them
by the provisioning steps in testvm/HOSTS.md (Copland and Cage have
neither yet).  bko-holt is, by default, the promoted set's
(`~/backotter-work/holt-bin/PLATFORM/bko-holt`, `linux/bko-holt` for
Linux: what `testvm/promote-bins.sh` ships to every host), checked
against holt-bin's `SHA256SUMS`: a missing file, or one that line doesn't
vouch for, refuses the run (exit 2), with no fall back to bin/.  The
report's `binaries:` line names it, path and sha256.  `HT_HOLT=FILE`
tests a file instead, unchecked (bin/'s `bko-holt`, of 2026-11-07, is used
only this way now), and `HT_HOLT_BIN=DIR` a set: `DIR/bko-holt` for
Linux when DIR has one, else `DIR/PLATFORM/bko-holt`, so HoltTest2's
builds (one directory per code digest in `/bkoscratch/test2/holt-bin/CODE/`,
with its `SHA256SUMS` and `BUILD-INFO`, which never change once built) and
a set laid out as holt-bin is both work; a run refuses when the set lacks
its platform's binary.  ht1.sh copies bko-holt as the run starts, so its
dumps and its load are one build's even if the set is replaced while it
runs; ht1-bsd.sh and ht1-offline.sh still take it from the set (or
`HT_HOLT`) at each phase, so don't promote holt-bin while one runs.
bin/'s debs and bcachefs stay bin/'s.  `build-holt.sh
linux` builds the Linux one on the host (static glibc, as ht1-debug.sh
does, cargo's target/ in `TMPDIR`), and `build-holt.sh --reserved RUN
PLATFORM` any platform under a reservation of its own (HoltTest2's, its
header says how).  rustic-bko is the shipped set's
(`~/backotter-work/bko-bin/linux/rustic-bko`, checked against its
`SHA256SUMS`); `HT_ROUND=NAME` takes round NAME's instead, and
`HT_RUSTIC=FILE` a build of your own, unchecked.  No driver reads bin/'s
`rustic-bko` any more: since 2026-11-07 it is a copy of the shipped one,
which the images carry, and the patched build Linux runs used before is
kept as `bin/rustic-bko.backotter4` (for `HT_RUSTIC`).  The guest's other
disks and firmware come from its `vm-run-options`; a guest with a
`console-passphrase` or `zfs-passphrase` has it typed at each boot
(`testvm/console-boot.py`), given to `vm-mount --key`, and given to
`load --key-file` for each LUKS volume and passphrase-keyed ZFS root.  The
phases are `source`, `backup`, `rebuild` and `verify`; each needs the one
before it, and the run stops at the first that fails.  After a bko-holt fix,
`rebuild verify` is enough, unless the fix changed what `dump` writes.
That works on a failure's state, which comes back into RAM from
/bkoscratch for it, but not on a pass's records, which keep no disks or
repository: run those from `source`.

`backup` first holds what `vm-mount` mounted to the source dump's
`storage.backup_sources` (`source_mounts_check`): each path there must be a
mount point of the tree, less raw volumes, tmpfs and a btrfs subvolume that
lies at its path inside `/`'s own (`microos`'s `/etc`, read through `/`).  `vm-mount`
skips a filesystem it can't find on the disks and goes on, on the source and
on the restored disk alike, so nothing later would miss it: one left out is a
HARNESS failure that names it, before the backup.

Two phases do two things at once where the run's reservation holds the
memory both need (since 2026-12-23): `backup` has fsmeta.py record the source
while rustic-bko backs it up, and `verify` boots the restored disk while the
same disk is recorded and judged.  The checks, their lines and the verdict are
those of a run in turn; both parts end before anything uses what they made, and
before the verdict.  Neither part can change what the other reads: the disks
are open read-only on both sides (vm-mount `--ro`, QEMU's `-snapshot`), and a
restored disk that was written to all the same is the harness's FAIL.  The
report's `overlap:` lines say what ran at once, or in turn and why:

- `verify` needs what the guest's source phase took (`logs/phases.tsv`) and a
  tenth, and 8.5 times the source's record as JSON for the judging: a guest
  with a big tree or a big VM (`garuda`, `deepin25`, `qubes43`, `gnomeos51`)
  runs in turn unless M covers that;
- `backup` gives rustic-bko 1.8 GiB and the record the rest of M; a record
  that needs more fails there and is made again after the backup (a `note:`
  line);
- either needs a CPU free (the load, and one, within the host's CPUs);
- always in turn: raw volumes staged for the backup, BackShot2's cases,
  EasyOS's timed boot, and everything under `HT_OVERLAP=0` or without a
  reservation.

`HT_SOURCE_PREP=FILE` runs a script of the test's as root in the source,
in its throwaway overlay, before the dump, and reboots the source when its
last line is `REBOOT`.  `prep/tumbleweed-snapper.sh` gives tumbleweed four
snapper snapshots of a changing root and a `snapper rollback`, for load's
shared btrfs snapshots (docs/design/btrfs-snapshots.md; run `bkoexact` on
cinqcent, 2026-11-10: PASS).  A prep of several boots ends each run with
the line `AGAIN` while it has more to do: ht1.sh reboots the source (in its
QEMU), waits until a boot settles (`systemctl is-system-running` running
or degraded, and the same boot ID a few seconds later, so a boot that
reboots by itself is waited through), and runs it again, at most 10
rounds; the prep keeps its own place (on a writable file system).
`prep/microos-tu.sh` is one, and the default for `microos*` and `aeon*`
(`HT_SOURCE_PREP=` runs none): "The transactional-update guest" below.
`prep/tumbleweed-snapper.sh` is the default for `leap16*` (openSUSE Leap 16,
docs/design/leap16.md, L5), whose round trip so covers snapper's chain, the
old root and a rolled-back default too.

**SELinux on the restored boot** (ht1.sh's `selinux_check`): `leap16*`,
`tumbleweed*`, `fedora*`, `rocky*`, `alma*`, `centos*`, `ultramarine*` and
`kinoite*` must come up Enforcing, with no relabel pending and no kind of AVC
denial since boot that
the source's own boot hadn't (beyond `SELINUX_KNOWN`, empty until a run shows
one to class), or it FAILs. A kind is the permissions, comm, contexts and
class: a file's name and a sandbox's categories are left out. A record cut
short, and a source that isn't Enforcing itself, are HARNESS failures. Two get
the line as a note: `fedora44-arm64`, until a run or a trial boot shows it
passes, and `nobara*`, whose kernels lack SELinux. The denials are auditd's
log's and the journal's, which alone has those from before auditd started;
until 2026-12-23 `ausearch` read its empty stdin instead of the log, so a
record from before then that says `avc-log auditd` shows no denial whatever
there was. The source's state is in `logs/source-selinux.txt`, the restored
disk's in `logs/restored-selinux.txt`.
`leap16*`'s restored boot must also be under Secure Boot (`sb_check`, mokutil).

`HT_REFORMAT="MOUNT=TYPE ..."` restores onto another filesystem type: every
load call from the dry run on gets `--reformat MOUNT=TYPE` for each
(docs/design/reformat.md), and judge.py's fs and dump forms get the same
`--reformat`s.  The dump form holds the restored dump to what the change
predicts: the filesystem the new type with its UUID and label, its btrfs
record and folded subvolume mounts gone, fstab's entry with the generic
options and the new pass, and the root's kernel command lines without
`rootflags=subvol=`.  The fs form allows the files load rewrites, mke2fs's
`lost+found`, btrfs's inode flags and snapshots left out, and XFS's own
copies of the ACLs.  The btrfs read-only snapshot check takes a snapshot
missing after the restore as left out.  The boot, boot state and every
other check hold as for any run.  `HT_VARIANT=reformat-TYPE` is such a run
with `HT_REFORMAT=/=TYPE`, in `RUN/GUEST-reformat-TYPE`: HoltTest2's
`GUEST+reformat-TYPE` cells (classes.json `holt.variants`), and a queue
line `GUEST+reformat-TYPE`; ram-sizes.tsv has their rows.  A run with any
other `HT_REFORMAT` writes a row that never counts.

The plan's variants are chosen with `HT_VARIANT`, each in a directory of
its own (`RUN/GUEST-VARIANT`): `oneshot` runs the rebuild as one
`--through close --commit`, and `bigger` rebuilds onto disks 1 GiB bigger
than the source's, judged with `judge.py --grow`, which lets only a disk's
size, GPT's last usable LBA and backup header and the protective MBR move
by exactly that much.  `smaller`, `fitbigger`, `nearfull` and `refuse` are
"The fitting variants" below, for `load --fit-largest`.  `img` (Test2's
ImgTest2 panel; RAM only) rebuilds from the pinned BackOtter rescue image,
`t2-host tool img pin`'s, instead of the rescuer, its own bko-holt and
rustic-bko doing the load ("The rescue image as rescuer: +img"; ht1-bsd.sh
takes it too).  `degraded` runs the source with its last disk
detached, a RAID member's, so its arrays are degraded when it is dumped
and backed up; `load` recreates them with `missing` slots onto one disk
fewer, and the restored machine must boot degraded with the same slots
empty (`/proc/mdstat`'s `[UU_]`), judged with `judge.py --degraded`.  It
runs on the guests whose arrays survive the loss of their last disk:
`debian13-stack` and `ubuntu26-raid`.  A full HoltTest1D is six runs:
`debian13`, `debian13-zfs` and `debian13-stack`, `debian13-stack` with
`bigger`, and `debian13` with `oneshot` on each host, and since 2026-11-14
`proxmox9` and `proxmox9-mirror` on each ZFS host, and `truenas25` and `truenas25-mirror` on Chopin and Cinqcent (fourteen in all).  Guests whose
volume groups share a name (`ubuntu26-raid`, `ubuntu26-luks` and `ubuntu24-luks`, all
`ubuntu-vg` as Ubuntu's installer names it; `elementary8` and `elementary8-luks`,
both `data` as distinst names it, untried side by side) may run on one host at once:
`vm-mount` sets their logical volumes up under names of its own, not LVM's
host-wide ones (run `vg2`, 2026-11-10: both PASS side by side).  Don't run
one guest twice on a host under two RUN names: both
mount at `/mnt/ht1-src-GUEST` and `/mnt/ht1-dst-GUEST` (`GUEST-VARIANT`
for a variant), and while one's mount is up `vm-mount` refuses the
other's, a FAIL that isn't bko-holt's.  ht1-queue.sh holds a guest back
while a run of it is on the host, its own or by hand (a ledger row of
ht1.sh or a place in cmp-run.sh's line, or a live driver in
`/mnt/bko-ram/holttest1d` or `/bkoscratch/holttest1d`); a run by hand
doesn't wait for the queue's.

Each run also checks, as the plan asks:

- a decoy disk after the targets, holding an ext4 filesystem, is refused
  without `--erase` (for not being blank) and still holds it at the end;
- the refusals and the dry run leave every target's and the decoy's first
  and last MiB as they were;
- the restored machine's health: `findmnt --verify`, every fstab mount
  mounted, swap on, `zpool status -x`, md arrays clean or active, every
  crypttab volume open (in the `degraded` variant an array may be
  degraded too), and load's log kept.  The same checks run on the
  source; one that fails there too isn't counted.
- the boot state: the init system's overall state (systemd's
  `is-system-running --wait`) and each failed unit or service that isn't
  up; the restored boot may have no line its source's lacked.  Under runit
  (Void, Peppermint) that is each service `sv status` hasn't had in `run`
  for 10 s, under Debian's sysvinit (`mx25`) each script of the runlevel
  whose own `status` doesn't say 0.  An init system ht1.sh's `BOOTSTATE`
  has no branch for is a HARNESS failure that names it, at the end of the
  source's boot (until 2026-12-23 both machines said `unknown init`, a
  PASS), and so is no answer; the source's boot of another slot (a rollback,
  the other root, version or boot environment) is held to the same.
  ht1.sh's `FLAKY_UNITS` leaves out, guest by guest, a unit that fails on
  some boots and not others whatever the restore did
  (`logs/bootstate-raw.txt` has each boot as it was): `peppermint`'s five
  services that give up when they start before dbus's supervisor
  (avahi-daemon, bluetooth, elogind, lightdm, network-manager), `vanilla3`'s
  `systemd-networkd-wait-online.service`, `mdmonitor.service` on `mageia10`
  and `mageia10-luks` (with no array its monitor ends at once, sometimes
  before systemd has read its PID file), and `shadow.service` on
  `endeavouros` and `endeavouros-grub`.  EndeavourOS's installer leaves
  six groups out of /etc/gshadow, so `grpck -r` exits 2 in the guests' own
  images and the unit fails whenever its daily timer starts it: on the
  restored boot alone when the guest's midnight (UTC) falls between the
  source's boot, which makes the timer's stamp, and the restored one
  (run `t2h-20261122T2116-b591` on Chopin, 2026-11-23).
- on an ostree source, its two deployments booted in turn, on the source
  first and then on the restored disk, which must show what the source's
  boots did ("The ostree guest" above).
- on an ABRoot source, its two roots booted in turn, the other picked on
  GRUB's serial menu, on the source first and then on the restored disk,
  which must show what the source's boots did, grub.cfg unwritten and no
  integrity repair by mount-sys ("The ABRoot guest" above).
- on a SteamOS source, its two slots booted in turn by `--reboot-other` in
  one QEMU, and its default again, on the source first and then on the
  restored disk, which must show what the source's boots did ("The SteamOS
  guest" above).
- GRUB's embedded LVM ids: every EFI binary on the restored machine's
  mounted vfat file systems that names its prefix by
  `(lvmid/VG-UUID/LV-UUID)` (GRUB's core image when /boot/grub is on an
  LV, as on `gentoo`: load's grub-install re-embeds it) must name the LV
  that holds /boot/grub, by `lvs -o vg_uuid,lv_uuid`; the report says
  whether those are the source's UUIDs too.  A source with no such
  binary has no line (`logs/restored-lvmid.txt`, `source-lvmid.txt`); where
  the source has one and the restored machine none, that is a FAIL.
- a guest whose `vm-run-options` enroll a MOK (`--mok`: `anduinos2`, whose
  GRUB is signed on the machine with its own key) boots, source and
  restored disk alike, under Secure Boot with that MOK in shim's MokList.
  Every `grubx64.efi` on the restored disk's vfat file systems must verify
  with `sbverify --cert` against the source's `vms/GUEST/GUEST-mok.der`
  (`logs/restored-sbverify.txt`), and `mokutil --sb-state` in the booted
  restored guest must say `SecureBoot enabled` (`logs/restored-sbstate.txt`,
  the source's beside it).  `judge.py fs` holds AnduinOS's shim, MokManager
  and GRUB in `EFI/AnduinOS` and `EFI/BOOT` to the source's bytes.
- Solus (`solus49`, docs/design/solus.md): `--uefi --mok` too, the MOK
  being Solus's `solus-enroll-me.cer`, so the MOK checks above hold its
  systemd-boot (`EFI/com.solus-project/grubx64.efi`, behind shim's
  `bootloaderx64.efi`).  Its ESP is /boot itself and isn't in fstab
  (clr-boot-manager mounts it when it needs it): vm-mount mounts it at
  /boot for the backup and fsmeta's records, and before each dump, the
  source's and the restored system's, ht1.sh runs `clr-boot-manager
  mount-boot` (else mounts the one partition of the ESP's GPT type), as
  the user would (`logs/source-solus-boot.txt`, `restored-solus-boot.txt`).
  Load makes only the NVRAM entry, so `judge.py fs` holds the whole ESP
  (`boot/EFI/**`, `boot/loader/**`, `boot/solus-enroll-me.cer`) to the
  source's bytes, which no ESP rule may excuse, and wants shim, systemd-boot,
  MokManager, the fallback, `loader.conf`, the certificate, a kernel, an
  initrd and an entry in the source's record.  The restored guest's
  LoaderInfo (or `bootctl status`) must say systemd-boot
  (`logs/restored-loader.txt`, the source's beside it).
- Mageia (`mageia10`, docs/design/mageia.md, F6 and F7): GRUB 2 without
  shim, the ESP at /boot/EFI, `--uefi --no-secure-boot`, booted on a fresh
  copy of the guest's `uefi-vars.fd` (it has no EFI/BOOT fallback).  Load
  runs dracut, grub2-install and grub2-mkconfig: `judge.py fs` excuses
  `EFI/mageia/grubx64.efi` and its directories on the ESP, and
  `EFI/BOOT/BOOTX64.EFI` only where it was a copy of it on the source and
  has the restored one's bytes.  The rest of the ESP, and
  `/boot/grub2/grubenv`'s bytes, must be the source's.  The restored boot's
  `/boot/initrd-K.img` (the running kernel's) must be newer than the
  restored kernel's ctime (the restore's time, before the boot stage), or
  hold other bytes than the source's; `lsinitrd` must list its modules, no
  `/boot/initramfs-*.img` may exist, and the NVRAM entry booted must name
  `\EFI\mageia\grubx64.efi` (`logs/restored-mageia-initrd.txt`, the
  source's image in `source-mageia-initrd.txt`).  `mageia10-luks` (M7) gets
  the same checks: ext4 / in LUKS2, /boot an ext4 of its own, and systemd's
  passphrase prompt on the serial console at each boot, which
  `console-boot.py` answers from `console-passphrase`.
- Slackware 15.0 (`slackware15`, `slackware15-uefi`, docs/design/slackware.md,
  S6): sysvinit, so the boot state is `slackware-rc runlevel N` and a
  `down rc.X` line per executable rc script whose daemon isn't running.
  fstab names devices (`/dev/vda2`), which vm-mount resolves to the image's
  partitions; the ESP is in fstab, so the dumps need nothing mounted by hand.
  `slackware15` (BIOS, LILO in the MBR, the huge kernel, no initrd): load
  runs lilo on `lilo.conf.bko-holt`, a copy with root= by name in append=,
  and removes it.  The restored disk's sector 0, read on the host with
  `qemu-img dd`, must hold LILO's first stage ("LILO" at offset 6;
  `logs/restored-mbr.txt`), and the restored boot's / must be the source's
  device, filesystem and mode (by its major:minor in /sys;
  `logs/restored-root.txt`, `source-root.txt` beside it).  `judge.py fs`
  lets lilo rewrite `/boot/map`, add an MBR backup `/boot/boot.MMmm` and
  touch `/etc`'s times; `/etc/lilo.conf` must be the source's, and the copy
  must be gone.  `slackware15-uefi` (ELILO, the generic kernel and
  mkinitrd's `/boot/initrd.gz`, booted from the EFI/BOOT fallback on a fresh
  NVRAM): the restored ESP's `EFI/Slackware` (`elilo.efi`) and `EFI/BOOT`
  (`BOOTX64.EFI`) must each hold `elilo.conf`, a kernel with the bytes of
  one of the restored `/boot/vmlinuz-*`, and an initrd with those of the
  restored `/boot/initrd.gz` (`logs/restored-elilo.txt`).  `judge.py fs`
  holds ELILO, the `elilo.conf` files and the ESP kernels to the source's
  bytes (no ESP rule excuses them), lets mkinitrd remake `/boot/initrd.gz`
  and `/boot/initrd-tree/`, and wants each ESP `initrd.gz` that was a copy
  of `/boot/initrd.gz` on the source to have the restored one's bytes.
- PCLinuxOS (`pclinuxos`, `pclinuxos-bios`, docs/design/pclinuxos.md):
  sysvinit with Mandriva's rc.d, so the boot state is `rc.d-chkconfig runlevel
  N` and a `down NAME` line per service the runlevel's rcN.d starts whose
  daemon isn't running or, where its daemon isn't one ht1.sh knows, with no
  `/var/lock/subsys` file (not by `chkconfig --list`, which calls the two
  services off whose links chkconfig itself named `S-1...`).  Load runs
  mkinitrd, grub2-install and grub2-mkconfig, and no shim is involved.  On the
  restored boot (`logs/restored-pclos-boot.txt`, the source's in
  `source-pclos-boot.txt`) the running kernel's `/boot/initrd-K.img` must be
  newer than the restored kernel's ctime, or hold other bytes than the
  source's; its init's `mkrootdev` must name /'s type (under `--reformat
  /=TYPE`, TYPE), whose module must be in it where it is a module (XFS is,
  ext4 is built in); no dracut image may be beside it; and, on `pclinuxos`,
  each GRUB on the ESP must embed the prefix of the partition `/boot/grub2` is
  on (`(,gpt3)/boot/grub2`: grub2-install names the partition, not a UUID).
  `pclinuxos` boots from the EFI/BOOT fallback on a fresh NVRAM, as its source
  did.  `judge.py fs`: of the ESP at /boot/EFI only `EFI/pclinuxos/grubx64.efi`
  and its directories may move, and `EFI/BOOT/BOOTX64.EFI` only where it was a
  copy of it and has the restored one's bytes; `/boot/grub2/grubenv`'s bytes
  must be the source's (with `GRUB_DEFAULT=saved` they name the kernel that
  boots), but under `--reformat` and `--new-uuids`.  `pclinuxos-bios` with
  `HT_VARIANT=reformat-ext4` is 1Obscure's `--reformat` case: mkinitrd reads
  the rewritten fstab.
- btrfs read-only snapshots (AnduinOS's baselines, snapper's): each of the
  source's (`btrfs subvolume list -r`, reached through a mount) must come
  back read-only, its `btrfs filesystem du` exclusive bytes at most twice
  the source's plus 64 MiB, not counting its own initramfs images, whose
  copies in the origin the boot stage rebuilt (`logs/source-snaps.txt`,
  `restored-snaps.txt`, `snaps-judge.txt`).
- AnduinOS's Disk Snapshots Manager: `status --json` and `list --json`
  with the subvolumes' UUIDs, on the source and the restored guest
  (`logs/source-snapmgr.txt`, `restored-snapmgr.txt`), and a `note:` line
  saying how many of the UUIDs its records name are on the restored file
  system.  Recorded, never judged.

A check that goes by something of the source's says nothing when that isn't
there, so a run that lost one would pass like any other.  Two things hold
that (script audit issue 17).  The records of the embedded LVM ids, the key
files and the read-only snapshots end in a line of their own, and one
without it (the ssh got no answer, or was cut) is a harness FAIL, not a
guest with none.  And `ht_always`, in `ht1.sh` and in `ht1-bsd.sh`, lists
what runs of the guests with such a thing always say: void-zbm's and
OpenIndiana's second boot environment, an ostree rollback, an NVRAM entry, a
key file.  A run with no other FAIL that says fewer of those lines is
HARNESS, and the FAIL names the check.  A new guest with one gets a line
there (`test_ht1_quiet.py` fails where a Test2 guest's dump in
holt/tests/corpus shows one and the list lacks the guest, and asks for a
line of its own for a guest with no dump there yet); a guest that loses it
for good (an update) leaves it.  BackShot2's cases aren't held to
the list.

It differs from the plan above in these ways:

- **The rescuer** is a throwaway overlay of a rescuer image, driven over
  SSH, not BackOtter's rescue `.img`.  `make-rescuer.sh` builds
  `/bkoscratch/holttest1d/rescuer/rescuer.qcow2` from the `debian13` guest
  (BIOS; OpenZFS 2.4 from trixie-backports, every mkfs, nothing of its own
  imported), and with `--uefi`, `rescuer-uefi.qcow2` from `ubuntu26-uefi`
  (UEFI; Ubuntu's OpenZFS 2.4).  A UEFI source is rebuilt from the UEFI
  one, as the stick boots in the machine's firmware mode: grub-mkconfig
  writes a UEFI grub.cfg only there.  `pclinuxos-bios`, a BIOS source whose
  XFS has metadir (Linux 6.13; Debian 13's 6.12 refuses to mount it, as
  BackOtter's images don't), is rebuilt from the UEFI rescuer's system booted
  by SeaBIOS on its own kernel and initrd (ht1.sh's `rescuer_kernel`; a
  `note:` line).  Build them on one host, copy them
  to the others ("Rebuilding the rescuers", below).  `HT_VARIANT=img` rebuilds from BackOtter's rescue `.img`
  instead, its `--test` build driven through its serial console: see "The
  rescue image as rescuer: +img".
- **The share** is 9p, read-only, mounted at `/mnt/share` in the rescuer.
- **bko-holt is built static** (`+crt-static`), so one binary dumps glibc and
  musl (Alpine) systems alike.
- **Known limits, not counted:** an F2FS superblock records the f2fs-tools
  release that made it, so a source made by a newer mkfs.f2fs (AerynOS's
  1.17) comes back with the rescuer's (1.16); XFS's allocated-inode count
  is usage.  `judge.py` names both when they differ.
- **The file check** records fsmeta of the source (mounted read-only) and
  of the restored disk, and `judge.py fs` compares them.  Only what `load`'s
  boot stage writes by design may differ (`BOOT_STAGE`): the rebuilt
  initramfs files and BLS entries, `zpool.cache`, `/var/log/bko-holt`,
  dracut's and os-prober's state, the temporary directories, and of GRUB's
  and the ESP's files only these (script audit issue 12):
  - in `/boot/grub` (or `grub2`): `grub.cfg`, the platform's modules, the
    translations, `unicode.pf2` and the starfield theme, each with the
    restored GRUB package's own bytes.  A module or translation may be gone
    only where that package has it no more.  `user.cfg` (GRUB's password),
    `custom.cfg` and other themes are the source's; so are `grubenv`'s
    bytes, but with `--reformat`; and so is grub-btrfs's menu of snapshots
    (`grub-btrfs.cfg`), its time too, where load's plan (`--plan`) makes
    snapshots after boot, or, with no plan, where a snapper snapshot came back;
  - on the ESP, where load runs grub-install (`/boot/grub`): the loaders and
    `grub.cfg` in the source's own bootloader-id directory and in
    `EFI/BOOT`; where it runs `bootctl install`: systemd-boot's, the random
    seed and `loader/keys`.  Each loader must be a copy of the restored
    system's own of that name: shim's, MokManager's, fallback's and
    systemd-boot's in `/usr`, and as `grub*.efi` the signed GRUB there, or
    grub-install's `core.efi` where none is installed.  `EFI/BOOT/BOOT*.EFI`
    is shim or systemd-boot, or GRUB where the source's was or where there
    is no shim or no signed GRUB.  `BOOT*.CSV` is the shim package's, or of
    the size of the text that Ubuntu's grub-install writes there itself with
    `GRUB_DISTRIBUTOR`'s name.  Load installs none for Fedora, Rocky,
    openSUSE, AnduinOS, Limine, rEFInd, ZFSBootMenu, ELILO, Solus, NixOS or
    Guix, and never writes a second ESP: there the ESP is the source's (a
    Guix or NixOS loader in a BackShot2 case, `--drifted`, aside);
  - `/boot`'s SELinux labels may become the policy's, never unlabeled; a
    path there or in `/etc/kernel` that the source had without a label must
    have none.

  A changed file's mode and owner always count.  `judge.py` lists each rule
  with its reason, and prints how many paths each one covered.
- **The dump check** is `judge.py SRC.json DST.json`.  `IGNORED` names
  what can't be kept or changes at every boot, each with its reason: ZFS
  vdev GUIDs and object numbers, btrfs subvolume UUIDs, md members'
  device UUIDs, LVM's last-writer fields, mount order, usage, zram.
  With load's plan (`--plan`), each btrfs snapshot must have the ID that the
  plan's notes say, snapper's too, or else the source's.  Without a plan, the
  IDs of snapper's snapshots aren't compared.
- `vm-run` takes its SSH port from `SSH_PORT`; `ht1.sh` sets it from
  `HT_PORT`.

### Rebuilding the rescuers

Each rescuer is built once, on one host, and copied to the others, so every
host runs the same bytes.  The images of 2026-11-05 lacked jfsutils (they
predate its line in `make-rescuer.sh`), so every run's setup installed it
from bin/'s deb; the rebuild of 2026-11-30 has every tool the setup checks.

1. Build both into a directory of their own, as root under a reservation
   (`pick-host --needs rescuer --needs rescuer-uefi --guest debian13
   --guest ubuntu26-uefi`; ports from the by-hand range):

       cd ~/backotter-work && N=/bkoscratch/holttest1d/rescuer-new-YYYYMMDD &&
         ./cmp-run.sh --reserve-ssd 16 5 sudo -E env RESCUER_DIR=$N bash testvm/holttest1d/make-rescuer.sh 2697 &&
         ./cmp-run.sh --reserve-ssd 16 5 sudo -E env RESCUER_DIR=$N bash testvm/holttest1d/make-rescuer.sh --uefi 2696

   Each build log ends with the kernel, OpenZFS and the mkfs packages'
   versions; a missing tool fails the build.
2. Try them before anything uses them: HoltTest1 runs with
   `HT_RESCUER_IMG=$N/rescuer.qcow2` (a BIOS source) and
   `HT_RESCUER_UEFI_IMG=$N/rescuer-uefi.qcow2` (a UEFI one), and BackShot2
   tier 1 cases the same way with `BS2_RS_ROOT` a directory of the trial's
   own, each beside the same run on the current images.  The verdicts and
   judge outputs should match; `logs/rescuer-setup.log` names every deb the
   setup installed (none, with both tools in the rescuer).
3. Promote, host by host, once no QEMU there has a rescuer open (`pgrep -af
   qemu-system` naming `rescuer`, `t2 batch status`): copy each image in as
   `NAME.qcow2.new` beside the old one, check its SHA-256, move the old one
   to `NAME.qcow2.YYYYMMDD` (its build date: not `*.qcow2`, which
   facts_host.py would list as a rescuer) and the new one into place
   (`mv`, atomic on the one file system), and write `NAME.qcow2.sha256`
   with the canonical path, owned by m.

A new rescuer's SHA-256 is in Test2's holt keys (`rescuer/rescuer.qcow2`,
`rescuer/rescuer-uefi.qcow2`: keys.py `_rescuer_inputs`), so every Linux
holt cell is re-keyed and runs again; BackShot2's saved rescuer states key on
the image (its stat and `.sha256`), so each host saves a new one at its next
case (`ROOT/rescuer-state/`; the old states are left unused).

## Ubuntu Core with full-disk encryption: uc24-fde, cell c

`uc24-fde` is Ubuntu Core 24 with `ubuntu-save` and `ubuntu-data` in LUKS2,
their keys sealed to its TPM (docs/design/ubuntu-core.md).  **First run:
`uc24fde1` on Chopin, 2026-12-27.**  The restore and the unattended boot
passed.  Two comparisons failed falsely and are fixed since; the rerun
`uc24fde2`, the same day, is a full PASS.  A run is that page's cell c, the same machine:
back up, restore onto a blank disk, and boot that disk on copies of the
source's TPM state and variable store.  Cells d, e and f (a new machine, a
refresh, revoked keys) aren't built.  It is run by hand only: no Test2 cell
has the guest, and a run writes no ledger row.

**What it needs.**  A host with `swtpm` and all of the guest's
`~/backotter-work/vms/uc24-fde`: the disk, `tpm/`, `uefi-vars.fd` and
`recovery-key`, which a copied guest may lack.  Where only the key is
missing, give its file with `HT_GUEST_KEY=FILE HT_NO_T2_ROW=1`.  Without any
of these the run refuses to start (exit 2).  It takes a plain run only: no
`HT_VARIANT`, `HT_REFORMAT` or `HT_SOURCE_PREP`.  There is no
`ram-sizes.tsv` row yet; reserve 6 GiB of RAM disk and 5 GiB of memory
(`uc24` peaked at 3.90 GiB, without LUKS).

**How it differs from other guests.**

- vm-run-options names neither the TPM nor the store, so ht1.sh takes the
  guest's `tpm/` and `uefi-vars.fd`, and writes only to copies.  The
  restored boot gets `R/source.tpm` and `R/source-vars.fd` as the source's
  boot left them.  A `note:` line says what that boot changed.
- Nothing is typed at a console.  The recovery key is for vm-mount and load
  only; load gets it as the 16-byte file `bko-holt recovery-key-file` makes.
  Records keep the key as a SHA-256 only.
- `bko-holt dump` runs with its defaults.  It keeps the LUKS2 headers on
  Ubuntu Core unasked, and ht1.sh copies them beside the layout.

**What must hold**, each a PASS or FAIL line (`logs/ucfde-*.txt`):

1. The restored disk boots to run mode in one kernel boot, with SSH up.
2. Nothing asks for a key, and the TPM opened the disk.  The prompt shows on
   tty1, not on the serial log, so the serial log alone proves little.  The
   proof is the journal's `successfully activated encrypted device ... with
   TPM` for ubuntu-data, and `unlocked.json`, which must name the `run` key
   for both volumes.  (ubuntu-save has no TPM line on any boot: its key is
   kept in ubuntu-data.)  Evidence that is missing is a FAIL.  The source's
   boot is held to the same, where a failure is the harness's.
3. `snap list --all` (its lines in any order: snapd's isn't fixed), `snap recovery`, `modeenv`, both `bko-mark` files, the
   recovery keys, Secure Boot and the evidence of 2 are the source's.
4. `snap revert hello` works with no route out of the guest.  It comes last.
5. Both LUKS2 headers, read off the restored disk before its first boot, are
   the kept files byte for byte.

The dumps are compared as every guest's are, but for one thing.
snap-bootstrap opens the two volumes by a new random name at each boot
(`ubuntu-data-UUID`, `ubuntu-save-UUID`).  judge.py takes each dump's own
two names from its `boot.snapcore` record, calls them by role, and says so
in `logs/judge.txt`.  Nothing else is left out: a volume mounted from the
other role's name, or from a name the boot didn't open, still differs.

## The fitting variants

`load --fit-largest PCT` lets a target disk a little smaller or bigger than
its source be used, by contracting or expanding the largest partition of
each disk by at most PCT percent (`docs/design/layload.md`, the fitting
section).  Four `HT_VARIANT` values test it, each in its own
`RUN/GUEST-VARIANT` directory as the others are.  All four make their
targets a gigabyte away from the source's disks, every disk, as `bigger`
does, and give `load --fit-largest 10%`; none of them needs more room than
`bigger` does, except `nearfull`, which fills the source.

- **`smaller`**: targets 1 GiB smaller, the whole rebuild, judged with
  `judge.py --fit -1073741824 --fit-pct 10`.  Before anything is erased it
  also checks that `plan` **without** the flag still refuses the smaller
  target (naming the size, as it always did), that `plan --fit-largest 1%`
  refuses when a gigabyte is more than 1% of the guest's largest partition
  (skipped, with a line saying so, for a guest whose largest partition is
  100 GiB or more), and that the target images are byte for byte what they
  were after those plans, by their md5 on the host.
- **`fitbigger`**: targets 1 GiB bigger, the whole rebuild, judged the same
  way with `+1073741824`: the largest partition grows into the room, or,
  for LVM, the PV grows and the group gains free extents and no LV changes.
- **`nearfull`**: `smaller`'s targets, but the source phase fills `/` in
  the source overlay with random files under `/var/tmp` (nothing of the
  system is deleted) until `df` shows under 900 MiB free, then dumps it.
  `plan --fit-largest 10%` must then refuse, naming what the filesystem
  holds and has free, and the targets must be untouched.  A pass is the
  refusal: there is no backup, restore or verify phase.
- **`refuse`**: `smaller`'s targets for a guest whose largest partition is
  a stack `--fit-largest` won't resize.  `plan` must refuse naming the
  stack, and the targets must be untouched; no backup or restore either.
  Its guests are the md ones (`debian13-stack`, `ubuntu26-raid`,
  `rocky10-raid5`), the ZFS ones (`debian13-zfs`, `ubuntu24`,
  `ubuntu26-zfs`, `ubuntu26-zfsmirror`) and `fedora44-raid`, whose btrfs
  spans two disks.  `ht1-offline.sh` takes `refuse` too, for `redox` and
  `sculpt2610`: a layout of another family keeps its own partition table,
  which `--fit-largest` doesn't rewrite, so a smaller target stays refused
  there.  (`ht1-bsd.sh` doesn't: its rescuer is built in the backup phase,
  so a BSD refusal would have to back the guest up first.)

`HT_FIT=fill` with `HT_VARIANT=bigger` (holt-json.md's RT10n, built
2026-12-07) tests `--fit SRC=fill`: `bigger`'s targets, and load gets
`--fit SRC=fill` for each mapped source disk instead of no flag, in
`RUN/GUEST-bigger-fill`.  It is judged as `fitbigger` is, with `judge.py
--fit +1073741824` and no `--fit-pct`: the largest partition takes the
whole gigabyte, rounded down to a MiB.  Tiny Hat is refused (it grows
THDATA itself).  Run 2026-12-07 on Chopin: `debian13` (btrfs) and
`rocky10-lvm` (LVM: the PV grows, the group gains free extents).

`HT_FIT=fill-lv` with `HT_VARIANT=bigger` (holt-json.md's open question
37, built 2026-12-10) tests `--fit SRC=fill-lv`: as `fill`, in
`RUN/GUEST-bigger-fill-lv`, judged with `judge.py --fit +1073741824
--fit-lv`: where the largest partition holds LVM (or LVM inside LUKS),
the PV's new extents all go to /'s LV (else the largest), whose dm
device, LUKS and filesystem grow with it, nothing else.  A guest whose
root is a linear LV: `rocky10-lvm` first.  Not run yet (the user's).

`HT_FIT=PCT` (a whole number 1 to 99; RT10n's review fixes, 2026-12-07)
with `HT_VARIANT=bigger` or `smaller` gives load `--fit SRC=PCT` for each
mapped source disk instead of `--fit-largest`, and judges with `--fit-pct
PCT`, in `RUN/GUEST-VARIANT-fitPCT`.  `HT_DELTA_GIB=N` (with `bigger`,
`fitbigger` or `smaller`) makes the targets N GiB bigger or smaller than
the source's disks instead of 1, so a fit far past `--fit-largest`'s 50 %
runs on a guest; the directory gains `-Ng`.  Neither goes with Tiny Hat.
For example `HT_VARIANT=smaller HT_FIT=75 HT_DELTA_GIB=9` shrinks
`debian13`'s 13 GiB root by 9 GiB, about 68 %.

`HT_RESUME=1` (holt-json.md's RT10o, J14, built 2026-12-07, changed by
its review) tests Go on by opening.  After the restore stage, close runs;
`status --json` must then say Go on with `open` first
(`logs/rebuild-resume-status.json`), and the stages it lists run, tagged
`-2` (`rebuild-open-2.out` ...): open, mount, boot and close, the copy
complete.  Then the rescuer reboots (ht1.sh: the guest's own reboot;
ht1-bsd.sh: a power cycle through `console-boot.py`, since FreeBSD's boot
blocks ask for the restored GELI provider's passphrase), so the session's
records and marks are gone.  In ht1.sh (since holt-json.md's open
questions 41 and 43, 2026-12-09) every disk has a serial bko-holt reads
(a virtio disk's `/sys/block/NAME/serial`): the source's are the guest's
own `--disk-serials` (aeon, truenas25-mirror), else `bkosrcI`; the
rescuer's targets' are `bkotgtI` (its own disk `bkoresc`, the decoy
`bkodecoy`), never the same string as the source's, or J14 would take a
target for the machine's own disk.  So each target is known to be another
disk: status must still offer Go on with `open` first, every target
`resumable` and `all_done` false (`logs/rebuild-reboot-status.json`);
`--only open --json --commit` must exit 0
(`logs/rebuild-reboot-open.json`; under `--json` load refuses a key file
that others can read, so a LUKS guest's passphrase is given there as a
private copy, deleted after), and the stages status listed after open
run, tagged `-3` (mount, restore again over the copy, boot, close).  Where
status says `ask_again` (it can't tell more while a container is closed), it
is asked once more after open (`logs/rebuild-again-status.json`).
ht1-bsd.sh is unchanged and still expects the refusal (its rescuers'
targets get no serial distinct from the source's: illumos' carry the
source's own, for its devids), so status must refuse Go on, every target
`resumable` false, and `--only open --json --commit` must exit 4 with an
`open_refused` per target (ht1-lib.sh's `resume_refused`).  Where
no target carries the layout's identifiers (OpenBSD's MBR: holt-json.md's
open question 42), status can't offer open after close, so open, mount,
restore, boot and close run instead.  verify judges the result.  A plain
run only: not with `HT_VARIANT`, json, +img, `HT_THROUGH` or Haiku.  Runs:
2026-12-07 (the first form, a reboot then Go on) `debian13-stack`,
`debian13-zfs`, `freebsd15-geli`, `openbsd8-crypt`, `omnios60`; after the
review, `debian13-stack`, `freebsd15-geli` and `openbsd8-crypt` on
Chopin, `omnios60` on Cage.  The serials' form (Go on after the reboot)
hasn't run yet: it waits for the next HoltTest1 run.

`judge.py --fit BYTES [--fit-pct PCT]` works the new geometry out from the
source dump alone, as `load` works it out from the same numbers: the last
usable LBA the target has, the overrun past it rounded up to a whole MiB
(or, for a bigger target, the room rounded down and capped by PCT), and the
largest partition of each disk.  Anything load would have refused outright
is reported rather than judged: an exact tie for largest, an MBR logical
partition, a shrink past PCT, a stack it won't resize.  Then every size
that follows: the partition and the ones after it, the filesystem's own size and
block count, a mkfs's geometry (XFS's AGs, ext's inode count, F2FS's
segments), LUKS's payload and what is inside it, and LVM's PV size, extent
count and the one LV a shrink takes the rest from.  Each of those must come
back at exactly the value judge.py worked out, so a run that fitted nothing
fails as surely as one that fitted the wrong partition.  Everything else
must match as it must without the flag: every UUID, label, type, mount
option, and the other partitions' sizes.  A filesystem the source left short
of its container's end (JFS's aggregate) is its mkfs's business, and
judge.py says so rather than expecting a figure.  `judge.py --fit-plan
BYTES [--fit-pct PCT] LAYOUT.json` prints what the fit comes to on a layout
(`DISK LARGEST AMOUNT LARGEST_BYTES HOLDS` per disk, then its problems),
which is what the drivers check their own run against.  A disk with no
partition to fit (a zvol, a guest's `/dev/ram0`) prints `-` in those
columns, which is no stack for the `refuse` check to look for in the
refusal; `judge-test.py` (`python3 -I judge-test.py`, no host and no VM)
holds the mode's cases, the drivers' reading of a plan among them.

Which guests suit which variant comes from the largest partition of each
disk: `smaller` and `fitbigger` want a stack load can remake, which is
every plain-filesystem guest (ext2/3/4, XFS, btrfs on one device, F2FS,
JFS, NILFS2), `omarchy` (LUKS on a plain partition, btrfs inside) and
`rocky10-lvm` (a PV with one group, `/` XFS and swap).  `nearfull` wants a
guest that is nearly full already, since the fill is written into the RAM
disk: `pop24` (3.0 GiB free), `omarchy` (3.8), `mint22` (4.2).
`ram-size.sh` adds 4 GiB to `nearfull`'s D for it; give the queue line its
own `=D` if that isn't enough.

## The arm64 guests: 1ARM

HoltTest1 **1ARM** is the round trip of the five arm64 guests on Bigfoot:
`debian13-arm64`, `ubuntu26-arm64`, `fedora44-arm64`, `alpine324-arm64` and
`debian13-zfs-arm64` (docs/design/arm64.md, A6). `1ARM +img` is the same
with A4's arm64 image as rescuer: debian13-arm64 and debian13-zfs-arm64
by default.

- **ht1.sh** runs an `*-arm64` guest only on an aarch64 host, and any other
  guest only on a host that isn't one.
  - bko-holt and rustic-bko are `linux-arm64`'s (`HT_HOLT_BIN`,
    `HT_BKO_BIN`, holt-bin's or bko-bin's `linux-arm64/`).
  - The `+img` pin is `img-pin/linux-arm64`.
  - The rescuer is `rescuer/rescuer-arm64.qcow2`, which
    `make-rescuer.sh --arch arm64` makes from ubuntu26-arm64 (UEFI,
    Ubuntu's OpenZFS 2.4, every mkfs). It takes no bin/ debs, which are
    amd64's.
- **ram-sizes.tsv** has Bigfoot rows for the five. ubuntu26-arm64's D 10
  is over Bigfoot's 9.0 ceiling, so it runs on /bkoscratch.
- **ht1-queue.sh** holds an arm64 line to the same rescuer and no debs.

All of 1ARM from the Mac:

    testvm/arm64/a6-run.sh --only 1ARM,img

By hand, on Bigfoot (after the rescuer):

    cd ~/backotter-work && WEAR_TAG=ht1:a6x:debian13-arm64 HT_PORT=2690 HT_RAM=1 \
      HT_BKO_BIN=DIR HT_HOLT_BIN=DIR ./cmp-run.sh --reserve 3 4 sudo -E testvm/holttest1d/ht1.sh debian13-arm64 a6x

Here DIR holds `linux-arm64/{rustic-bko,bko-holt}` and a `SHA256SUMS` of
`./linux-arm64/NAME` lines. a6-run.sh's `RUN/bins` is one.

## The rescue image as rescuer: +img

`HT_VARIANT=img` (built 2026-11-10, for Test2's ImgTest2) runs the rebuild
in BackOtter's own rescue image of the guest's system, its `--test` build,
instead of the rescuer: ht1.sh for Linux, ht1-bsd.sh for FreeBSD, NetBSD,
OpenBSD, DragonFly, illumos and Haiku.  It is the restore a user gets from
the stick, onto an old target: the panel is `holt.img_panel` in
`testvm/test2/classes.json`, 12 guests (`debian12`, `ubuntu24`,
`rocky10-raid5`, `nixos2605`, `debian13-stack` and `aerynos` for Linux;
`freebsd14`, `netbsd11`, `openbsd8`, `dragonfly6`, `omnios58` and
`haiku6`), each in `RUN/GUEST-img`.

- **The pin.** The run takes the image from
  `$T2_HOST_ROOT/img-pin/PLATFORM/` (default `/bkoscratch/test2`), which
  `t2-host tool img pin PLATFORM` fills: `rescuer.img`, a hard link of the
  `--test` image (or a reflink copy), its sha256, and the image's own
  bko-holt, rustic-bko and restic-bko, checked against the image's
  `bko-bin.sha256`.  A run refuses with no pin or with `bins-stale` there,
  and the rebuild checks that the pin is still the one the run started
  with (a re-pin during the run is a harness FAIL).  HoltTest2 pins before
  it runs `+img` cells and builds no bko-holt for them; by hand, pin first.
- **Its binaries.** The load runs the image's own
  `/usr/local/bin/bko-holt` and `/usr/local/bin/rustic-bko`
  (`/boot/system/non-packaged/bin/` on Haiku), as a user's would; source
  and backup take the pin's copies of the same two, so the dumps and the
  load are one build.  On Linux nothing is installed in the image: the
  setup checks every tool load may run (each `mkfs.*`, `zpool`, `zfs`,
  `mdadm`, `cryptsetup`, `lvm`, `sgdisk`), and one missing is a FAIL.
- **The boot.** The image is the first disk, through a 16 GiB throwaway
  overlay, in the source's firmware mode (`--uefi`, and `--no-secure-boot`
  where the guest has it), as a stick boots in the machine's own;
  ht1-bsd.sh adds the rescuer guest's options (omnios60's
  `--legacy-virtio-net`, haiku6's `--disk-bus sata`).
  `img-boot.py LOG PLATFORM PUBKEY -- vm-run ...` runs it with the serial
  console on its own stdin: at each `Choose [1-4]: ` it picks the shell,
  types the run's public key into `/tmp/bko-k` and starts `sshd` with
  command-line options (`AuthorizedKeysFile`, `PermitRootLogin
  prohibit-password`, `AllowUsers`, no passwords), which win over the
  image's own settings.  Nothing in the image file changes.  The menu, the
  prompt and the typing rates are `stick/boot-test.py`'s, and so is
  `console-rescue`: an image whose console runs bko-rescue must have shown
  bko-rescue's own screen by then.  At its fallback menu alone no sshd is
  started, `logs/rescuer-serial.log.vm-run` says why, and the run FAILs at
  "rescuer boots" at once, with that line.
  `img-boot.d/PLATFORM.json` holds what differs: FreeBSD turns its line
  editor off first, DragonFly is typed at 960 bytes a second, illumos adds
  `/usr/lib/ssh` to the PATH and marks root `NP` (not locked) in the
  RAM disk's `/etc/shadow`, and Haiku logs in as `user` on SATA disks.
- **The key** is made for the run in R (`R/img-key`), deleted at the
  rebuild's end and in `ht_release`, and never moved to K: so `+img` runs
  only in the RAM disk (`HT_RAM=1` under a reservation) and refuses
  `HT_KEEP=1` and `HT_CLEAN=0`.  No image carries a key.
- **The repository.** Linux mounts the share over 9p, as its other runs
  do.  On the other systems backup and verify keep the rescuer guest: its
  disk holding the repository (through a throwaway overlay) is the image's
  last disk, after the decoy, mounted read-only at `/tmp/bko-repo`.  On
  illumos it keeps its serial, `bkoresc`, and the image's disk is `bkoimg`:
  illumos opens a pool's whole-disk vdev by the devid its label records.
- **Queues and sizes.** A todo line `GUEST+img` runs it; `ram-size.sh`
  sizes it as its guest.

First runs (2026-11-10 and 11-11, Test2's test worlds): `debian12`,
`debian13-stack`, `aerynos`, `ubuntu24` and `rocky10-raid5` pass on the
Linux image.  `nixos2605` failed: load made its bcachefs with the image's
tools at on-disk version 1.39 where the source's was 1.13, and the
restored disk booted but the host's `vm-mount` couldn't read it in verify.
Load now formats at the source's `version_min` (`--version=1037`, e2b31ad),
and on the image of 2026-11-11 built with that bko-holt `nixos2605` passes
on both hosts.
On the other systems' images of 2026-11-07 only `haiku6` passed.  The
rest failed on defects that were fixed, not classed: the read-only roots
(`mkdir: /mnt/bko-target: Read-only file system`: the builders now ship
that directory, and FreeBSD's a tmpfs on `/mnt` for `zpool create -R`),
NetBSD refusing bko-holt's second open of a block device (bko-holt keeps
the first open), illumos importing the image's own disk as the pool (the
serials above), and `refuse-root` let through on FreeBSD, NetBSD and
DragonFly (bko-holt now knows the stick by its config partition's
label).  On images rebuilt with those fixes, `freebsd14`, `netbsd11`,
`dragonfly6`, `omnios58` and `haiku6` passed; `openbsd8` failed, rustic-bko
killed out of swap during the restore (the image's VM has 3 GiB and no
swap).  rustic_core 3bb01f1 bounds a restore's memory, and `openbsd8` has
passed since 2026-11-17.

## The --json rebuild: HT_VARIANT=json

`HT_VARIANT=json` (docs/design/holt-json.md, "Testing"; RT10j, built
2026-11-24) is a plain run, in `RUN/GUEST-json`, whose rebuild and verify
run a second time with bko-holt's `--json`, the way bko-rescue will run
it; both drivers take it (ht1.sh, ht1-bsd.sh), and it needs a bko-holt
with `--json` (`HT_HOLT`, until holt-bin's has one).  Since 2026-12-23 it
is HoltTest2's cell `GUEST+json` on debian13-stack and freebsd15-geli
(docs/design/rescue-tui.md, "The +json cells"); on another guest it is run
by hand.  Its lines in the drivers are `# t2-only: json` blocks, and its
own files `ht1-json.sh` (the second pass) and `ht1-json.py` (its checks;
`ht1-json-test.py` tests them): those cells alone key them.  It keeps both
rebuilds' targets, so it needs more of the RAM disk than the plain run
(ram-sizes.tsv's json rows; another guest's by hand: `=D`).

- **The text run** is a plain run's but for its key files: in both runs
  the passphrase file and the repository's password file are copies in a
  private directory of the rescuer (`/run/ht1-keys`, `ROOT/ht1-keys` on the
  others; 0700, each file 0600), as `--json`'s key-file checks want (J3),
  so the two runs' commands are the same, paths and all.  GELI's and
  softraid's key files (`/tmp/ht1-geli`) pass the checks as they are.
- **The json pass** is the driver's own rebuild run again on new targets
  (`dst-json-I.qcow2`) in a second throwaway rescuer, the refusals and
  the text dry run left out (`HT_QUICK`'s), its logs in `logs/json/`, its
  report lines `PASS json: ...`.  Before its stages, under
  `BKO_HOLT_NO_COMMIT=1`: `--version --json` says `no_commit`, `load
  --commit --json` is refused (exit 2, a `no_commit` `bko-holt-error`),
  `plan --json` of the whole argument list is `ok`, the decoy mapped in
  the first target's place without `--erase` is refused by the checks (the
  text run's refuse-decoy: `problems` with the decoy's `not_blank`, `end`
  4, no command run), and a dry run (`load ... --through close --json`
  without `--commit`) ends 0 with every command `would`, boot and close
  among them; the two leave every target's and the decoy's image as it was
  (md5 on the host after a sync).  Then each
  stage: its `plan --json`, and the stage with `--json --expect-plan` of
  that plan's hash, its events passing testvm/rescue/holt_schema.py and
  ending 0, each command's `cmd_done` 0; `status --json` after it, the
  stage done.  After the stages: the commands the events ran are in the
  text run's load.log, in order (but the archiver's `--json-progress
  --progress-interval 1s`, text mode's `--no-progress`; the boot stage's
  wipe of bko-holt's own keys, the command `keys_done` names, as the one
  line bko-holt logs for it), the dry run's are the ones that ran, and the
  json pass's load.log is the text run's.
- **No PASS without the --json checks:** a json run that passes has had
  its json pass when its phases had a rebuild (`logs/json/rebuilt`) and its
  json verify when they had a verify (`logs/json/verified`), else a FAIL
  (`HT_KEEP=1`, which keeps the text run's rescuer up, or a verify alone
  after a json pass that failed).
- **The verify** runs again on the json pass's disks (`logs/json/`,
  `dumps/json/`): judge.py's verdict must be the text run's (the same
  DIFF lines and count of differences; what it ignored, a boot's own
  fields, may differ), and so must judge.py fs's on Linux; the restored
  `/var/log/bko-holt` (read from the booted restored system) is the text
  run's.
- **"The text run's"** for a load.log (ht1-json.py logcmp) means but for
  what `--json` changes there: the argv lines (`==== bko-holt load ...`),
  the archiver's flag and the one status line the log keeps, and a
  private write's text, which the json log gives as its size and SHA-256
  (checked against the text log's, and with the writing runs' events each
  write they mark `private` must be one: its text logged as it is fails);
  no more status lines than archiver runs (the log keeps each one's last);
  the plan's notes, which only a text run logs, right after its argv line:
  they must be the notes of that stage's `plan --json`, all and in order;
  and but for output lines that differ
  between any two runs, text and text too: dd's time and rate, the time in
  `# settle: done in N s`, and the rescuer's own pids and mount namespaces
  in umount-tree's lines.
- **A note, not a FAIL:** the whole run's plan, made before the partition
  stage, against the restore stage's plan of the same arguments made
  after it.  On OpenBSD they differ: the target's kernel serial there is
  its disklabel's DUID, which the partition stage writes (holt-json.md,
  "What RT10j found").
- **Recordings:** each `--json` call's argv is beside its output
  (`logs/json/json-NAME.argv`, `.json` or `.events`, `.err`, `.exit`);
  `ht1-json.py record OUT logs/json GUEST` makes the fake's scenario of
  them (testvm/rescue/scenarios/rec-GUEST), each stage's plan before it,
  and replays it through the fake (`ht1-json.py replay`, with
  `FAKE_BKO_HOLT_STATE`: one argv answered in turn by each recording of it,
  each `--expect-plan` the hash of the plan before it).

By hand, with a bko-holt built from the tree under test (build-holt.sh,
`HOLT_OUT` of your own) and a reservation about twice a plain run's (two
sets of restored disks):

    cd ~/backotter-work && WEAR_TAG=ht1:RUN:GUEST-json HT_PORT=2691 HT_VARIANT=json \
      HT_HOLT=DIR/PLATFORM/bko-holt setsid -f ./cmp-run.sh --reserve D M \
        sudo -E testvm/holttest1d/ht1.sh GUEST RUN >/bkoscratch/holttest1d/RUN-GUEST.log 2>&1 </dev/null

RT10j's five, one a family, all PASS (run rt10j2, 2026-11-24, 10-17 min
each): `debian13-stack` (LUKS on md, LVM, UEFI; the Debian 13 guest with
both), `freebsd15-geli`, `openbsd8-crypt` (softraid CRYPTO), `omnios58`
(ZFS) and `haiku6`, reserved 9, 6, 8, 7 and 7 GiB of RAM disk (peaks 5.6,
1.6, 5.6, 3.9 and 5.8) and 4-5 GiB of memory (peaks 2.5-3.1 anon).

## A LUKS2 header the dump can't read

Two plain runs of a guest with one LUKS2 container (`ubuntu26-luks`), for
load's `luks_unread` and `--accept-luks-defaults` (docs/design/layload.md).
`HT_SOURCE_PREP` readies the damage to the header's metadata on the running
source, ht1.sh does it last before the dump and reads it back from the disk,
and nothing reboots; two settings do the rest.
HoltTest1's only: their lines in ht1.sh and judge.py are `# t2-only:
luksunread` blocks, which key no Test2 cell, and such a run writes no ledger
row (`testvm/test2/tests/test_ht1_luksunread.py` tests them).

- **A**, `prep/luks-damage-first.sh` with `HT_KEEP_LUKS=1`: the first copy.
  The dump runs with `--keep-luks-header all` and the header is written back,
  without a flag; judge.py allows nothing.
- **B**, `prep/luks-damage-both.sh` with
  `HT_LOAD_ARGS="--accept-luks-defaults vda3"`: both copies.  cryptsetup's
  luksHeaderBackup refuses such a header, so none is kept.  Before anything
  is written, load without the flag must exit 4 with `luks_unread` and no
  other problem (logs/rebuild-luks-unread.json); then every load call from
  the dry run on has it, and judge.py's `--luks-defaults vda3` lets that
  container's cipher and key size, KDF and tokens differ, by name.

The dump must have `json_error` for the damaged container, else the run is
HARNESS: any cryptsetup command that reads the header as root repairs a
damaged first copy from the second (run lu1a, 2026-12-22: ht1.sh's own
`cryptsetup status`, between the prep and the dump), so the damage may be gone
before the dump reads it.  The dump itself must not write to the source: its
own cryptsetup calls run on a private copy of the header (holt/src/lukscopy.rs),
so logs/source-luks-unread.txt says "copy 1 still damaged" after it (up to run
lu2a, 2026-12-22, "was repaired": the dump's luksHeaderBackup had done it).
After the dump the header is put back as it was, since the backup
opens the container offline, and the source is dumped again:
dumps/src-read.json is what judge.py holds the restored system to, the data
offset, sector size, UUID and label included.  B's new container gets the
guest's old passphrase, so it doesn't show that the old one is lost.

## Late snapshots

The plan of a system with btrfs snapshots that it needn't have to start has a
stage `snapshots` after `boot` (docs/design/live-first.md).  The drivers read
the plan first (`logs/rebuild-plan.txt`) and run the stage only where it is
there, so an older bko-holt gets the stages it always had.

For the guest tests in section 6 of that document, on `tumbleweed`.  Such a run
writes no ledger row, and its lines are `# t2-only: late` blocks, which key no
Test2 cell (`testvm/test2/tests/test_ht1_late.py` tests them).
`HT_SOURCE_PREP=prep/late-snaps.sh` makes four snapshots, each with 128 MiB
that nothing else has (`prep/late-big.sh`: 1 GiB).  Its LATE lines in
`logs/source-prep.txt` have each one's path in the btrfs, and its own file.  So
run `source backup` first, read them, then run `rebuild verify` with the same
settings and these:

- **A damaged backup**: `HT_LACKS=PATH HT_LATE_DAMAGE=FILE`, both of one LATE
  line.  Before the rebuild, `late-pack.py` cuts a pack short that holds only
  contents of FILE.  The stage must end with 7, and `status --json` name PATH
  and no other.  Then the pack is put back, and the stage run again must end
  with 0 and nothing missing.  Verify is then as ever.
- **A power cut**: `HT_LATE_CUT=3`, for `source` too (its disks need serials).
  `late-cut.sh` resets the rescuer, nothing synced, while the stage fills its
  third snapshot.  `status --json` must go on by opening, without restore or
  boot, and those stages finish the rebuild.
- **A small disk**: `prep/late-big.sh` with `HT_VARIANT=smaller`,
  `HT_DELTA_GIB=N`, `HT_FIT=PCT`, for every phase.  Take N so that 2 to 3 GiB
  stay free beside the live system: the prep's first `df` in
  `logs/source-prep.txt` says how much the source has.  `HT_LACKS="PATH ..."`
  names those that must be missing.  Verify then still reports them as FAILs:
  its judges don't know this setting.

## The btrfs's top level

What no mount of a btrfs system shows (BigLinux's Timeshift snapshots, the
files of the top level itself) is in no backup of the running system, and load
leaves it out.  `HT_TOP_ROW=1`, set for every phase, puts it in the backup, and
load must bring it back (docs/design/unreached-subvolumes.md):

    HT_TOP_ROW=1 HT_SOURCE_PREP=prep/biglinux-timeshift.sh ht1.sh biglinux RUN

- **source**: the dump for load (`share/layout.json`, kept as
  `dumps/src-row.json`) gets a row for the top level.  It leaves out every
  mounted subvolume.  The source's own dump, `dumps/src.json`, gets none, as
  the restored system's dump has none to compare it with.
- **backup**: rustic-bko backs up the top level too, and merges the two
  snapshots into one.  fsmeta records it (`srctop-meta.json`).
- **verify**: the restored top level's record must be the source's
  (`logs/fsjudge-top.txt`, whose last line says how many paths it compared).
  No rule of the boot stage or of a distribution excuses a difference there.
  Two things are excused: a snapshot's file that has the holes of its live copy,
  and the time of an empty folder that stands for a nested subvolume.
  The judge of the dumps no longer excuses a missing Timeshift
  snapshot, nor a subvolume that had files and has none.  It lets a snapshot
  lose its parent only where the plan's rule R2 says that it can't be made as
  a snapshot.
- **verify**, the extents (`logs/snaps-judge.txt`, by `judge.py snaps`): the
  check takes in the writable snapshots and those that no mount shows.  What
  the btrfs holds beside the live subvolumes may not grow by more than 64 MiB
  and the size of `/boot`: snapshots that share with each other, but not with
  the live system, fail.

`vm-mount` mounts all that fstab names.  A subvolume that the source had not
mounted would so be in the backup twice; the run is then a harness failure.
`HT_NOT_MOUNTED=/data`, also set for every phase, has `vm-mount` leave that one
line out.  Verify then checks that the restored system has mounted it, with files
in it, and unmounts it again before the dump, as the source's dump was made.

`prep/biglinux-unreached.sh` makes one of each kind that load treats in its own
way: a Timeshift date with `@home`, an old root, a volume and its snapshot, such
a `/data`, odd names, and files of the top level itself:

    HT_TOP_ROW=1 HT_NOT_MOUNTED=/data HT_SOURCE_PREP=prep/biglinux-unreached.sh ht1.sh biglinux RUN

It goes with a plain run or `HT_VARIANT=smaller`, also with the settings of
"Late snapshots", and writes no ledger row: its lines are `# t2-only: top-row`
blocks, which key no Test2 cell
(`testvm/test2/tests/test_ht1_toprow.py` tests them).  fsmeta's records hold
every file of every such snapshot, so reserve more memory than for the plain
run; the record and the boot of the restored disk run in turn.

## Comparison runs

Settings for the fsmeta/judge comparisons of one bko-holt against another
(BASE and FIX, each by `HT_HOLT_BIN=DIR`, DIR/linux/ and DIR/freebsd/
inside; the user approved the comparisons 2026-12-23).  No Test2 cell
sets them: their lines are `# t2-only:` blocks (`redump`, `no-t2-row`,
`key-file-from`, `new-passphrase`, `answer-prompt`, `bootunread`, `guest-key`, `probe`) in
ht1.sh, ht1-bsd.sh, ht1-offline.sh and ht1-lib.sh, which key no cell
(`testvm/test2/tests/test_ht1_cmp.py` tests them; `source-disks` in ht1.sh
and `whole-disks` in vm-mount are cmp-wd-test.py's).  ht1-offline.sh, which
ht1.sh hands `redox`, `sculpt*` and `qubes*` before it reads them, takes
`HT_NO_T2_ROW` and refuses the others (exit 2) before anything is made.

- `HT_NO_T2_ROW=1` (ht1.sh, ht1-bsd.sh, ht1-offline.sh): the run writes
  no Test2 ledger row.  Every comparison run sets it: rows_holt's
  DEBUG_ENV doesn't know `HT_HOLT_BIN`, so such a run's row, a planned
  FAIL too, would count for its cell.
- `HT_SOURCE_REDUMP='NAME=FILE[:off] ...'` (ht1.sh, ht1-bsd.sh): after the
  source's dump, in the same boot, the source is dumped again by each FILE
  (an absolute path on the host: another bko-holt build), with the main
  dump's own flags, into dumps/src-NAME.json (stderr
  logs/source-dump-NAME.err), in the order given; logs/redump.txt names
  each FILE by its sha256.  `:off` (ht1.sh only) first runs a fault prep's
  `/run/bko-fault/off`, once: the fault stays off for every later dump.
  So `HT_SOURCE_REDUMP="clean=FIX:off baseclean=BASE"` beside a fault prep
  gives the clean dumps judge.py is run on by hand, and
  `HT_SOURCE_REDUMP=base=BASE` on a healthy source gives BASE's dump beside
  the run's own.
- `HT_KEY_FILE_FROM=STAGE` (ht1.sh, a plain run of a source with a
  passphrase): the `--key-file` arguments ht1.sh gives load are left out of
  the dry run, of every stage before STAGE and of their status calls, and
  given from STAGE on.  `boot` is crypttab-key-link's mixed case: the
  containers are made with load's temporary key, which the boot stage's
  key step removes.  With no `--key-file` to leave out, the run is HARNESS.
- `HT_NEW_PASSPHRASE=1` (ht1.sh; with `HT_KEY_FILE_FROM` at format, mount,
  restore or boot, and `HT_NO_T2_ROW=1`; not close, which leaves the boot
  stage no `--key-file`, so its key step leaves one keyslot whichever
  bko-holt runs it): assemble's prompt for a new passphrase, emulated on
  a container that has none (KL-M's option (b),
  on chimera-uefi).  Load asks for one beside its temporary key where GRUB
  reads /boot through the container or the encrypt hook opens it with a key
  file of its own, and ht1's ssh can't answer it.  Between the restore and
  boot stages, each container of a `--key-file NAME=FILE` that
  `HT_KEY_FILE_FROM` kept from assemble (so made with the temporary key
  `/run/bko-holt/keys/NAME`, a `/` in NAME as `_`) gets FILE, the share's
  passphrase, in a keyslot of its own: `cryptsetup luksAddKey
  --key-file=/run/bko-holt/keys/NAME` with the `--pbkdf` options (and
  LUKS2's `--hash=`) of the container's last luksFormat in load.log, as the
  prompt's luksAddKey has them; then FILE must open it, and its luksDump
  is kept (logs/rebuild-newpass.txt).  The note says whether FILE has the
  bytes of the key file crypttab gives NAME in the restored tree.  If it
  has, the boot stage's key step finds that the key file opens the
  container already, and a bko-holt that then removes the temporary key
  leaves one keyslot (FILE's, maybe at index 1), one that doesn't leaves
  two.  It tests that removal, not the prompt.  A NAME with no such
  luksFormat (a ZFS encryption root) is left as it is, with a note.  It is
  HARNESS when the luksFormat names a keyslot (`--key-slot=`: which one
  the prompt would take isn't known), when assemble asked for a passphrase
  itself, when the add or the check fails, or when no container had the
  temporary key.
- `HT_ANSWER_PROMPT=1` (ht1.sh; with `HT_KEY_FILE_FROM` at format, mount,
  restore or boot, and `HT_NO_T2_ROW=1`; not with `HT_NEW_PASSPHRASE`):
  assemble's own prompts for a new passphrase, answered (crypttab-key-link's
  mixed case on debian13-hostile and linuxlite82, whose GRUB reads /boot
  through the container).  Load runs `cryptsetup luksAddKey
  --key-file=TMP ... DEV` with its own standard input; where that is no
  terminal, cryptsetup takes one line of it as the passphrase.  So assemble
  gets the share's passphrase there, two lines for each container, read in
  the rescuer from the share: it is in no argument and no log.  The one
  difference from a person at a terminal is that cryptsetup doesn't ask a
  second time to verify.  Nothing can wait: past the last line cryptsetup
  fails ("Nothing to read on input.").  Then every luksAddKey with a
  temporary key and no new key file in that call's load.log is a prompt that
  came, and the passphrase must open its container, in the keyslot the
  command names (logs/rebuild-answer.txt, with the luksDump, where the
  temporary key's keyslot is still active; logs/rebuild-answer-load.log).
  It is HARNESS when no such prompt came, when one was left unanswered, and
  when the passphrase doesn't open the container.
- `HT_GUEST_KEY=FILE` (ht1.sh; with `HT_NO_T2_ROW=1`): the guest's key when
  vms/GUEST has none, for a source a prep encrypted (R11's
  prep/zfs-r11-vault.pass on debian13-zfs).  It is the run's gpass: vm-mount
  `--key`, the share's passphrase, load's `--key-file NAME=/mnt/share/passphrase`
  for each LUKS volume and each ZFS encryption root with a passphrase, and
  the boot stage's key-file check.  Never drop a key file into the shared
  vms/GUEST instead: other sessions' runs read it.  A guest with a key of
  its own refuses it (exit 2).
- `HT_PROBE=FILE` (ht1.sh; with `HT_NO_T2_ROW=1`): a read-only script of the
  test's, copied to the guest's /run/ht-probe and run as root by `sh` (300 s
  at most), in the source right after its dump (logs/probe-src.txt, stderr
  probe-src.err, exit status probe-src.rc) and in the restored system once
  its boot state is read, before its dump (probe-dst.*).  Its exit status
  is a note, never a verdict: it is an oracle that doesn't go through
  bko-holt's dump, which judge.py can't be (two dumps that lose a value
  the same way agree).  R11's is probe/zfs-r11-probe.sh, judged by
  `cmp-rig.py r11`.
- `HT_BSD_HOOK=FILE` (ht1-bsd.sh; with `HT_NO_T2_ROW=1`, a plain run): bash
  of the test's own, read before the first phase, so that it can wrap the
  driver's functions: change the source before its dump, mount it as it was
  mounted.  testvm/freebsd-covered-mount/hook.sh is the one there is.
- `HT_PROBE_KEY=1` (with `HT_PROBE`, a guest with a passphrase): the
  passphrase is in the guest's /run/ht-probe-pass, root's alone and in RAM,
  while the probe runs, sent over ssh's standard input and removed after it.
- probe/luks-keyslots.sh, an `HT_PROBE` for a LUKS source with
  `HT_PROBE_KEY=1`: every container's active keyslots, their KDF and cost,
  and which of them each of the user's keys opens (the passphrase, and the
  key files crypttab and the initramfs' settings name), each keyslot tried
  by itself (`cryptsetup open --test-passphrase --key-slot=N`, which an open
  and mounted container takes too).  It records no key, salt or digest.
  `cmp-keyslots.py RUN/GUEST` prints both sides per container and what
  differs: keyslot numbers, costs, a keyslot no key tried opens (load's
  temporary key, left), and as LOST a key that opened a keyslot in the
  source and opens none now.  Exit 0 the same, 1 something differs but no
  key is lost, 3 a key or a container lost, 2 the records can't be compared.
  It is no part of the run's verdict: run it on the records by hand.  The
  mixed case, whole:

      cd ~/backotter-work && WEAR_TAG=ht1:RUN:debian13-hostile \
        HT_NO_T2_ROW=1 HT_KEY_FILE_FROM=boot HT_ANSWER_PROMPT=1 HT_PROBE_KEY=1 \
        HT_PROBE=$PWD/COPY/testvm/holttest1d/probe/luks-keyslots.sh \
        COPY/testvm/holttest1d/cmp-launch.sh 2 4 \
        sudo -E $PWD/COPY/testvm/holttest1d/ht1.sh debian13-hostile RUN
      COPY/testvm/holttest1d/cmp-keyslots.py /bkoscratch/holttest1d/RUN/debian13-hostile
- `HT_SOURCE_DISKS='SIZE[,SIZE...]'` (ht1.sh, a plain run of a guest on
  virtio disks; with `HT_NO_T2_ROW=1`): blank disks (`1G`, `512M`) after the
  guest's own, which an `HT_SOURCE_PREP` lays out.  From then on each is a
  disk like those: in every boot, with a target of its own that load is told
  to map and erase, in the dump, the backup and the judges.  Its content may
  be on the disk itself, with no partition: vm-mount then counts such a disk
  as one (`VM_MOUNT_WHOLE_DISKS=1`, set for the run's calls alone).  Six
  disks at most, the guest's own too.
- `HT_SOURCE_PREP_KEY=1` (as above, a guest with a passphrase): the
  passphrase is in the source's /run/ht-prep-pass, root's alone, during each
  round of the prep, for a container that is to open with it.
- `cmp-wd.sh` (with cmp-wd-guest.sh and cmp-wd.py) is the whole-disk
  comparison's rig (2026-12-23): what is on a disk itself, over or under what
  is left of a partition table, through the BIOS rescuer, each side loading
  its own dump.  Its header has the cases (wd-A, B, M, F, C, V).  The booted
  guests' preps are prep/wd-luks.sh (debian13-hostile), prep/wd-md.sh
  (fedora44-raid) and prep/wd-mixed.sh (fedora44-uefi).  cmp-wd-test.py tests
  all of it without a VM.
- `HT_VARIANT=bootunread` (ht1-bsd.sh, a FreeBSD source started by BIOS;
  in `RUN/GUEST-bootunread`) is a plain run, not `+img`: the run's own
  bko-holt does the load.  The load's layout.json is
  dumps/src-bootunread.json, the source's dump with its one freebsd-boot
  partition's `boot_code` copied from `HT_BOOTUNREAD_PART` (default
  vtbd1p1) of `HT_BOOTUNREAD_FROM`, a real dump of a boot area read with an
  error; judge.py reads the source's own dump.  `HT_BOOTUNREAD=base`: the
  load goes on as a plain run's, the partition on the new disk is noted as
  written or all zeros, and the restored disk's boot is waited for
  `HT_BOOTUNREAD_WAIT` polls (default 24, a few minutes).
  `HT_BOOTUNREAD=fix`: load without `--accept-empty PART` must exit 4 with
  `boot_area_missing` for that partition alone (logs/rebuild-bootunread.json),
  inside the refusals' first and last MiB check; every other load call
  gets the flag; after close the partition must be all zeros, and the
  `gpart bootcode ... DISK` line of load's note runs in the rescuer with
  DISK the new disk (logs/rebuild-bootunread-again.txt) before the verify.
  No `HT_THROUGH`, `HT_RESUME` or `HT_QUICK`.

## The MidnightBSD guests

`midnightbsd41` (UFS) and `midnightbsd41-zfs` (docs/design/midnightbsd.md),
BIOS and unencrypted, run by hand only: they are in no `vms` folder, not
published and not in Test2.  ht1.sh hands them to ht1-bsd.sh, which treats
them as FreeBSD sources (rescuer `freebsd15-ufs`).  `HT_GUEST_DIR=DIR`, an
absolute path to a folder named GUEST, says where the guest is.  It works for
every guest ht1-bsd.sh takes; there the folder's image can have any name.
`HT_HOLT=FILE` gives a bko-holt that knows MidnightBSD, until the promoted
one does.  The lines are `# t2-only:` blocks (`midnightbsd`, `guest-dir`),
which key no cell: a Test2 guest needs the `midnightbsd` ones made plain
lines, and its name in ram-size.sh's `fam()` and ht1-queue.sh.
`HT_VARIANT=bootunread` doesn't take MidnightBSD.  ht1-bsd-test.sh tests all
this, and compare/freebsd/rescue.sh's MidnightBSD part, without a VM.

## An ESP made by format: HT_VARIANT=espfmt

`HT_VARIANT=espfmt` (ht1-bsd.sh only; H7-09b's end-to-end proof, built
2026-11-26) is an `+img` run, in `RUN/GUEST-espfmt`, whose load reads the
source's dump with each imaged ESP left out (no `esp_image`,
`esp_image_too_big` set, as holt's `golden_plans.rs` `espfmt()` makes the
`GUEST+espfmt` golden plans), so load's format stage makes the FAT with
the rescue image's own mkfs (illumos `mkfs -F pcfs`, Haiku `mkfs -t fat`)
and `bko-holt fat-set`, and the restored system has to boot from it
(oi2610's UEFI loader comes from installboot).  The dump judge.py reads is
the source's own.  No Test2 cell: its lines are `# t2-only: espfmt`
blocks.  It needs the image pinned on the host (`t2-host tool img pin
PLAT`, as ImgTest2 leaves it) and the RAM disk, as `+img` does:

    cd ~/backotter-work && WEAR_TAG=ht1:RUN:GUEST-espfmt HT_PORT=2692 HT_VARIANT=espfmt \
      setsid -f ./cmp-run.sh --reserve D M \
        sudo -E testvm/holttest1d/ht1.sh GUEST RUN >/bkoscratch/holttest1d/RUN-GUEST-espfmt.log 2>&1 </dev/null

## bko-rescue on the serial console: HT_VARIANT=rescue

`HT_VARIANT=rescue` (docs/design/rescue-tui.md, RT14; built 2026-12-19 on
the branch `bko-rescue`) is an `+img` run, in `RUN/GUEST-rescue`
(`GUEST-rescue-full` with `HT_RESCUE_UI=full`), whose rebuild is
bko-rescue's, answered over the image's serial console as a person would,
instead of `bko-holt load`'s stages over SSH.  Source, backup and verify
are as ever (fsmeta, the boot, health, judge.py's dumps).  The rebuild:

- `config-part.py` writes the source's `system.json` (its dump as the
  layout, the backup's hostname and repository ID, the repository where
  the image sees it, a typed password) onto the image's BACKOTTER partition
  in the run's overlay, before the image boots: only the 64 KiB chunks it
  changed go into the overlay (`qemu-io write -s`), read back after; the
  pinned image is never written.
- This copy's launcher replaces the image's over SSH (RT13's launchers are
  newer than any image so far): on Linux the serial getty is restarted
  into it (the run's sshd first moved into a scope of its own, or the
  restart would take it); on FreeBSD, NetBSD, OpenBSD and DragonFly the
  root is remounted read-write and the image reboots into it, and
  img-boot.py starts sshd again from its menu; Haiku's (its
  `stick/haiku/console` and `on-serial.py`) the same, its BFS root being
  writable already; on illumos, whose root is the boot archive in RAM, the
  run's sshd is started again in a contract of its own (`ctrun`, from
  img-boot.py's own sshd line) and the serial console's SMF instance
  (`backotter/console:serial`) is restarted into it from the shell
  img-boot.py left (an image without `ctrun`: that shell execs the
  launcher as `on-tty` starts it).  `logs/rescue-image.txt` has the
  image's bko-rescue version and each file's sha256, read back over SSH
  and hashed on the host (the illumos image has no sha256 tool).
- `rescue-drive.py` connects to img-boot.py's relay (`IMG_BOOT_RELAY`, a
  Unix socket in R), reads `bko-rescue --profile` in bko-rescue's own
  shell, and answers: the machine, the password, the newest backup, each
  old disk onto its target, Review's confirmations, Restore, Done.  Plain
  mode (`TERM=dumb`'s numbered questions), or `HT_RESCUE_UI=full`, where
  every byte after the first screen goes through `testvm/rescue/screen.py`
  (a sequence outside the console's profile is a FAIL) and the Done box
  must draw whole.  `logs/rescue/` has the transcript, the profile and
  `result.json`.
- Then `load --only status` must say partition, format and close done and
  nothing next (on the BSDs format's datasets of a pool close exported, which
  status can't see, are a note), and the decoy must keep its filesystem.

`rescue-again.sh NEW OLD TREE:VARIANT...` (by hand, on a host, from a copy of
the tree) runs the full screen on fedora44 through a "Start again" that fails
at close and its "Try again": the first restore's bko-holt is killed with a
btrfs top level mounted (A in format, B in boot; C is B with a load by hand
before Try again), and a process in that mount keeps close from unmounting it.
load.log's runs after Try again must be close, partition with `--erase`, then
`--through close` (in C once the Disks screen has asked again); the usual
verify follows.  A bko-rescue from before c526b518a goes on with the old
restore: in B it runs boot and close and says "restored"; in A it runs format,
which bko-holt refuses (`remake_after_restore`).  `rescue-again.py`, which takes
rescue-drive.py's place in that copy, says how.  No cell, no ledger row.

No refusals, dry run or stage-by-stage load: bko-rescue's one `load
--through close` is the rebuild.  Plain mode is HoltTest2's cell
`GUEST+rescue` (docs/design/rescue-tui.md, "The +rescue cells") and writes
its ledger row, a run by hand too; full mode is no cell and writes none.  Its
lines are `# t2-only: rescue` blocks, which key those cells alone.  Not built yet,
and refused at the start (exit 2), never run with a setting dropped:
GELI or softraid sources, UEFI sources (bko-rescue's load
writes NVRAM, and verify boots on a fresh one), arm64 guests (the getty
restart is ttyS0's), and `HT_FIT`, `HT_REFORMAT`, `HT_POOLS` (so
`truenas25-mirror`, unless `HT_POOLS` is set, empty), `HT_THROUGH`,
`HT_RESUME` and `HT_QUICK`, which bko-rescue's one load doesn't take.  On
the BSDs it stopped at the disk chooser: bko-holt's plan refused every disk
when the repository is on a mount other than `/` (docs/design/rescue-tui.md,
"What RT14 built"), fixed in bko-holt (`holds()`: an empty device number
matches nothing); with that bko-holt and this branch's bko-rescue put on
the image (`HT_RESCUE_HOLT`, `HT_RESCUE_BIN`) freebsd15, openbsd8, netbsd11
and dragonfly6 pass, plain and full (2026-12-20), and omnios60 too, the
same day.  Haiku publishes a new table's partitions only at boot: there
bko-holt stops after partition (exit 6) and bko-rescue shows Restart to go
on; the driver presses Restart (its exit 3), ht1-bsd.sh waits for the
restart, readies the disks and the repository again (status and bko-holt's
partition records in `logs/rescue-status-restarted.txt`), and runs the
driver again with `--resume`, which requires Resume's Go on and goes on to
Done (the first pass in `logs/rescue-1/`, `logs/rescue-drive-1.log`;
docs/design/rescue-tui.md, "Haiku: the restart after partitioning").
A restart asked for anywhere else is a FAIL.  The driver's `--backup-disk`
(the repository's disk, by name; not on illumos, whose rows show models)
requires bko-rescue to say it "holds the backup being restored" and fails
a chooser that offers it.  `logs/rescue-plan.txt` has the image's df and
bko-holt's plan without `--map`, as Disks asks it.  On illumos every
virtio disk is a "Virtio Block Device" with no serial in bko-holt's plan,
so the decoy is made 2 GiB bigger there and the driver picks a target its
chooser doesn't name by its size (`--target-size`, given there alone: on
the other systems the decoy is the target's size, so a size could pick it;
the chooser is read once its redraw has ended).  The driver puts
each `--map` pair onto the old disk whose row names its source (a disk shown
by its model goes by position), and stops when the rows aren't one a pair.
A decoy whose label blkid can't find (exit 2) is a FAIL; only no answer
over ssh is a HARNESS.  A run whose bko-rescue doesn't reach Done skips
verify.  The ok line names the bko-rescue it drove (its version, which has
no commit, its sha256's head, the pin's or `HT_RESCUE_BIN`'s): a PASS
without `HT_RESCUE_BIN` tests the pin's bko-rescue, not this copy's.  Every
file put on the image (launcher, bko-rescue, bko-store) is checked by its
sha256 before it is renamed into place.  On FreeBSD and NetBSD the harness
loads the zfs module before bko-rescue when the image hasn't (bko-holt's
plan loads it, a source without ZFS too, and its version line would land on
the screen): the ok line carries that as a known finding.  A run whose
phases didn't all run (a shell error in one ends the phase loop) is a
harness FAIL, not a PASS.
`HT_RESCUE_BIN=FILE` puts FILE on the image as its bko-rescue, for one newer
than the pin's (ht1.sh with this copy's bko-store beside it; ht1-bsd.sh onto
the root with the launcher, before the reboot or the console's restart).
`HT_RESCUE_HOLT=FILE` puts FILE there as the image's bko-holt too, the one
bko-rescue's plan and load run, and the source's and verify's dumps are
FILE's (the backup keeps the pin's rustic-bko):
build both natively with `build-holt.sh` (`HOLT_CRATE=rescue` for
bko-rescue) into a directory of the run's own.  In a Test2 run (`T2_CELLS`)
the two are always given, what the next image will carry unless set:
rescue-bin's `PLAT/bko-rescue`, refused (exit 2) where the host hasn't it, and
the run's own bko-holt (`HT_HOLT_BIN`'s).  `HT_RESCUE_REST=1` (ht1.sh only;
bko-backup.md, BB12) puts the repository behind a rest-server of the run's own
that wants a login (`restic-rest-server` on the host's loopback, 10.0.2.2 from
the image; a password made for the run): system.json has the address with the
user's name only, and the driver types a wrong password at bko-rescue's "Log in to",
presses Log in again, and types the right one.  At Done the password may be
nowhere (bko-rescue's session file with it, `repo-url`, is wiped before the
boot stage's programs run; one left is a FAIL): the image, its config
partition (raw), its journal, the command lines sampled during the restore
and the run's logs are searched for it, and the server's log must have the
refusal and the data read.  It is no cell's run, and writes no Test2 ledger
row.  The variant needs the pin and the RAM disk, as `+img` does, and mtools
and qemu-io on the host:

    cd ~/backotter-work && WEAR_TAG=ht1:RUN:GUEST HT_PORT=2697 HT_VARIANT=rescue [HT_RESCUE_UI=full] \
      setsid -f ./cmp-run.sh --reserve 6 5 \
        sudo -E testvm/holttest1d/ht1.sh GUEST RUN >/bkoscratch/holttest1d/RUN-GUEST-rescue.log 2>&1 </dev/null

## Where a run works, and what it keeps

All three drivers write the same way, through `ht1-lib.sh`:

- **R, where the run works.** Under a reservation of the RAM disk of at
  least 1 GiB (`cmp-run.sh --reserve D M`, the ledger row of one of the
  driver's ancestors), R is `/mnt/bko-ram/holttest1d/RUN/GUEST/`, and
  TMPDIR is `R/tmp/`: QEMU's `-snapshot` overlays and vm-mount's COW files
  are counted with the run and go with it.  Without a reservation the run
  works on /bkoscratch (R is K) and its report says so in a `note:` line.
  `HT_RAM=1` refuses to start without one; `HT_RAM=0` works on /bkoscratch
  whatever is reserved.
- **K, where the run ends up**, is `/bkoscratch/holttest1d/RUN/GUEST/`
  (`GUEST-VARIANT` for a variant).  At its end, still inside its
  reservation, the run stops its VMs, mounts and loop devices, kills
  whatever else holds a file in R (a shell `cd`'d into it, a `tail -f` of
  its report: watch the caller's log, or K, instead), is copied to K and is
  removed from RAM, so nothing of it outlives the reservation.  The
  caller's log says `moving R to K (N GiB)` as the copy starts and `the
  run is in K` once it is there.  If the copy fails (a full /bkoscratch),
  only the records reach K, kept.txt says what was lost, and R is deleted
  all the same.  An earlier attempt of
  the same RUN and guest becomes `K.1`, `K.2`, … in order, so K is always
  the latest (on /bkoscratch, a run from `source` renames it as it starts;
  a rerun from a later phase goes on in K); files a rerun left as they were
  are hard links to the attempt before.  Analyses that glob `RUN/*/` should
  skip the `*.N` ones.
- **The run's own processes** are the ones it started: their environment
  holds its TMPDIR (`R/tmp`, which vm-run and vm-mount keep, and the QEMU
  and qemu-nbd they start inherit), or, for a QEMU, it forwards the run's
  port (`HT_PORT`; for ht1-debug.sh's run HT_PORT + 1 too, its build
  guest's).  Only those, with a file in R, are the run's VMs: the ones it
  powers off and kills between phases, at an overrun and at its end, the
  ones a queue's abort and heat pause signal, and the qemu-nbd whose
  vm-mount it takes down.  On /bkoscratch, where R is K, that is all it
  takes down, with the mounts its driver made: a VM, `vm-mount`, mount,
  loop device or shell that someone else started on K's files (a `vm-run
  --snapshot` of the last attempt's `dst-0.qcow2`, say, whose command line
  still names K after a run from `source` renames that attempt K.N) is
  never signalled, unmounted or detached, and nothing is killed for
  holding K.  A VM that an earlier attempt left up on K's files (the
  rescuer of an `HT_KEEP=1`, a dead driver's) has K's TMPDIR too: a rerun
  from a later phase, which goes on in K, takes it for its own (a rebuild
  stops a kept rescuer first), and a run from `source` refuses until it is
  stopped.  In RAM, R is the run's alone: at its end, once its own are
  down, whatever still holds R is killed too, but for the qemu-nbd of a
  `vm-mount` someone else made of R's files (`sudo vm-mount --ro
  R/src-0.qcow2 /mnt/look`), which serves a mounted disk: with it killed,
  a pool on that disk would suspend, and everything touching ZFS on the
  host with it.  That vm-mount stays up, the caller's log says `R is
  still held: vm-mount:/mnt/look (qemu-nbd P): …`, and the files of R it
  has open stay in the RAM disk, unreserved, until its `vm-umount`.
- **What it keeps.** A pass that ran verify keeps only its records, and so
  do an overrun and a run that died (both below).  Anything else keeps
  everything: a FAIL, a pass without verify (`source backup`, say), and a
  run that ended early or by a signal, whose report then ends with a FAIL
  line that says where (`FAIL the run ended in its rebuild phase (exit 1)
  before its RESULT line: …`, `… was ended by SIGTERM …`, `FAIL harness: …:
  the run was stopped …`; the driver's stderr, the job's log, has bash's
  own reason) and `RESULT: FAIL (…; ended … before its RESULT, exit N)`,
  that FAIL counted.  A run that comes to its end without every phase it
  was asked for is a FAIL too: an arithmetic or expansion error in a phase
  (a `$((…))` over a command's empty answer) ends bash's whole loop over
  the phases, and the driver goes on after it with no FAIL said, which was
  a PASS until 2026-12-23.  `ht_phase_end` counts the phases that end, and
  `ht_summary` says the harness's failure (`FAIL the run ended after 2 of
  its 4 phases (…), with no FAIL said: a shell error in the rebuild phase
  (the run's log)`, exit 1).  `logs/kept.txt` says which:
  `pass:`, `overrun:`, `swept:` or `lost: records only …`, or `fail:
  everything kept …`.

  | Driver | Records kept | Deleted | Compressed (zstd, `.zst`) |
  |---|---|---|---|
  | `ht1.sh` | `report.txt`, `logs/`, `dumps/src.json`, `dumps/dst.json` | `share/` (repository, password, binaries, debs, layout.json, passphrase), `src-*.qcow2`, `dst-*.qcow2`, `decoy.qcow2`, `rescuer.qcow2`, `rustic-bko`, `tmp/` | `src-meta.json`, `dst-meta.json` |
  | `ht1-bsd.sh` | `report.txt`, `logs/`, `dumps/src.json`, `dumps/restored.json` | `src-*.qcow2`, `dst-*.qcow2`, `rescuer.qcow2` (with the repository), `rescuer-try.qcow2`, `decoy.qcow2`, `prep-boot.qcow2`, `rustic-bko`, `repo-password`, `tmp/` | `src.listing`, `dst.listing` (Haiku and illumos) |
  | `ht1-offline.sh` | `report.txt`, `logs/`, `dumps/src.json`, `dumps/dst.json`, `check-*/` (the screenshot, vm-run-options) | `share/`, `src-0.qcow2`, `dst-0.qcow2`, `decoy.qcow2`, `rescuer*.qcow2`, `boot-*.qcow2`, `console-*.sock`, `tmp-*`, `check-*/sculpt-check.qcow2`, `rustic-bko`, `tmp/` | `src-meta.json`, `dst-meta.json` |

  That is about 0.3 GiB for a whole HoltTest1All.  `judge.py` reads the
  `.zst` files as they are, for a re-judge.  Since 2026-11-30 (BackShot2
  RAM cut A) `ht1.sh` and `ht1-offline.sh` write the fsmeta records
  compressed from the start (`fsmeta.py record ... src-meta.json.zst`,
  zstd -3 streamed as it is encoded; `ht_meta`/`ht_meta_new` in
  ht1-lib.sh), so a run holds 1/10 to 1/25 of their bytes in the RAM disk
  too (microos 176 MB -> 16 MB, kinoite44 2.10 GB -> 0.10 GB); a
  pass keeps them as they are, and kept.txt names them as before.
  `fsmeta.py compare`, `judge.py` and BackShot2's preparations take either
  form (by the file's magic), so an older K's plain records still re-judge
  and seed a rerun.  load's plans stay in logs/
  (`rebuild-refuse-*.out`, `rebuild-dry-partition.out`), and the plan with
  the real mapping can be made again offline from `dumps/src.json`.
- **The overrun stop.** In RAM the run's use is checked against its
  reservation every 5 s.  When it is over by more than 1 GiB or 10 %,
  whichever is more, or over it at all while /mnt/bko-ram has under 1 GiB
  free, or the reservation has ended (its ledger row's holder is gone,
  twice in a row, so cmp-run.sh hands the room out again), the run is
  stopped: its own QEMU is killed, the driver and what it runs get TERM (a
  vm-mount or vm-umount at work finishes first), and the report ends
  `RESULT: FAIL (…; harness: over its reservation: …)` (or `the RAM disk
  has under 1 GiB free (…), the run over its reservation …`, or `its
  reservation ended`).  That is the harness's stop, not a check, and the
  run keeps its records only: for its size, reserve more (or raise the
  guest's row in `ram-sizes.tsv`) and run it again.
- **The no-progress watchdog.** In RAM or on /bkoscratch, every 60 s the
  run looks for progress in the stage it is in (the phase, within
  rebuild the load stage, `load restore`, ..., or ht1-bsd.sh's `prep` of a
  one-time rescuer): a new stage, a file in R
  new, gone or of another size or mtime (its logs and serial consoles,
  the disks its QEMU writes, the repository, dumps; in `prep`, the
  rescuer's `.part` on /bkoscratch too, which DragonFly's silent `cpdup`
  writes), a deleted file in R a
  QEMU of the run holds open (a `-snapshot` overlay), or 10 s of CPU used
  by the driver and what it runs (a QEMU's not).  The rescuer's own disks
  (`rescuer.qcow2`, `rescuer-try.qcow2`, ht1-bsd.sh's `+img` overlay
  `img.qcow2`) count in the backup phase only,
  where ht1-bsd.sh writes the repository: elsewhere an idle Debian rescuer
  writes its journal, btrfs commits and timers' work there every minute or
  two.  A stage with none of these for 30 minutes (45 for `load restore`
  and `load oneshot`) is stopped as the overrun stop does, and the report
  ends `FAIL stage load restore made no progress for 45 min (nothing
  changed since T: …; the last progress: …; logs/stalled.txt): the run
  was stopped in its rebuild phase` and `RESULT: FAIL (…; stage load
  restore made no progress for 45 min; stopped before its RESULT, exit
  1)`.  It is a FAIL, not the harness's stop: everything is kept, exit 1,
  and Test2's row is a FAIL (need `stage:restore` for a load stage).
  `logs/stalled.txt` holds the reason and `ps` of the driver's processes
  and its QEMU at the stop: what it was waiting on.  The limits come from
  every PASS since 2026-11-01 on the six hosts (1212 HoltTest runs, 5200
  BackShot2 cases, 2026-11-21): the longest gap between two changes of a
  run's kept files was 912 s, in a garuda load restore (chopin), 734 s in
  a backup (dragonfly6, cinqcent), 467 s in verify and 223 s in source;
  slow FAILs that weren't hung reached 624 s (truenas25's source).  A guest
  that keeps writing to its console or disk while hung counts as working,
  so such a hang is stopped late or not at all.  The other way, a stage
  that works quietly in a guest, only reading (a rescuer's verify or a
  read-data check that prints nothing until it ends), shows none of these
  either and is stopped after 30 minutes of that, hung or not: the limits
  are 2 to 3 times the longest such quiet seen in a PASS.  ht1-bsd.sh's
  wait for the lock of a one-time rescuer another run is making (stage
  `wait prep lock`) is never stopped: `flock -w 7200` bounds it, and the
  run making it has its own watchdog.
  `HT_STALL_MIN=N` sets N minutes for every stage, `HT_STALL_MIN=0` turns
  the watchdog off (both in the manifest's env lines; ht1-queue.sh passes
  it on to its jobs); a run with it set is a by-hand run, whose Test2 row
  never counts.  `HT_STALL_SEC`,
  `HT_STALL_TICK` and `HT_STALL_CPU` are ht1-lib-test.sh's (refused with
  the default `HT_WORK`; their rows never count either).  Before it, a hang waited out the stage's
  `timeout` (3600 s for a load stage, 7200 s in ht1-bsd.sh) and then the
  cell's: an omnios58+img restore sat 2 h in a hung `diskinfo` (cinqcent,
  2026-11-21).
- **A full RAM disk** doesn't stop a run within its reservation: the
  room is others' (cmp-run.sh admits reservations up to the disk's size
  less 1 GiB, and a run may pass its own by the margin above before it is
  stopped).  The run goes on, and its report says `note: the RAM disk had
  under 1 GiB free; this run was within its reservation`.  Should the disk
  then fill up, the run's ENOSPC is an ordinary FAIL, which keeps
  everything.
- **A run that died** (SIGKILL, out of memory) leaves R in RAM, unreserved
  (a host crash takes the RAM disk with it).
  `cd ~/backotter-work && sudo testvm/holttest1d/ht1-lib.sh --sweep` moves
  the records of every such run to K (`swept: records only (the run died;
  pid P)`) and deletes the rest of it; ht1-queue.sh runs it at its start
  and on every loop.  A new run of the same RUN and guest from `source`
  sweeps that R first (its note: line says so), so the dead attempt's
  records become the K.N before it; a rerun from a later phase goes on with
  the dead run's state, as with a failure's.
  It sweeps `HT_WORK` only, paired with its `HT_RECORDS`: the defaults, or
  a test's `/mnt/bko-ram/NAME` and `/bkoscratch/NAME`.
  It takes only a run ht1-lib.sh made (R has `.ht/`) whose lock is free,
  so it leaves alone a run that is still alive, one of an older ht1.sh (no
  `.ht/`: ht1-queue.sh logs it as a leftover), one left on purpose
  (`HT_CLEAN=0`, `HT_KEEP=1`) while its reservation lasts, and
  ht1-debug.sh's `debug/` and `debug-state/`.
- **A rerun from a later phase** (`rebuild verify` after a fix) on a
  failure's state copies it back from K into RAM, all but what the rerun
  makes again and the disks only a rebuild uses (the rescuer's, the
  decoy), and says so (`note: this run's state came from the attempt
  before it (K until this run moves in, then K.N)`).  ht1.sh's copy keeps
  the source's disks and the repository, so the attempt it leaves in K can
  be rerun again, from the same phase or an earlier one.  ht1-bsd.sh's and
  ht1-offline.sh's leave the source's disks out (ht1-offline.sh's verify
  the repository too): their attempt reruns from the same phase or a later
  one, else from `source`.  On a record that kept its records only (a
  pass, an overrun, a swept or lost run) it refuses: run from `source`.
- **Refusals** happen before any phase, exit 2 and leave nothing behind:
  an unknown phase; a RUN or guest name that isn't plain
  (`[A-Za-z0-9._-]`), and the RUNs `debug` (unless from ht1-debug.sh) and
  `debug-state`; `HT_RAM` other than 0, 1 or unset; in RAM, no
  `/mnt/bko-ram`, no reservation (`HT_RAM=1`), or `HT_CLEAN=0` or
  `HT_KEEP=1` without `HT_RESERVE_PID`; the same RUN and guest running on
  the host already (its lock held, or R or K in use by a live run); an
  `HT_PORT` that isn't a port, or one with a listener or another run's
  QEMU forwarding it (a rescuer the run's own `HT_KEEP` left up is its
  own); on /bkoscratch, a run from `source` while a VM of an earlier
  attempt is up on K's files; a rustic-bko that is missing (from its
  set, or `HT_RUSTIC`'s file), not in the set's `SHA256SUMS`, or doesn't
  match it; a rerun on a
  records-only record; `HT_LIMIT_KIB` or `HT_FREE_KIB` (ht1-lib-test.sh's
  stand-ins for the limit and the RAM disk's free space), or
  `HT_STALL_SEC`, `HT_STALL_TICK` or `HT_STALL_CPU`, without a test's
  own `HT_WORK`; an `HT_STALL_MIN` that isn't whole minutes (these numbers
  without a leading zero: bash reads `08` as octal); and
  the drivers' own (a bad `HT_VARIANT`, `degraded` on one disk, redox
  without its tools).  A dead run's R that a refused run had taken stays
  as it was, for the sweep.
- **`HT_CLEAN=0`** leaves R exactly as the run ends: nothing deleted,
  compressed or moved, and no peaks row.  In RAM it needs `HT_RESERVE_PID`,
  the ledger PID of a reservation that outlives the run (ht1-debug.sh's),
  and so does `HT_KEEP=1`.

- **Test2's ledger row.** At its very end, once K is in place (and for a
  refusal after the run began, a rustic-bko that doesn't match its set,
  say), `ht_end` runs the copy's own `testvm/test2/t2-host row holt` (as
  `T2_WORK=W timeout -k 5 30 python3 -B T/test2/t2-host row holt --k K ...`),
  which reads K's records (report.txt, `logs/manifest.txt`, `phases.tsv`,
  `kept.txt`) and this host's facts and appends one row to
  `T2_HOST_ROOT/ledger/HOST.jsonl` (default `/bkoscratch/test2`): the
  cell (`holt:GUEST[+VARIANT]`), its verdict (PASS, FAIL, HARNESS for a
  refusal, an overrun, no RESULT line or a `RESULT: PASS` whose report and
  phases.tsv don't show every phase asked for begun and ended, LOST for a
  run ended by a signal or whose records couldn't be copied), the
  per-check needs, the inputs it was keyed on, the tree's commit (a copy's
  `T2-COPY.json`, else the synced tree's `.backotter-commit`) and the wear
  tag.  It is best effort:
  at most 35 s, nothing written into R or K, and one `note:` line in the
  caller's log, `note: Test2 ledger row ID` or why there is none (no
  `t2-host` in that testvm/, its exit, or `took over 30 s`); the exit code,
  what is kept and the move are the same with it or without it.  A run
  that `HT_CLEAN=0` leaves in place, ht1-debug.sh's (RUN `debug`), a
  refusal before the run began and a run that died (swept) get no row
  here; HoltTest2 writes those itself, from its queue's done rows.  Under
  HoltTest2's queue (`T2_CELLS`, `T2_RUN`) the row carries the plan's rule
  and key and counts as a PASS only when the key it measures is the
  plan's; a HoltTest1 run's row says rule `test1`, and its origin (the
  writer's idempotency id) adds the run's start, so a rerun of the same RUN
  and guest by hand is a row of its own.  A row never counts when the run
  had a debugging or test setting (`HT_QUICK`, `HT_THROUGH`, `HT_KEEP`,
  `HT_FAIL_AT`, `HT_RESCUER`, `HT_RESCUER_IMG`, `HT_LIMIT_KIB`,
  `HT_FREE_KIB`, `HT_BE_MODE`), ran fewer than the four phases (or its report doesn't
  say which), was seeded from K, used an `HT_HOLT_BIN` whose `SHA256SUMS`
  doesn't vouch for its bko-holt, or when an input changed while it ran (a
  file its manifest hashed, its guest's image, the tree's commit).  A run
  stopped over its reservation only after its RESULT line keeps that
  verdict, with a note.
- **The self-test**, `ht1-lib-test.sh` (as root under `cmp-run.sh
  --reserve 1 1`), runs the lib's cases with fake phases in
  `/mnt/bko-ram/NAME` and `/bkoscratch/NAME` (`HT1_TEST_NAME`, default
  `ht1-lib-test`; another refuses a NAME whose directories hold anything),
  its ledger rows in its own fixtures, never the default ledger.  Its last
  case needs no RAM disk: that the `HT_VARIANT` names in the drivers, in
  `ht1-queue.sh`'s line pattern and in `ram-size.sh` are one list, and that
  a name none of them has stops a run before it makes anything.
- **judge.py's own self-test**, `judge-test.py` (`python3 -I
  judge-test.py`, or `python3 -m unittest discover`), over hand-made dumps:
  the `--fit` mode's cases, where a wrong partition, a wrong amount, a
  changed UUID or a fit that didn't happen must all fail.
- **Where they run.** `t2 self-test`, so gate:selftest, runs
  `judge-test.py`, and every other `*-test.sh` and `*-test.py` here as a
  test each (`testvm/test2/tests/test_ht1_programs.py`): the `cmp-*` rigs',
  `fault-prep-test.sh`, `ht1-bsd-test.sh`, `ht1-json-test.py` and, on a
  Linux controller only (it reads `/proc`), `ht1-snap-test.sh` without an
  IMAGE.  That file runs three programs from outside this directory too
  (`compare/rt-decoder-test.sh`, `go-netbsd-fix-test.sh` and
  `rolog/make-dirty-test.sh`).  By hand
  still: `ht1-lib-test.sh` on a host, after a change of `ht1-lib.sh`,
  `ht1.sh`, `ht1-queue.sh` or `ram-size.sh`, and `ht1-snap-test.sh IMAGE`.

Each run also records, in `logs/`:

- `manifest.txt`: the host, kernel and QEMU; the mode, R, K and the
  reservation; every `HT_` variable; the commit of the testvm/ copy it ran
  from (a private copy's `COMMIT`, else the `.backotter-commit` that
  `sync-hosts.sh` writes); the sha256 of bko-holt (and, for
  ht1.sh, of the run's copy of it in the share), rustic-bko, the driver,
  ht1-lib.sh, judge.py, fsmeta.py, vm-run, vm-mount and the debs and
  bcachefs; the rescuer image and the guest's disks (size, mtime, inode,
  and the rescuer's `.sha256`); for `HT_VARIANT=rescue`, also the sha256
  of rescue-drive.py, config-part.py, img-boot.py, drive.py, screen.py and
  the launchers the run puts on the image.  The report's `binaries:` line has
  bko-holt's and rustic-bko's sums, and where rustic-bko came from.
  ht1.sh's report also has a `note:` line naming any setting for debugging
  or tests that is set (`HT_QUICK`, `HT_THROUGH`, `HT_KEEP`, `HT_FAIL_AT`,
  `HT_RESCUER`, `HT_RESCUER_IMG`), since `sudo -E` passes the caller's on.
- `phases.tsv`: a row per phase per invocation, with its start, seconds,
  peak RAM-disk use (R's blocks and QEMU's unlinked overlays in R, sampled
  every 5 s and at the phase's end), the job's peak anonymous memory, the
  reservation, the mode and the FAILs so far.  The report's `RAM disk:`
  line has the run's peak against its reservation.

`/bkoscratch/holttest1d/peaks.tsv`, one per host, gets a row per run that
ends with `HT_CLEAN=1`: the run, guest, phases, whether its state came from
K, exit, result, mode, reservation and peaks.  `ram-size.sh
GUEST[+VARIANT]...` prints `GUEST D M FROM` for `--reserve D M`.  Its D
counts only the guest's whole passes there (all four phases, not from K):
with two or more, D is 1.10 × the largest peak of the last three, plus
0.25 GiB, rounded up; with fewer, it is never below the guest's row in
`ram-sizes.tsv` (r3all's sizes; the BSD rows are estimates), and a guest
without a row gets a default.  A variant without a row of its own has its
guest's, and `+nearfull` 4 GiB on top, for the free space that variant
writes away in the source overlay.  A run stopped over its RAM-disk
reservation voids the passes before it: until two passes follow, D is at least
1.10 × its peak plus 0.25 GiB (and never below the row).  A row's optional
`peaks_since` column drops the runs that ended before it, on every host, when
the harness changed what a guest writes (`oi2610`, `oi2610-bios`: FO3's
full-copy boot environments, 2026-12-03).  M comes from the same passes: 1.10 × their
largest anonymous memory plus 0.25 GiB, rounded up to a tenth, at least 3.5
(about 3.6 for most guests: the rescuer's 3 GiB VM is most of it; until
2026-11-24 it was rounded up to a whole GiB, at least 4), and 4 without them.
Its header has the details.

## Queues: ht1-queue.sh

`ht1-queue.sh RUN BASEPORT MAXJOBS [QHOST]`, run as `m` on each test host,
runs ht1.sh on the guests in QHOST's
`/bkoscratch/holttest1d/queue/RUN/todo` (default: this host's), at most
MAXJOBS at once on this host, each under its own reservation:

    cd ~/backotter-work && mkdir -p /bkoscratch/holttest1d/queue/r4all &&     # Chopin, first: the todo
      testvm/holttest1d/ht1-queue.sh --order GUEST... >/bkoscratch/holttest1d/queue/r4all/todo
    cd ~/backotter-work && setsid -f testvm/holttest1d/ht1-queue.sh r4all 2600 3 \
      </dev/null >/bkoscratch/holttest1d/r4all-runner-chopin.out 2>&1                # Chopin
    cd ~/backotter-work && setsid -f testvm/holttest1d/ht1-queue.sh r4all 2600 3 chopin.local \
      </dev/null >/bkoscratch/holttest1d/r4all-runner-cinqcent.out 2>&1              # Cinqcent

Any other host of testvm/hosts.json runs a runner the same way, with the
queue host's name (`chopin.local` here) as QHOST; it takes only the lines it
can run ("What a host can't run", below).

`ht1-farm.sh` does all of that in one command, from the checkout on the Mac
(after `testvm/sync-hosts.sh`), over every default host of the table:

    testvm/holttest1d/ht1-farm.sh r4all GUEST[+VARIANT][=D][%M] ...
    testvm/holttest1d/ht1-farm.sh --dry-run r4all GUEST...   # print, write nothing
    testvm/holttest1d/ht1-farm.sh r4all --hosts cage,copland,chopin GUEST...   # cage holds the todo
    testvm/holttest1d/ht1-farm.sh r4all --queue-host cinqcent GUEST...

It writes the todo on the queue host (`--order`, biggest first) and
starts a runner on each host, with that host's `holt_jobs` as MAXJOBS and its
`holt_disk_mode` as `DISK_OVER` (the host table's limits), leaving a guest
pinned in `classes.json` (`holt.pins`, empty since 2026-11-26) to its own host (`ONLY_ELSEWHERE`);
then it prints how to watch and stop them. `--hosts a,b` names other hosts of
the table, in its order: the first is the queue host. `--queue-host H`, one
of the hosts run on (else it refuses), is the queue host instead; without
either it is the table's first default host. Before anything starts, each
host says the bko-holt its runner's jobs would use (`ht1-queue.sh --holt`:
sha256 and path, Linux's), and a host that can't (holt-bin's `SHA256SUMS`
doesn't vouch for it, say) is left out, as one that doesn't answer is; the
queue host ends the run. It refuses a RUN whose todo, `stop` or `abort` is
already there, since a todo written again would rerun the lines a runner
has taken. Which host has room for a run of your own: `testvm/pick-host`
(testvm/HOSTS.md).

A runner started before its todo exists finds nothing to do and ends
(`queue done`).  One that refuses to start (exit 2: an `HT_` setting, run
as root, no RAM disk) says why in its `.out` file only: its log,
`queue/RUN/runner-HOST.log`, begins once it runs.

- **todo** has a line per guest, `GUEST[+VARIANT][=D][%M]` (`#` starts a
  comment): `+bigger`, `+oneshot`, `+degraded`, `+img`, `+json`, `+smaller`,
  `+fitbigger`, `+nearfull` or `+refuse` is `HT_VARIANT`, and `=D`
  and `%M` override ram-size.sh's sizes.  `ht1-queue.sh --order GUEST...`
  prints guests biggest first, for writing it.  Lines are taken from the
  top; a line that doesn't parse goes to `todo.bad`, and each line taken to
  `todo.taken`, with the host that took it.  A line waits while the same
  guest (a variant of it included) runs on the host: both would mount at
  `/mnt/ht1-src-GUEST` and `/mnt/ht1-dst-GUEST`, and vm-mount refuses the
  second (its own LV names make LVM's no matter, but for a thin, cache,
  RAID or snapshot group, which LVM still activates under its names).
- **Reservations.** Each job runs under `cmp-run.sh --reserve D M`, with
  `HT_RAM=1`, so a job waits for its room rather than run on disk, and only
  one job of ours waits in the ledger's line at a time; one that has waited
  30 minutes gets a warning in the runner's log, every 30 minutes, but
  keeps its place (mode `overflow`, below, can move it to the SSD).  Guests whose D is `BIG_GIB` (13) or more run one at a
  time per host.  `HT_RAM=0` on the runner reserves nothing and works on
  /bkoscratch.  On a host whose `scratch_mode` is `overflow` (the six test
  hosts since 2026-11-23) a line takes a RAM slot when one is free and its D
  fits the RAM disk now, else an SSD slot (`cmp-run.sh --reserve-ssd D M`,
  on /bkoscratch), else it stays in the todo; the slots replace the big
  guests' turns there (testvm/HOSTS.md, "Slots").  A job that has waited
  `LINEWAIT_MIN` (30) minutes for the RAM disk there, and would get an SSD
  slot now, leaves the ledger's line and goes back on top of the todo, to be
  started on the SSD (no failure, no `done` row); `+img` and `+rescue` lines
  never do.
- **Ports.** The queue hands out 2600-2689 on every host (below each host's
  guest-slot range, testvm/HOSTS.md), and by-hand runs take 2690-2699;
  BASEPORT is always 2600 (the runner refuses another).  A
  job gets the first free port from BASEPORT on, held by a lock in
  `/tmp/bko-ht1-ports/` for its life; a port another program listens on,
  or a QEMU forwards, is skipped.
- **Binaries and settings.** `HT_HOLT`, `HT_HOLT_BIN`, `HT_BKO_BIN`, `HT_ROUND`,
  `HT_RUSTIC` and `HT_RAM` reach every job, and so do `HT_WORK` and
  `HT_RECORDS` (tests only: `/mnt/bko-ram/NAME` and `/bkoscratch/NAME`,
  one NAME) and `HT_STALL_MIN` (the watchdog's limit; the jobs' Test2 rows
  then don't count); the runner logs them at its start.  It refuses to start while
  any other `HT_` variable is set, a debugging or test setting that would
  change every job's run (`HT_QUICK`, `HT_THROUGH`, `HT_KEEP`, `HT_CLEAN`,
  `HT_PORT`, `HT_LIMIT_KIB` and the like).  Without `HT_HOLT` or
  `HT_HOLT_BIN` the jobs take holt-bin's bko-holt (ht1.sh's default), and
  the runner refuses to start unless holt-bin's `SHA256SUMS` vouches for
  its `linux/bko-holt`; it says that bko-holt's sha256 and path at its
  start (stdout, and the log's `binaries:` line).  If rustic-bko's set
  changes during the run (or `HT_HOLT_BIN`'s `SHA256SUMS`, when it has one,
  or holt-bin's), it starts nothing more and a job still waiting in line
  leaves it: restart the queue to go on.  HoltTest2's `T2_RUN`, `T2_CELLS` and `T2_HOST_ROOT`
  reach the jobs too (their ledger rows), and the runner's `env:` line
  shows them.  It starts nothing more either
  after 3 jobs in a row that failed within 60 s, or a line `ram-size.sh`
  can't size.
- **Done.** `queue/RUN/done` (on the runner's host) has a row per job: its
  host, guest, exit, D, M, port, and its seconds waiting and running.  The
  runner logs to `queue/RUN/runner-HOST.log`, each guest to
  `/bkoscratch/holttest1d/RUN-GUEST.log`.  A failure isn't rerun by
  itself.
- **HoltTest2's queues** are these (testvm/test2/t2lib/holt.py): RUN is
  the run id (`t2h-YYYYMMDDTHHMM-XXXX`), its rerun's `RUN-r2`; the todo is
  on the first host, the canaries first, then the guests whose golden plan
  changed, then the rest, each part biggest first; a runner on every host
  from the run's private copy, with `HT_HOLT_BIN` its build, `HT_RAM=1`,
  `ONLY_ELSEWHERE` from the plan's pins and UEFI rescuers, and its log in
  `T2_HOST_ROOT/runs/RUN/runner-RUN.out`.  A stop rule touches `stop` on
  every host of the run, or takes one system's lines out of the todo
  (`todo.stopped`;
  redox and sculpt2610 are systems of their own there).  Only a FAIL goes
  into `RUN-r2`: a refusal, a signal or a sweep says nothing of the guest,
  and no rerun starts after `stop`, `abort` or a stop rule.  A job whose
  hook left no row gets one from its K's records (`t2-host row holt`), or,
  with none there, a HARNESS or LOST one.
- **Stop and abort** (on the runner's host): `touch queue/RUN/stop` starts
  nothing more; `queue/RUN/abort` also ends the running jobs, with TERM,
  once, to each job's driver and what it started (a vm-mount or vm-umount
  at work finishes first), and to its own QEMU (on its port, or with its
  TMPDIR, read through `sudo -n`), so each keeps its state on
  /bkoscratch.  Both files stay until removed: remove them before starting
  that RUN's runner again, which would otherwise end at once.
  `queue/RUN/max-HOST` holds a new MAXJOBS for HOST.  Nothing starts at
  90 °C or more, or with less than `MINFREE_GB` (80) free on /bkoscratch;
  a runner with no job of its own waiting so (or on max 0, or no free port)
  still ends on an empty todo, or on one left for other hosts, as a pop's
  would (`queue done ... (seen while waiting: space)`), never taking a line
  (before 2026-11-27 it waited for ever: copland at 77-79 GB hung three
  HoltTest2 runs);
  above 95 °C the running jobs pause (SIGSTOP) until it's back under
  85 °C.  A runner that ends (TERM, INT, HUP) resumes the jobs it paused;
  one killed with -9 while they are paused leaves them stopped (state T in
  `ps`), holding their reservations: `sudo kill -CONT` each job's driver,
  everything under it, and its QEMU.
- **ONLY_ELSEWHERE** (guests, space-separated) are left in todo for the
  other host, and `redox` is too wherever `~/backotter-work/tools/redox` is
  missing (every host has it since 2026-11).  `openbsd8`, `dragonfly6` and
  the illumos sources each need a one-time rescuer prep
  (`rescuer/openbsd8-newduid.qcow2`, `dragonfly6-newfsid.qcow2`,
  `omnios60-reguid.qcow2`), which a host without it makes on its first run
  (dragonfly6's takes about an hour).  HoltTest2 keys their cells only on
  the hosts whose facts list the prep (plan.py `holt_prep`, img-speed.md
  F11, 2026-11-26: openbsd8's is on chopin, copland and cage, dragonfly6's
  was copied from cinqcent to every host), so its runner names them in the
  others' `ONLY_ELSEWHERE`; by hand, name them likewise or let each host
  make its own.
- **What a host can't run.**  Before each take the runner reads the todo
  again and leaves queued, for another host, every line this host can never
  run: one whose D or M is over its ceiling (`cmp-run.sh --ceiling`); one
  whose guest has no image here (`~/backotter-work/vms/GUEST/*.qcow2`; a
  small host's cache holds the published guests only); a guest of
  `NEEDS_ZFS` (default `classes.json` `holt.needs_host_zfs`: chimera-zfs,
  debian13-zfs, ubuntu24, ubuntu26-zfs, ubuntu26-zfsmirror), every variant,
  on a host without OpenZFS's `zpool`; a guest whose `vm-run-options`
  enroll a MOK (`--mok`: `anduinos2`, `solus49`), every variant, on a host
  without `sbverify` (sbsigntool), which the verify phase checks the
  restored GRUB's signature with (without it the check failed as if the
  signature were bad: choubox, 2026-11-23); a Linux line (not `+img`) without
  the rescuer or bin/'s f2fs-tools and jfsutils debs; a Redox or Sculpt
  line without the rescuer.  The runner logs that list when it changes,
  and its start line records the ceiling, zpool, rescuer, debs and
  sbverify.  These
  are the checks Test2's placement makes from the host's facts
  (testvm/HOSTS.md), but sbverify's, which only the runner makes.  A line
  taken that turns out so anyway (the todo changed, or cmp-run.sh refused
  its `--reserve` as one that can never fit here) goes back on top of the todo instead of running, and never counts
  toward the 3-quick-failures stop; such a refusal also keeps that line off
  this host for the rest of the run.  `ht1-queue.sh --putback Q LINE HOST`
  is that step by hand (the queue host's half): LINE goes back on top and
  its `todo.taken` row goes, unless a Test2 stop took the guest's lines out
  (`@STOPPED`).  The skip list the runner hands `--pop` holds
  `ONLY_ELSEWHERE`'s guests as bare names (every line of the guest) and
  these lines as `=LINE` (that line only; a missing image skips the whole
  guest).  `NEEDS_ZFS` (space-separated) replaces the class table's list.

## Debugging bko-holt: ht1-debug.sh

For a fix that takes many tries (a RAID, LVM or ZFS layout load gets
wrong), `ht1-debug.sh` runs HoltTest1's phases for one guest entirely in
the RAM disk (`/mnt/bko-ram/holttest1d/debug/GUEST`), makes the backup
once, and rebuilds from a fresh rescuer and blank targets on each try with
the bko-holt just built.  Run as m, from the testvm/ copy with your changes:

    ht1-debug.sh GUEST setup          # reserve room in cmp-run.sh's ledger; dump, back up
    ht1-debug.sh GUEST build SRC      # bko-holt from SRC (holt/)
    ht1-debug.sh GUEST again [STAGE]  # rebuild through STAGE, no safety checks; rescuer kept up
    ht1-debug.sh GUEST ssh [CMD]      # look inside that rescuer
    ht1-debug.sh GUEST verify         # HoltTest1's verify of the last full rebuild
    ht1-debug.sh GUEST done           # stop the VMs, free the room, delete the run

`full` is a rebuild with the safety checks, `status` where things stand,
with each phase's time and RAM-disk peak (`logs/phases.tsv`).  setup
reserves the run's room from `ram-size.sh` plus 2 GiB for the build (or
the GIB it is given).  The run stays in RAM as it is between calls
(`HT_CLEAN=0`, with `HT_RESERVE_PID` naming setup's reservation): nothing
of it is deleted, or moved to /bkoscratch, until `done` deletes it (`done`
refuses while a step is still at work).  Linux bko-holt builds on the host
(cargo's target/ in RAM); the others in a build guest that
`build-holt.sh --keep` keeps up between builds, so cargo builds only what
changed.
`HT_PORT` (default 2698; take one in 2690-2698, since the build guest's is
HT_PORT + 1 and both must stay in by-hand runs' 2690-2699) keeps two
debugging sessions on one host apart; the run's
VMs are found by their disks in its directory, never by the port.
Underneath, ht1.sh and ht1-bsd.sh take `HT_RAM`, `HT_CLEAN`,
`HT_RESERVE_PID`, `HT_HOLT`, `HT_QUICK`, `HT_THROUGH` and `HT_KEEP` (their
headers).  Measured 2026-11-07: rocky10-raid5 (md RAID5 under LVM) setup 43 s, build
19 s, `again partition` 42 s, a whole rebuild 91 s, verify 38 s;
freebsd15-mirror setup 142 s, a cold build 51 s, an incremental one 30 s, a
whole rebuild 38 s, verify 81 s.  A HoltTest1 run of one guest is 15-25
minutes.  Confirm a fix with a normal run after.

## Before it can run

1. bko-holt `load`'s writing stages, `partition` through `close` (with
   `restore`).  `plan` and `status` exist, and `plan` already prints every
   command the others will run.
2. `vm-run --uefi-vars FILE`, so the rescue VM and the restored boot share one
   UEFI variable store.  Today every run gets a fresh copy.
3. ~~9p in the rescue image's kernel (`9pnet_virtio`, `9p`)~~: there, and
   `+img` mounts the share with it on Linux (2026-11-10).  ht1-bsd.sh's
   `+img` runs take the repository on a disk instead, as its other runs do:
   the rescuer guest's, attached after the decoy and mounted read-only at
   `/tmp/bko-repo`.
4. ~~A builder for `debian13-stack`~~: done, `testvm/make-debian-stack.sh`
   (built from the host, since Debian's installer can't preseed LUKS on md),
   with an entry in `rebuild-one.sh`; built on Cinqcent and copied
   byte-identical to Chopin.  Its initramfs asks for the LUKS passphrase on
   the serial console; `vms/debian13-stack/console-passphrase` holds it.
5. The driver, `testvm/holttest1d/check.sh GUEST [--bigger]`, with
   `restore.sh` and `judge.py` beside it.  It reuses `testvm/compare`'s
   `torture.sh`, `fsmeta.py`, `boot-state.sh` and its mount helpers.

## Not in HoltTest1D

- The other systems: see "The HoltTest1 family".
- `--new-uuids`; disks in a different number, which is version 2 of
  `load`.  Smaller disks only with `--fit-largest` ("The fitting variants").
- Restoring onto the machine the stick runs on, or onto real hardware.
- restic-bko: the test restores with rustic-bko only, as asked.  Adding
  restic-bko later means one more pass of steps 2 and 3.
