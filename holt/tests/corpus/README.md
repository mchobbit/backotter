# H1: the dump corpus and its golden plans

One redacted `bko-holt dump` of each of the corpus's 120 guests, and the plan
`bko-holt load` makes of each (docs/design/test2.md, "Shared pieces to
build", H1).  `holt/tests/golden_plans.rs` plans every dump again and fails
when a plan changes or breaks an invariant, so a change to load shows here
first, as a diff of plans, and HoltTest2 runs the guests whose plans
changed.  Most of the 120 are HoltTest2's sources (testvm/test2/classes.json);
some are not sources yet, and golden_plans.rs logs each source with no dump
(`NO DUMP`).

| File | What it is |
|---|---|
| `GUEST/src.json` | The source dump, redacted (below) |
| `GUEST/plan.txt` | Its golden plan: load's standard output, golden_plans.rs's `status` lines (what `status` looks for after each stage: what load builds but never prints), then its line with the exit status and standard error |
| `GUEST/plan+bigger.txt` | The plan onto targets 1 GiB bigger, for the guests in `variants.txt` |
| `GUEST/plan+espfmt.txt` | The plan of the dump with each ESP unimaged (`esp_image_too_big` for its `esp_image`), so load formats it: `omnios58`, `oi2610` (`variants.txt`; golden-only) |
| `GUEST/plan+toprow.txt` | The plan of the dump with a row for its btrfs's top level, which makes the backup one that has what no mount showed too (docs/design/unreached-subvolumes.md): `biglinux` (`variants.txt`; golden-only) |
| `GUEST/plan.json` | The same plan as `bko-holt load --json`'s plan document (docs/design/holt-json.md), pretty-printed, its `generated`, `version` and `plan_sha256` replaced; `holt/tests/plan_json.rs` holds it, its `text` to `plan.txt`'s, and its schema (`BKO_HOLT_JSON_GOLDEN=bless` writes it, on Linux) |
| `variants.txt` | The variant plans: `aerynos+bigger`, `debian13-stack+bigger`, `mint22+bigger` (classes.json's `holt.variants.bigger`) |
| `index.tsv` | A row per dump: where it came from, and what the build did to it |

## Where the dumps came from

HoltTest1 records each source's dump as `/bkoscratch/holttest1d/RUN/GUEST/dumps/src.json`.
`testvm/test2/h1/collect-dumps.sh` took, for each source, the newest one on
chopin or cinqcent whose report says `RESULT: PASS` (a guest without one
would take the newest that passed its source phase, flagged
`FAIL-after-source`).  Cinqcent's runs named here (r4all, eosmj2, lk1,
chim3) moved on 2026-11-13 to
`chopin:/bkoscratch/archive/cinqcent-20261113/holttest1d/RUN`.  On 2026-11-08, 45 of them came from r4all, the
HoltTest1All of that night, all PASS, all dumped by bko-holt 0.2.4: 21 from
chopin, 24 from cinqcent.  The three guests built on 2026-11-09
(endeavouros, endeavouros-grub, manjaro) were added on 2026-11-10, from
HoltTest1 runs of 2026-11-09, again PASS and bko-holt 0.2.4: endeavouros
(eosmj3) and endeavouros-grub (eosmj5) from chopin, manjaro (eosmj2) from
cinqcent.  Those runs used a bko-holt built outside this tree, with commit
bf6797b, whose `bootloader_id` also looks at what's on the ESP; since the
merge into main (2026-11-10) this tree's load does too, so their golden
plans say `--bootloader-id=endeavouros` and `manjaro`, as the runs did.
ubuntu26-luks (`make-ubuntu.sh
--uefi --luks`, Subiquity's guided LVM on LUKS), built on 2026-11-10, was
added the same day from its HoltTest1 run lk1 on cinqcent, PASS, bko-holt
0.2.4.  chimera (`make-bootstrap.sh chimera`: BIOS, GRUB, / on XFS), built
on 2026-11-11, was added the same day from its HoltTest1 run chim2 on
chopin, PASS, bko-holt 0.2.4.  kinoite44 (`make-fedora.sh --ostree`: Fedora
Kinoite 44, an ostree system; docs/design/bazzite.md), built on 2026-11-11,
was added the same day from its HoltTest1 run bzb6a on chopin, PASS, dumped
by the bko-holt Bazzite's B6 built from this tree for that run (version
0.2.4, with the ostree code), so its dump is the first here with
`boot.ostree` and `storage.backup_sources`.  chimera-uefi (`make-bootstrap.sh
chimera-uefi`: UEFI, systemd-boot, LUKS2 holding LVM, its key file in the
initramfs) and chimera-zfs (`make-chimera-zfs.sh`: UEFI, GRUB, / on ZFS),
built on 2026-11-11, were added the same day from their HoltTest1 runs chim4
on chopin and chim3 on cinqcent, PASS, bko-holt 0.2.4.  gentoo
(`make-bootstrap.sh gentoo`: UEFI, GRUB in an ESP at /efi, LVM with / on
ext4 and /home on XFS, OpenRC; docs/design/gentoo.md), built on 2026-11-12,
is the first not from a HoltTest1 run: its G2 dump (`bko-holt dump` of the
live guest under `vm-run --snapshot` on chopin, bko-holt 0.2.4 built from
this tree, the image's sha256 the same before and after), so its index.tsv
row has run `g2`, result `dump` and no report_time; its provenance.tsv was
written by hand (docs/design/gentoo.md's G2b), the build and scans as
below.  gentoo-systemd (`make-bootstrap.sh gentoo-systemd`: UEFI, GRUB in
the ESP that is /boot, LUKS2 holding LVM, systemd's dracut with the key
file; G3), built on 2026-11-12, was added the same way from its G3 dump
(run `g3`, chopin, the image's sha256 the same before and after).
cachyos-zfs (`make-cachyos-zfs.sh`: CachyOS from its live ISO as its
Calamares installs ZFS with Limine: UEFI, a 4 GiB ESP as /boot, the pool
zpcachyos with ROOT/cos/{root,home,varcache,varlog}), built on 2026-11-13,
was added the same way from a dump of the live guest on copland (run `cz1`,
bko-holt 0.2.5 built from this tree; the guest booted on a plain q35 with
its install's UEFI variables, so through Limine's NVRAM entry, under a
throwaway overlay, the image's sha256 the same before and after).
pikaos4 (`make-pikaos.sh pikaos4`: PikaOS 4 from its GNOME ISO by its own
pikainstall; UEFI, an ESP at /boot/efi, an ext4 /boot, / on XFS, booster,
rEFInd; docs/design/pikaos.md), built on 2026-11-14, was added the same way
from a dump of the live guest on cinqcent (run `pk3`, Chopin's queue full,
bko-holt 0.2.6 built from this tree; on a plain q35 with a copy of its
install's UEFI variables, so through rEFInd's NVRAM entry, the disk under
QEMU's `snapshot=on`, the image's sha256 the same before and after).  It is
in the corpus before it is one of classes.json's HoltTest2 sources, so
golden_plans.rs notes it until it is.  pikaos4-luks (`make-pikaos.sh
pikaos4-luks`: the same, but `crypt_root` LUKS2 holding Btrfs `@` and
`@home`, rEFInd only as the fallback EFI/BOOT/BOOTX64.EFI, no NVRAM
entry), built on 2026-11-14, was added the same way (run `pk4`, cinqcent),
booted through console-boot.py, which typed its console-passphrase at
booster's prompt; the image's sha256 the same before and after.
anduinos2 (`make-anduinos.sh`: AnduinOS 2.0.5 by its own installer's
executor, unattended; UEFI with Secure Boot on and its MOK in shim's
MokList, a 2 MiB BIOS boot partition, a 1 GiB ESP at /boot/efi, swap, one
btrfs with six subvolumes and the Disk Snapshots Manager's two read-only
baselines; docs/design/anduinos.md), built on 2026-11-14, was added the
same way from a dump of the live guest on cinqcent (run `a3`, Chopin's
queue full, bko-holt 0.2.6 built from this tree; its own vm-run-options,
so under Secure Boot through the fallback path, the disk under
`vm-run --snapshot`, the image's sha256 the same before and after).
neon24 (`make-from-live.sh neon ext4 ... neon24`: KDE neon 24.04 User
Edition from its live ISO by Calamares; UEFI with Secure Boot, a 300 MiB
ESP at /boot/efi, ext4 /, a /swapfile, GRUB through shim in EFI/neon;
docs/design/kde-neon.md), built on 2026-11-14, was added the same day from
its HoltTest1 run `ht1u` on chopin, PASS (cinqcent's `ht1u` passed too, an
hour earlier), dumped by the static bko-holt 0.2.6 built from this tree
for that run (with neon's osrel.rs row and update-grub), the image the
same as the run recorded.  Its golden plan has what that run's boot stage
ran: `update-initramfs -u -k all`, `grub-install --bootloader-id=neon
--no-nvram`, `update-grub`, then the NVRAM entry for `\EFI\neon\shimx64.efi`
(the run itself was `--no-nvram`).
garuda (`make-arch.sh --live garuda`: Garuda Linux dr460nized 260819 from
its live ISO as its Calamares installs offline; UEFI, a 300 MiB ESP at
/boot/efi, one btrfs with `@`, `@home`, `@root`, `@srv`, `@cache`, `@log`
and `@tmp`, `.snapshots` nested in `@`, dracut through
garuda-dracut-support, GRUB in EFI/Garuda; docs/design/garuda.md), built on
2026-11-14, was added the same day from its HoltTest1 run `ga4-4` on
chopin, PASS, dumped by the bko-holt 0.2.6 built from this tree for that
run (with Garuda's osrel.rs row and dracut-rebuild), the image the same as
the run recorded.  Its source had snap-pac's snapshots 1-4 from GA1's
update, so its golden plan makes the four shared snapshots
`@/.snapshots/1..4/snapshot` in the restore stage (restore `--exact
--clone-from`), then `dracut-rebuild` and `grub-install
--bootloader-id=Garuda --no-nvram` in the chroot.
biglinux (`make-arch.sh --live biglinux`: BigLinux 2026-10-03 k618 from
its live ISO as its Calamares installs offline; UEFI, a 300 MiB ESP at
/boot/efi, one btrfs with `@`, `@home` and systemd-swap's `@swapfile`,
mkinitcpio, GRUB in EFI/BigLinux; docs/design/biglinux.md), built on
2026-11-14, was added the same day from its HoltTest1 run `bl4-3` on
cinqcent, PASS, dumped by the bko-holt 0.2.6 built from this tree for that
run (with BigLinux's osrel.rs row and the default_subvol fix), the image
the same as the run recorded.  Its source had three Timeshift snapshots
at the top level (big-first-boot's and `prep/biglinux-timeshift.sh`'s two),
so its golden plan notes them as not made, runs `set-default` of the top
level for the superblock's default_subvol flag, and after `grub-install
--bootloader-id=BigLinux --no-nvram` defragments /boot and /usr/share/grub
`--nocomp`.
freebsd15-geli (bsdinstall's zfsboot with "Encrypt Disks": UEFI, GPT with
an ESP at /boot/efi, plain swap, and the pool zroot on a GELI provider,
AES-XTS 256, 4K sectors, GELIBOOT; docs/design/geli.md), a HoltTest2
source since GELI's G6 (2026-11-14), was added the same day from its
HoltTest1 run `geli3` on chopin, PASS, its source dumped live by the
bko-holt 0.2.6 built from this tree for that run, the guest booted through
console-boot.py (its loader's passphrase prompt), the image the same as
the run recorded.  Its dump has the provider's `geli` record (version,
flags, algorithms, sector size, iterations, key slots; never a key or its
salt), and its golden plan makes the provider again with `geli init -b -g
... -i 3031038 -J`, attaches it, builds zroot on `/dev/sdqp3.eli`, writes
`/var/backups`' metadata backup again, and restores through load's
msdosfs wrapper (`sh -c '..."$@"...' sh rustic-bko ... restore`), which
invariants.rs's `commands` now reads through.
freebsd15-geli-bios (bsdinstall's zfsboot with "Encrypt Disks" and "Encrypt
Swap" on BIOS: gptzfsboot, zroot on a GELIBOOT provider, onetime swap
`vtbd0p2.eli`) and freebsd15-geli-ufs (UEFI, a UFS root on a GELIBOOT
provider with key slots 0 and 1, and an authenticated (HMAC/SHA256)
provider for /data opened by the key file /etc/geli/p4.key;
docs/design/geli2.md), HoltTest2 sources since GELI's round 2 (H5,
2026-11-17), were added the same day from their HoltTest1 runs on
cinqcent: `geli2a` (the bios guest, the promoted holt-bin's bko-holt 0.2.6)
and `geli2b` (the ufs guest, the bko-holt 0.2.6 built from this tree with
round 2's newfs fix), both PASS, the images the same as the runs recorded.
freebsd15-geli-bios's golden plan is attended: it asks for the new
passphrase and runs `geli init -b -g ... -i 2782171 -J`. freebsd15-geli-ufs's
is refused (exit 4): the corpus plans take no `--key-file`, and its source
uses key slot 1, which load won't drop silently (geli.md D4). Its stages
still show the key-file provider made with a temporary key, written
through by dd, newfs'd with `-s 3602431` on the 4096-byte-sector root
provider (dumpfs's `-s 28819448` is in 512-byte units), and given the
restored key file with `geli setkey -n 0 -K ... -P`, the key file first
resolved inside the target by `bko-holt key-path`
(docs/design/geli-zfs-key-link.md).
kali (`make-debian.sh --kali 2026.3 ext4`: Kali Linux 2026.3 by d-i with
Kali's preseed; UEFI with Secure Boot off, GPT with an 883 MiB ESP at
/boot/efi, ext4 /, swap; GRUB in EFI/kali and the same file as
EFI/BOOT/BOOTX64.EFI, no shim on the ESP; initramfs-tools, kernels 7.1.5
and 7.2.15; docs/design/kali.md), built on 2026-11-14, was added the same
day from a dump of the live guest on cinqcent (run `k3`, Chopin's queue
full, the static bko-holt 0.2.6 built from this tree with Kali's osrel.rs
row and update-grub; its own vm-run-options, so through the fallback path
on a fresh variable store, the disk under `vm-run --snapshot`, the image's
sha256 the same before and after).  It is in the corpus before it is one
of classes.json's HoltTest2 sources, so golden_plans.rs notes it until it
is.  Its golden plan runs `update-initramfs -u -k all`, `grub-install
--target=x86_64-efi --bootloader-id=kali --no-nvram` and `update-grub`
with os-prober off, and makes no NVRAM entry (the source booted the
fallback path).  guix15 (`make-guix.sh guix15`: GNU Guix System 1.5.0 from
its installation ISO by `guix system init`; UEFI, GPT with a 512 MiB ESP at
/boot/efi, swap, / ext4 by UUID, grub-efi-bootloader in EFI/Guix, one
generation; docs/design/guix.md) and guix15-bios (`make-guix.sh
guix15-bios`: the same, BIOS: a BIOS
boot partition, swap, one btrfs by label with `@`, `@gnu` and `@home`,
grub-bootloader on the MBR), built on 2026-11-14, were added the same day
from dumps of the live guests on chopin (run `gx3`, the static bko-holt
0.2.6 built from this tree with GX2's store-system code, `b1119c11...`;
guix15 on a plain q35 with a copy of its install's UEFI variables, so
through GRUB's NVRAM entry, both disks under `vm-run --snapshot`, the
images' sha256 the same before and after; their provenance.tsv written by
hand, as gentoo's).  They are in the corpus before they are classes.json's
HoltTest2 sources, so golden_plans.rs notes them until they are.  Their
dumps have `boot.store` (each generation's boot parameters, grub.cfg's
searches and roots, and on guix15-bios grub-install's boot.img and
core.img in /boot/grub/i386-pc; no GRUB in either store).  guix15's golden
plan runs nothing in the chroot: its boot stage makes only the NVRAM entry
for `\EFI\Guix\grubx64.efi`.  guix15-bios's makes the three subvolumes and
the swap (fstab doesn't name it), and its boot stage writes the source's
own boot.img and core.img with the rescue's `grub-bios-setup`.  guix15-luks
(`make-guix.sh guix15-luks`: the same Guix 1.5.0, UEFI, as Guix's
installer encrypts: GPT with the ESP at /boot/efi, swap, and a LUKS1
`cryptroot` holding one btrfs with `@`, `@home` and `@gnu`; GRUB opens the
volume, then the initrd again; docs/design/guix.md "guix15-luks"), built on
2026-11-24, was added the same day from its HoltTest1 run `glk6` on chopin,
PASS (cinqcent's `glk5` passed too), dumped by the static bko-holt 0.2.6
built for those runs (`0a0dce4f...`, c2e9302's load), the image the same
as the run recorded.  Its golden plan makes LUKS1 again with the source's
cipher, key size, hash, offset, UUID and keyslot iterations, gives
luksFormat a volume key of load's, then `bko-holt luks1-digest` sets the
volume key digest's iterations to the source's 394795; it makes the three
subvolumes on /dev/mapper/cryptroot, and at boot only the `Guix` NVRAM
entry (grubx64.efi's prefix names the volume, `(cryptouuid/...)`, not a
partition number).  guix15-lvm and guix15-zfs (`make-guix.sh guix15-lvm`,
`guix15-zfs`: the same Guix 1.5.0, UEFI; guix15-lvm a LUKS1 `cryptroot`
holding LVM, VG guixvg with an ext4 / and an XFS /home; guix15-zfs an ext4 /
and a ZFS pool guixzfs on a fourth partition for /home and /data, which the
guest's own `zfs` Shepherd service imports; docs/design/guix.md "guix15-lvm
and guix15-zfs"), built on 2026-12-01 and moved to the channel's head by
vm-update, were added on 2026-12-02 from dumps of the live published
guests on czerny (run `gxnew2`, the static bko-holt 0.2.6 of holt-bin,
`8d6c4c2f...`; the images' sha256 the same before and after; their
provenance.tsv written by hand, as gentoo's), before any HoltTest1 run of
either.  guix15-lvm's golden plan makes LUKS1 again as guix15-luks's does
(`luks1-digest` for the source's 452753), then the PV and VG with the
source's ids (`pvcreate --uuid`, `vgcfgrestore`), which grubx64.efi's
prefix, `(lvmid/VG-UUID/LV-UUID)`, names; guix15-zfs's makes the pool with
the source's features and GUID and exports it at close.  Both boot stages
make only the `Guix` NVRAM entry.  pclinuxos and pclinuxos-bios
(`make-bootstrap.sh pclinuxos`, `pclinuxos-bios`: PCLinuxOS 2026.11's KDE ISO
installed by testvm/pclinuxos/install.sh, updated by vm-update; sysvinit, GRUB
2 without shim, Red Hat's nash mkinitrd; docs/design/pclinuxos.md), built on
2026-11-27 and 28, were added on 2026-12-02 from their HoltTest1 runs `pc6b`
on cage and `pc6a` on chopin, PASS (the other host's of each passed too),
pclinuxos's dumped by the static bko-holt 0.2.6 of 4e8e426a
(`ff52086e...`), pclinuxos-bios's by the one before its mkfs.fat change
(`7c6d4498...`), the images the same as the runs recorded.  pclinuxos is UEFI:
an ESP at /boot/EFI, swap and an ext4 /, booted from EFI/BOOT with no NVRAM
entry; its ESP is the first here that `mkfs.fat -a` makes (FATs of 571
sectors, not whole clusters).  pclinuxos-bios is an ext4 /boot, swap and an
XFS / with metadir, which Linux has since 6.13.  Both golden plans run
`mkinitrd -f` for each of the two kernels, `grub2-install` (UEFI's with
`--bootloader-id=pclinuxos --no-nvram`, and the copy at EFI/BOOT; BIOS's with
`--target=i386-pc`, then /boot/grub2/install.sh made to name the disk) and
`grub2-mkconfig`.  mageia10
(`make-mageia.sh`: Mageia 10 from its classic DVD by DrakX's auto_install;
UEFI without Secure Boot, GPT with a 299 MiB ESP at
/boot/EFI, ext4 / and swap; GRUB 2 without shim in EFI/mageia, dracut's
`/boot/initrd-K.img` for kernels 6.18.35 and 6.18.60; docs/design/mageia.md),
updated by vm-update, was added on 2026-12-03 from a dump of the live
published guest (generation `1f1cec0145d91fe6`) on chopin (run `f17`, the
static bko-holt 0.2.6 of holt-bin, 04bedc01, `3b5c4485...`; its own
vm-run-options, so through GRUB's NVRAM entry, the disk under `vm-run
--snapshot`, the image's sha256 the same before and after; its
provenance.tsv written by hand), before any HoltTest1 run of it, and is one
of classes.json's HoltTest2 sources since the same day.  Its golden plan runs dracut for each
kernel, `grub2-install --target=x86_64-efi --efi-directory=/boot/EFI
--bootloader-id=mageia --no-nvram` and `grub2-mkconfig`, then makes the
`mageia` NVRAM entry.  Its `+reformat-xfs` plan is a refusal (exit 4):
/boot is on /, and under GRUB `--reformat` makes ext4 only.  debian13-4kn
(`make-debian-hostile.sh --4kn`: Debian 13 by debootstrap on a disk of
4096-byte logical and physical sectors, `vm-run --disk-block-sizes 4096`;
UEFI with shim and Secure Boot, a FAT32 ESP of 4096-byte sectors, swap and
ext4 /) was added on 2026-12-04 (OtterGrind1 r4, C-GUESTS) from a dump of
its source-only HoltTest1 run on cage (run `cg3`, a static bko-holt 0.2.6
built from main at 4e9db845, `4151f441...`, the image the same), the same day
it became one of classes.json's HoltTest2 sources.  Its golden plan writes
`sector-size: 4096` to sfdisk, zeroes in 4096-byte blocks and makes the ESP
with `mkfs.fat -S 4096`.  debian13-hostile (`make-debian-hostile.sh`: GPT
names `say "hi", ok` and `data, "x"`, the second mounted by fstab's
`PARTLABEL=data,\040"x"`, two partitions named twin whose ext4 and XFS
share LABEL same, a 0xf0 ESP, LUKS1 with /boot inside and a key file in
slot 1) was added the same day from HoltTest2's first PASS of it on chopin
(run `t2h-20261204T1045-0cc6`, the bko-holt of 7cb4fea7, after H-1's and
H-2's fixes 302f1114, 0e9036c8 and 3d97d32c; its dump before them
resolved /data to nothing), and taken again the same day from its PASS at
main 9b3fb79e (run `t2h-20261204T1100-740f`, chopin, the bko-holt with
cnames-2's `ambiguous` too; the image the same): the same dump but for
`generated` and one filesystem's used and available bytes.  The
redaction renames the two names
`label1"` and `label2"`, keeping their closing quotes: its golden plan sets
them with `sfdisk --part-label` after the script, mounts /data from
`PARTLABEL=label2"`, makes the ESP with `-M 0xf0` and adds the key file
(`keyfile1.bin`) to the LUKS1 container, asking for a new passphrase for
the keyslot GRUB reads /boot through (cload-1's `luksAddKey`).  Its two
`label3` partitions and two `label4` filesystems are mounted by UUID, so
no fstab or crypttab line names a duplicate: the dump has no `ambiguous`
and the plan no `duplicate_name` Note.  oi2610
(`make-openindiana.sh oi2610`: OpenIndiana Hipster 2026.10 from its text
ISO by its own text installer, driven over the console; UEFI, the whole
disk from `zpool create -B`: a 256 MiB ESP nothing mounts, rpool with the
boot environment `openindiana` and its own /var, the dump and swap
volumes; illumos' loader as EFI/BOOT/BOOTX64.EFI, no NVRAM entry;
docs/design/openindiana.md) and oi2610-bios (`make-openindiana.sh --cloud`:
OpenIndiana's supplemental cloud image of 2026-11-07; BIOS, its boot
environment `b5afac2a` with mountpoint=legacy as OmniOS's cloud image's,
swap but no dump volume), built on 2026-11-14, were added the same day
from dumps of the live guests on copland (run `o1`, Chopin's queue full,
the illumos bko-holt 0.2.6 built from this tree with O2's /etc/release
fallback, OpenIndiana having no os-release; their own vm-run-options, so
oi2610 through the fallback path on a fresh variable store, both disks
under `vm-run --snapshot`, the images' sha256 the same before and after;
their provenance.tsv written by hand).  They are in the corpus before they
are classes.json's HoltTest2 sources, so golden_plans.rs notes them until
they are.  oi2610's golden plan makes the dump volume empty, mounts
/var after /, and runs only `bootadm update-archive` at boot (the ESP came
back with the table); oi2610-bios's mounts its legacy boot environment
with `mount -F zfs` and puts back gptzfsboot with `installboot`.
(oi2610's dump is a newer one since 2026-12-03, below.)
omnios60 and omnios60-mirror (`make-omnios.sh r151060` and
`--rpool-mirror r151060`: OmniOS r151060's cloud image, BIOS, as omnios58
and omnios58-mirror but a release with illumos 18322's virtio notify fix;
plan (b) of 2026-11-27), built on 2026-11-27, were added on 2026-11-30 from
their first HoltTest2 PASS, run `t2h-20261127T2230-6abb` on chopin, dumped
by bko-holt 0.2.6, the images the same as the run recorded.  Their golden
plans differ from omnios58's and omnios58-mirror's in the boot
environments: the booted `omnios-r151060` has mountpoint=legacy (the first
vm-update's `pkg update` left `omnios-r151060-backup-1` beside it), so it
is mounted with `mount -F zfs`, as oi2610-bios's is.  (A first build failed
with "left in the redacted dump's plan": its CARGO_TARGET_DIR held the
guest's name, which the plan's write-table line names; build into a directory
named after no guest.)
omnios58 and omnios58-mirror stay as fixtures.
oi2610, omnios60 and omnios60-mirror were dumped again on 2026-12-03, with the
inactive boot environments (docs/design/openindiana.md, FO3), and replaced
their dumps of 2026-11-14 and 2026-11-27: from their HoltTest1 runs on chopin,
all PASS, oi2610's `fo3e`, the other two's `fo3b`, the images the same as the
runs recorded (oi2610's updated twice since the older dump).  FO3's illumos
bko-holt 0.2.6 dumped them (sha256 `96f708f8...` for `fo3e`; `989b3944...`,
from before it listed `diskinfo`'s disks once each, for `fo3b`).  They are the
first illumos dumps with `storage.backup_sources`: the mounted datasets, and
each dataset of the boot environments that aren't booted, at
`/var/run/bko-be/NAME`: `omnios-r151060-backup-1` (a clone of the booted one's
snapshot), and oi2610's `openindiana` and `openindiana-2026:11:16`, each with
its own /var, all clones of the booted `openindiana-2026:12:02`'s snapshots.
Their golden plans mount each of those with `bko-holt zfs-mount` in the mount
stage and again before the restore, restore into them alone of what a backup
has under /var/run/bko-be, unmount them in the boot stage, make no clones
(full copies: the note says about 811 MiB more for both OmniOS ones, 2.1 GiB
for oi2610), and set bootfs to the booted one.  omnios58, omnios58-mirror and
oi2610-bios stay dumps from before boot environments had sources.
sculpt2610 was dumped again on 2026-12-03, after sculpt-update had taken it to
Sculpt 26.10.1 (image-state generation `4f135938e86647c9...`, 10 new files on
GENODE, the boot areas unchanged), and replaced its dump of 2026-11-08: from
its HoltTest2 PASS, run `t2h-20261203T1152-78be` on chopin, the image the same
as the run recorded.  The bko-holt 0.2.6 built for that run (sha256
`4151f441...`, the tree of commit 42138a86 and what was uncommitted then)
read it off its disk with `dump --disk`, which since 00383642 records
`firmware.boots` and the boot areas in the loader's `evidence` (they had been
added to the older dump by hand the same day, and the new one has the same;
redox's dump is from before).  Against that older dump only the tool version,
the dump's time and GENODE's free blocks and inodes differ, so its golden
plan differs in the dump's time alone.
proxmox9 (`make-proxmox.sh proxmox9`: Proxmox VE 9.2 from
`proxmox-ve_9.2-1.iso` by its automated installer, ZFS `raid0`; UEFI with
Secure Boot off, GPT with a BIOS boot partition, a 512 MiB ESP that nothing
mounts and `rpool` with `ROOT/pve-1`, `data` (a 64 MiB zvol and a CT-style
subvol dataset) and `var-lib-vz`; systemd-boot kept by `proxmox-boot-tool`;
pmxcfs at /etc/pve; docs/design/proxmox.md) and proxmox9-mirror (the same,
`raid1` on two disks: `rpool` a mirror, an ESP on each disk, two NVRAM
entries), built on 2026-11-14 and updated by vm-update (kernel
7.0.14-28-pve beside 7.0.2-6-pve), were added the same day from dumps of
the live guests on chopin (runs `p3` and `p4`, the static bko-holt 0.2.6
built from this tree with P2's Proxmox code, `323e4069...`; their own
vm-run-options with a copy of each install's UEFI variables, so through
systemd-boot's NVRAM entries, the disks under `vm-run --snapshot`, the
images' sha256 the same before and after; their provenance.tsv written by
hand, with each guest's image-state generation).  They are in the corpus
before they are classes.json's HoltTest2 sources, so golden_plans.rs notes
them until they are.  Their dumps are the first with `boot.proxmox_boot`
(the ESP list of `/etc/kernel/proxmox-boot-uuids`, each ESP's mode and
contents read by a private read-only mount, the kernel command line) and
`os.product`, the ESPs in `boot.esps` with no mount point; pmxcfs is a
dump warning, not a backup source.  Their golden plans make each ESP with
its volume ID, make no zpool.cache (the sources have none), and at boot run
`update-initramfs -u -k all`, `proxmox-boot-tool init` on each ESP in the
list's order, one `proxmox-boot-tool refresh`, and write the ESP list back;
they make no NVRAM entry, each source entry being one that `init`'s
`bootctl install` makes again.
truenas25 (`make-truenas.sh truenas25`: TrueNAS CE 25.10.6 from its ISO by
its own installer, then updated to 25.10.7 and 25.10.8 by its offline
update files; UEFI with Secure Boot off, GPT with a BIOS boot partition, a
512 MiB ESP that nothing mounts and `boot-pool` (`compatibility=grub2`)
with the boot environments `ROOT/25.10.6` (kept), `ROOT/25.10.7` and
`ROOT/25.10.8` (booted), 15 children each, `grub` at /boot/grub and
`.system` at /var/db/system; GRUB for both firmwares; docs/design/truenas.md),
built on 2026-11-14, was added the same day from a dump of the live guest
on chopin (run `t3`, the static bko-holt 0.2.6 built from this tree with
T2's TrueNAS code, `464fe4a7...`; its own vm-run-options with a copy of its
install's UEFI variables, so through GRUB's TrueNAS-0 NVRAM entry, 8 GiB,
the disk under `vm-run --snapshot`, the image's sha256 the same before and
after; its provenance.tsv written by hand).  It is in the corpus before it
is one of classes.json's HoltTest2 sources, so golden_plans.rs notes it
until it is.  Its dump is the first with `boot.truenas` (each BE's version,
kernel, keep flag and clones, the ESPs found as each `boot-pool` disk's
EF00 partition) and the first whose `storage.backup_sources` hold
inactive ZFS boot environments: each at `/run/bko-be/V` with its children,
no `from`, and a read-only `zfs` mount hint.  Its golden plan makes every
BE and child with its local properties but `readonly`, notes the inactive
BEs' clones as full copies, mounts `boot-pool/grub` and `.system`'s
datasets at their dumped paths and the inactive BEs under
`run/bko-be` for the one restore, then unmounts them and removes the
directory; at boot it runs `grub-install --target=i386-pc` on the disk,
`grub-install --target=x86_64-efi --bootloader-id=debian --no-nvram` into
the ESP mounted only for it, copies it to `EFI/boot/bootx64.efi`, runs one
`update-grub` and no `update-initramfs`, makes the TrueNAS-0 NVRAM entry,
and sets `readonly=on` back on the twelve datasets that had it before the
pool is exported.
void-zbm (`make-void-zfs.sh`: glibc Void Linux on a ZFS root booted by
ZFSBootMenu, built as ZFSBootMenu's Void UEFI guide does it; GPT with a
512 MiB ESP at /boot/efi holding only ZFSBootMenu's v3.1.0 release image
as `EFI/ZBM/VMLINUZ.EFI` and `VMLINUZ-BACKUP.EFI`, and `zroot`
(`compatibility=openzfs-2.3-linux`) with the boot environments
`ROOT/void` (the bootfs, kernels 6.18 and 7.2) and `ROOT/void-6.18` (a
clone, its own `org.zfsbootmenu:commandline`) and `home`; two NVRAM
entries; docs/design/zfsbootmenu.md), built on 2026-11-14, was added the
same day from a dump of the live guest on chopin (run `z4`, the static
bko-holt 0.2.6 built from this tree with Z2's ZFSBootMenu code,
`8f5e153b...`; its own vm-run-options, whose `--guest-vars` boots a copy
of its UEFI variables under `--snapshot`, so through ZFSBootMenu's NVRAM
entry, the disk under `vm-run --snapshot`, the image's and the variable
store's sha256 the same before and after; its provenance.tsv written by
hand, generation `-`: the guest has no image-state yet).  It is in the
corpus before it is one of classes.json's HoltTest2 sources, so
golden_plans.rs notes it until it is.  Its dump is the first with
`boot.zfsbootmenu` (each image's ESP path, SHA-256, kernel, stub and
embedded command line; the pool and its bootfs; each boot environment's
kernels and initramfs files, the inactive one's read by a private
read-only mount) and the loader `zfsbootmenu`, and its
`storage.backup_sources` hold the inactive boot environment at
`/run/bko-be/void-6.18` with its read-only `zfs` mount hint.  Building it
found a redaction bug, fixed in redact.rs before it entered the tree: the
pool's hostid, ZFSBootMenu's 0x00bab10c, got a pseudonym whose hex form
had no letters, so the kernel command line's `spl.spl_hostid=0x00bab10c`
mapped back upper-case (an 8-digit hostid's pseudonym now has a letter in
its hex form).  The fake rescue system has the `openzfs-2.3-linux`
feature set beside `grub2` (holt/tests/common/mod.rs).  Its golden plan
makes the pool with the source's features, `compatibility` and no
zpool.cache, the datasets with their `org.zfsbootmenu:commandline`, sets
`bootfs`, notes the clone as a full copy, mounts the inactive boot
environment under `run/bko-be` for the one restore, then unmounts it and
removes the directory; at boot it installs no loader (notes give both
images' SHA-256), runs dracut for the booted boot environment's kernels
only, and makes the two NVRAM entries again in the source's order.
void-zbm-enc (`make-void-zfs.sh --encrypt`: void-zbm's layout, but `zroot`
an encryption root, aes-256-gcm with a passphrase and
`keylocation=file:///etc/zfs/zroot.key`, the key file in each boot
environment's initramfs, and `org.zfsbootmenu:keysource=zroot/ROOT/void`
on `zroot`; ZFSBootMenu asks for the passphrase on every boot), built on
2026-11-14, was added on 2026-11-16 from a dump of the live guest on
chopin (run `z5`, the static bko-holt 0.2.6 built from d23c9ab,
`c6f179fb...`, the guest booted as void-zbm's was, its passphrase typed at
ZFSBootMenu's prompt by `console-boot.py` from the guest's own
`zfs-passphrase`; the image's and the variable store's sha256 the same
before and after; its provenance.tsv written by hand, generation `-`).
It is in the corpus before it is one of classes.json's HoltTest2 sources,
so golden_plans.rs notes it until it is.  Its dump has the encryption
root's properties (`encryption`, `keyformat`, `keylocation`,
`encryptionroot`) and the `keysource`, and no key material: dump reads
neither the key file nor the passphrase.  Its golden plan makes the pool
an encryption root unlocked from `--key-file zroot=/srv/bko-keys/zroot`
(`keylocation=file:///srv/bko-keys/zroot`) with the `keysource` on it;
at boot, after the restore, it checks the restored key file (its name a
pseudonym, `keyfile1.key`; resolved inside the target by `bko-holt
key-path`, docs/design/geli-zfs-key-link.md) against that file with `cmp`
before setting
`keylocation` back to the source's; the rest is void-zbm's plan.
vanilla3 (`make-vanilla.sh`: Vanilla OS 3.0 by Albius from its live ISO
with the installer's own recipe; UEFI with Secure Boot, a 1 GiB ext4
`vos-boot` at /boot with the master grub.cfg, a 512 MiB ESP, the VG
`vos-root` with the `init` LV and the thin pool `root` holding the btrfs
roots `root-a` and `root-b`, and the VG `vos-var` with /var; ABRoot v2,
root B booted; docs/design/vanillaos.md), built on 2026-11-14, was added
the same day from its HoltTest1 run `v7-1` on chopin, PASS (cinqcent's
`v7-2` passed too), dumped by the bko-holt 0.2.6 built from this tree
for that run (`323e4069...`, with V2's ABRoot code), the image the same
as the run recorded.  It is in the corpus before it is one of
classes.json's HoltTest2 sources, so golden_plans.rs notes it until it is.
Its dump is the first with `boot.abroot` and with a thin pool, and its
`storage.backup_sources` has `/boot/init` and `/part-future` with `from:
null` and their read-only mount hints.  Its golden plan vgcfgrestores
both groups without the thin part, makes the pool with `lvcreate --type
thin-pool` (64k chunks, passdown, zero) and the two thin LVs by name,
gives `vos-a` and `vos-b` the source's `-d single -m dup`, mounts the
init LV at `boot/init`, root A at `part-future` and /var beside fstab's
tree, and at boot runs nothing in a chroot: the atimes, ABRoot's
consistency check of grub.cfg and both `abroot.cfg`, the log and the
tail, and no NVRAM entry (the source booted the fallback path).  Building
it found two redaction bugs, fixed in redact.rs before it entered the
tree: the LV UUID of `lvol0_pmspare`, all letters, wasn't taken for an
LVM UUID (scan's pattern wants a digit; an `id` or `*uuid` key's whole
value now counts), and the redacted dump redacted again by check_plan gave
a VG the pseudonym a PV had in dashed form only (the LVM pseudonym now
avoids both forms).  leap16 (`make-opensuse.sh leap 16.1`: openSUSE Leap
16.1 from its offline ISO by Agama, unattended; UEFI with Secure Boot on,
GPT with a 512 MiB ESP at /boot/efi, one btrfs with openSUSE's subvolumes
and snapper's `@/.snapshots`, the root `@/.snapshots/1/snapshot`, a swap
partition; GRUB 2 through shim in EFI/opensuse, dracut, SELinux enforcing;
docs/design/leap16.md), built on 2026-11-14, was added the same day from a
dump of the live guest on chopin (run `l3`, the static bko-holt 0.2.6
built from this tree with Leap's osrel.rs row; its own vm-run-options, so
under Secure Boot through shim's fallback on a fresh variable store, the
disk under `vm-run --snapshot`, the image's sha256 the same before and
after).  It is in the corpus before it is one of classes.json's HoltTest2
sources, so golden_plans.rs notes it until it is.  Its golden plan keeps
the restored shim and GRUB, runs dracut and `grub2-mkconfig` with os-prober
off, makes the `opensuse-secureboot` entry for `\EFI\opensuse\shim.efi`
and relabels what the boot stage wrote with `setfiles`.  microos
(`make-opensuse.sh microos`: openSUSE MicroOS 20261111 from its KVM image
and combustion; UEFI with Secure Boot on, hybrid GPT with a BIOS boot
partition, a 20 MiB ESP, one btrfs read-only root in snapper's slots with
each slot's `/etc` a nested subvolume, health-checker, transactional-update,
SELinux enforcing; docs/design/aeon.md), built on 2026-11-14, was added the
same day from its HoltTest1 run `aeon2c` on cinqcent, PASS, dumped after
`prep/microos-tu.sh` (slots 1-7, slot 3 booted after a rollback, slot 7 the
pending default) by the static bko-holt 0.2.6 built from this tree for that
run (`8f5e153b...`, with M2's transactional arm), the image the same as the
run recorded (collected with `--hosts cinqcent`: chopin's `aeon1` report is
newer, but its dump predates M5's fixes).  Its dump is the first with
`boot.transactional` and the first whose protective MBR has a disk
signature (KIWI's): its golden plan makes every slot and its nested `/etc`
(and `etc.syncpoint`) with the source's IDs noted, restores the slots
`--clone-from` the booted one, writes the signature back with `dd` after
sfdisk, and at boot regenerates nothing (the transactional arm's checks,
health-check.state's ID, GRUB's BIOS boot code from the restored slot).
Building it found two redaction bugs, fixed in redact.rs before it entered
the tree: a GPT dump's protective-MBR signature was never learned (it is
only in the entry's PARTUUID, and redact.rs left MBR PARTUUIDs to a
`disk_signature` key a GPT dump hasn't), so it stayed in src.json and
would have in the plan, also as load's octal `printf` bytes, which redact.rs
now maps too; and the redacted dump redacted again by check_plan gave the
signature a hex pseudonym whose digits were the ESP's FAT volume ID's
pseudonym without its dash (the hex pseudonym now avoids the dump's digits
whatever their separators).  golden_plans.rs's backup_sources check now
takes a btrfs source nested in another source's subvolume at the same path
(the slot's `/etc`, bind-mounted onto itself) as reached through that
source's mount.  solus49 (`make-solus.sh`: Solus 4.9 Xfce from its live
ISO as its Calamares installs, replayed by `solus/install.sh`, then `eopkg
up`; UEFI with Secure Boot on and Solus's MOK in shim's MokList, GPT with a
2 GiB ESP (GPT name `EFI`), an 8 MiB BIOS boot partition and ext4 /, the ESP
out of fstab; clr-boot-manager's shim and systemd-boot in
EFI/com.solus-project, kernels 6.18.21 and 7.3.4 with prebuilt initrds;
docs/design/solus.md), built on 2026-11-14, was added the same day from a
dump of the live guest on chopin (run `s3`, the static bko-holt 0.2.6 built
from this tree with S2's Solus code, `e4a471b4...`; its own vm-run-options,
so under Secure Boot through the fallback path on a fresh variable store,
the disk under `vm-run --snapshot`, the image's sha256 the same before and
after; its provenance.tsv written by hand).  It was dumped after
`clr-boot-manager mount-boot`: without it, dump refuses, the ESP being out
of fstab and unmounted.  It is in the corpus before it is one of
classes.json's HoltTest2 sources, so golden_plans.rs notes it until it is.
Its dump is the first with `boot.loader.manager` (`clr-boot-manager`) and an
ESP with `in_fstab: false`.  Its golden plan mounts the ESP at /boot for the
restore, keeps the BIOS boot partition, and at boot installs no loader,
rebuilds no initramfs and runs no clr-boot-manager (notes say why): it makes
only the "Solus Linux Bootloader" NVRAM entry for
`\EFI\com.solus-project\bootloaderx64.efi`, as the source had.
arm64-grub-shim and arm64-systemd-boot (docs/design/arm64.md, A3), added
on 2026-11-14, are the corpus's only fixtures: no guest's.  ARM64 has no
guests yet (A5), so each is `bko-holt dump` of a fake ARM64 Debian 13 tree
in holt/src/arch.rs's tests (`arm64_grub_shim`, `arm64_systemd_boot`):
`/proc/sys/kernel/arch` aarch64, UEFI, GPT with an ESP and ext4 /.
arm64-grub-shim has Debian's arm64 shim and GRUB (`EFI/debian/shimaa64.efi`,
`grubaa64.efi`, `mmaa64.efi`, shim as `EFI/BOOT/BOOTAA64.EFI` with
`fbaa64.efi`, `/boot/grub/arm64-efi`, grub-efi-arm64-signed), the ESP at
/boot/efi and the firmware booted shim's NVRAM entry; arm64-systemd-boot
has the ESP as /boot (the Arch and Fedora layout) holding
`EFI/systemd/systemd-bootaa64.efi` and its copy at the fallback path, the
firmware booted its NVRAM entry.  Their identifiers are made up, so they
were never redacted, and corpus_build doesn't make them:
`arm64_corpus_fixtures_are_these_dumps` holds each src.json to its tree's
dump (the tool's version aside; `os.architecture`, the dumping binary's
own, written as the aarch64 bko-holt's), and `BKO_HOLT_GOLDEN=bless`
rewrites them.  index.tsv's rows say `fixture`, run `a3`, no host; their
check_plan values are that test's.  Their golden plans run `grub-install
--target=arm64-efi --bootloader-id=debian --no-nvram` and `update-grub`,
then the entry for `\EFI\debian\shimaa64.efi`; and `bootctl install
--no-variables`, then the entry for `\EFI\systemd\systemd-bootaa64.efi`.
Load plans them only as an ARM64 rescue system: common/mod.rs gives the
fake rescue system each dump's own architecture, as check_plan does.
uc24 and uc24-fde (`make-ubuntu-core.sh`: Ubuntu Core 24 from Canonical's
signed `ubuntu-core-24-amd64.img.xz` with a NoCloud CIDATA drive, the pc
gadget's GPT of BIOS Boot, ubuntu-seed (vfat, the ESP type), ubuntu-boot,
ubuntu-save and ubuntu-data, then `snap refresh` and a second recovery
system; uc24 installed with no TPM, so unencrypted; uc24-fde with swtpm and
Secure Boot, so ubuntu-save and ubuntu-data are LUKS2 volumes whose keys
are sealed to the TPM; docs/design/ubuntu-core.md), built on 2026-11-14,
were added on 2026-11-15 from U2's dumps of the live guests on copland (run
`u3`, the static bko-holt 0.2.6 built from this tree with U2's Ubuntu Core
code, `b0bcc7acabb7...`, as root in run mode, where snap-bootstrap has
opened both volumes, so no recovery key was needed; each guest on a qcow2
overlay and copies of its UEFI variables and, for uc24-fde, its swtpm
state, so through shim's NVRAM entry and an unattended unlock; the image
never written; their provenance.tsv written by hand).  Their dumps are the
first with `boot.snapcore` (the four partitions by GPT name, modeenv, the
model, os-release from the base snap, the seed's two recovery systems,
every snap revision, the MBR code and BIOS Boot's bytes) and, on uc24-fde,
`storage.luks_headers` (each LUKS2 header kept as a file by `cryptsetup
luksHeaderBackup`: its name, size and SHA-256, never the header).  Their
golden plans make the gadget's table exact, `mkfs.fat -i` the seed, and
mount the four roots at `/mnt/bko-target/run/mnt` (no `/`: Ubuntu Core's
root is the base snap); uc24-fde's put both headers back with
`luksHeaderRestore` and open them with `--key-file` (no luksFormat, no
luksAddKey), and its restore leaves the backup's copies of the headers out
of the tree (`!/.bko-holt/luks-headers/**`, the directory itself,
`/.bko-holt/system.json` and `/.bko-holt`, re-blessed 2026-11-26 for
holt-json.md's open question 12, again for its review fixes, and for open
question 15).  Since open question 15 every plan's restore leaves
`/.bko-holt/system.json` and `/.bko-holt` out: each snapshot the backup
tool makes holds the machine's system.json there.  Since its review fixes
every plan's restore also leaves out the headers' copies, whatever the
layout kept (a layout given may be another backup's): four `--glob`
arguments when nothing else is left out (uc24-fde's too, no glob file
now), else lines of its glob file; re-blessed 2026-11-26 for that alone.
Since stick-stacks.md E3 (2026-12-10) every plan's restore also leaves
`/.bko-holt/source-open.json` out (the opener's document a stick backup of
stacked disks keeps): five `--glob` arguments, or one more line of the glob
file; re-blessed 2026-12-10 for that alone.  Since E4 (2026-12-10) the
snapper roots' plans (leap16, microos, tumbleweed) let the mount-point
directories their alias shows bare through again: `**` first in the glob
file, then those paths after the aliases' exclusions.  Since
stick-backup.md B6 (approved 2026-12-10, built 2026-12-14) a plan whose
layout has no raw volumes also leaves out `/.bko-holt/**`, before
`/.bko-holt` (a glob leaves out only the path it names): six `--glob`
arguments, or one more line of the glob file; the plans changed only so,
by that one glob.  At boot they regenerate nothing: the check of modeenv against
the restored trees, `bko-holt snapcore-boot-areas`, the log and the atimes;
no grub-install, update-grub, chroot or NVRAM entry.  The kept headers' key
files and header files are the golden plans' own (common/mod.rs, "The
golden plans" below).  The plans are the same from a825828's load (U3) as
from this tree's.
elementary8 (`make-from-live.sh elementary`: elementary OS 8.1 from its
live ISO, its squashfs copied and the boot loader installed as distinst
does, in distinst's layout; UEFI with Secure Boot, GPT with a 278 MiB ESP
at /boot/efi and one LVM PV, the VG `data` with `root` (ext4 /) and `swap`;
shim and signed GRUB in EFI/ubuntu, with distinst's grub.cfg on the ESP;
docs/design/elementary.md) and elementary8-luks (`--luks`: the same with an
ext4 /boot of 1 GiB and the PV inside LUKS2 `cryptdata`, crypttab
`cryptdata UUID=... none luks`, on a 20G disk), built on 2026-11-14 and
2026-11-15, were added on 2026-11-15 from dumps of the live guests on
chopin (run `e4`, the static bko-holt 0.2.6 built with E2's elementary
row, `8f5e153b...`; their own vm-run-options, so under Secure Boot through
shim's fallback on a fresh variable store, the disks under `vm-run
--snapshot`, elementary8-luks booted through console-boot.py, which typed
its console-passphrase at cryptsetup-initramfs's prompt; the images'
sha256 the same before and after; their provenance.tsv written by hand,
generation `-`: the guests have no image-state yet).  Their golden plans
make the VG `data` again with `pvcreate --uuid` and `vgcfgrestore` (on
elementary8-luks inside `cryptsetup luksFormat --type=luks2 ... --uuid`
and `cryptsetup open ... cryptdata`, an ext4 /boot mounted beside), and at
boot run `update-initramfs -u -k all`, `grub-install --target=x86_64-efi
--bootloader-id=ubuntu --no-nvram` and `update-grub` with os-prober off,
then make the `elementary OS 8` NVRAM entry for `\EFI\ubuntu\shimx64.efi`.
Their `scrubbed` 8 is step 3's e-mail scrub of the ESP's GRUB locale
files named NAME@VARIANT with a `.mo` suffix (`sr@latin` and the like) in
`EFI/ubuntu/grub/locale`: each becomes the path
`EFI/ubuntu/grub/locale/builder-at-redacted`, so the ESP's file list has
eight files at that one path, their sizes kept (load only looks names up
there, and BackShot2's ESP usage only sums the sizes).  They are in the
corpus before either has had a HoltTest1 PASS (elementary8's
`elem6c2`/`elem6q2` FAILed only on os-prober's grub.cfg entries, fixed in
1677865; elementary8-luks has had no run).
hardenedbsd15-zfs (`make-hardenedbsd.sh 15 23 zfs`: HardenedBSD
15.1-STABLE-HBSD from 15-STABLE's installer build 23, hardenedbsd15's twin
on a ZFS root as ghostbsd26-zfs is ghostbsd26's; BIOS + GPT with
freebsd-boot on p1, 2 GB of swap on p2 and the pool `zroot` on p3 with
bsdinstall's boot environments and datasets, the base system only, not even
pkg), built on 2026-11-15, was added the same day from a dump of the live
guest on chopin (run `hz1`, the promoted static bko-holt 0.2.6 from
holt-bin, `763b88c4...`, checked against its SHA256SUMS; the disk under
`vm-run --snapshot`, the image's sha256 the same before and after; its
provenance.tsv written by hand, generation `-`: the guest has no
image-state yet).  It is in the corpus before it has had a HoltTest run.
Its golden plan writes the source's table and boot code with `bko-holt
write-table`, makes `zroot` with the source's feature flags, ashift 12 and
its GUID, the datasets with their properties (`zroot/usr/src` too, which
ghostbsd26-zfs hasn't), sets `bootfs`, and at boot points the restored
zpool.cache at the new pool; nothing else is regenerated.
bs1-ubuntu2610-zfsenc is the corpus's first dump of a real machine, not a
guest's: BackShot1's Thinkpad (bs1-backup's `bko-holt dump --only-disk
nvme0n1`, bko-holt 0.2.6, 2026-11-18) on Ubuntu 26.10 as its desktop
installer lays out "ZFS + encryption": GPT with a 1 GiB ESP at /boot/efi,
an ext4 /boot, swap as plain dm-crypt (crypttab `dm_crypt-0 PARTUUID=...
/dev/urandom ...,plain,swap`, made at every boot with a random key) and
rpool with native encryption, its key `file:///run/keystore/rpool/system.key`
on the keystore, LUKS2 `keystore-rpool` on the zvol rpool/keystore (zd0),
ext4, which the initramfs mounts at /run/keystore/rpool; dracut, GRUB
through shim.  That 0.2.6 dump left zd0 out (--only-disk kept whole disks by
name, and a zvol is one) and listed the backup drive's and the keystore's
mounts in backup_sources, which this tree's dump no longer does (report.rs
build_with, not_backed_up).  So its raw dump is the real one as this tree's
dump makes it, done by hand before the build (corpus_build ran on it as
on any other): zd0 added with what the dump itself records of it (the
zvol's `volsize`, dm-0's slave and LUKS UUID, its `/dev/zvol/rpool/keystore`
link) and a `crypto_LUKS` content of type, UUID and version only, since
nothing in the dump has its LUKS2 header's cipher, offset or keyslots; and
the five backup_sources not backed up taken out.  Its provenance.tsv was
written by hand: host `realworld`, run `bs1-backup`, generation and image
`-`.  It is in the corpus before it is any HoltTest2 source (no guest has
this layout), so golden_plans.rs notes it.  Its golden plan makes the plain
swap's partition and nothing on it (a Note says crypttab makes it at
boot), creates the zvol `encryption=off` under the encrypted rpool,
formats the keystore with cryptsetup's defaults and the source's UUID
(asking for the new passphrase; BackShot1 gives `--key-file
keystore-rpool=`its drive's key), makes its ext4 and installs rpool's new
raw key there, then at boot sets rpool's keylocation back, runs dracut,
`grub-install --bootloader-id=ubuntu --no-nvram` and `update-grub`, and
makes the `Ubuntu` entry for `\EFI\ubuntu\shimx64.efi`.  The redaction
named `dm_crypt-0` `label-1` (it is also the swap's label).
bs1-slackware-current is the second dump of the real Thinkpad (the Lenovo
A100), on Slackware64-current pinned at current-20261121
(docs/design/slackware.md, "Slackware -current"): `bko-holt dump
--only-disk nvme0n1` by the bko-holt built from this tree for -current
(0.2.6), run by hand over SSH on 2026-11-22, its output piped straight into
a private directory on cinqcent (never on the Mac); GPT with a 512 MiB ESP
at /boot/efi and ext4 / on nvme0n1, fstab and elilo.conf by device name,
kernel-generic 7.3.5 with geninitrd's `/boot/initrd-7.3.5.img`, ELILO in
EFI/Slackware and EFI/BOOT.  Its provenance.tsv was written by hand: host
`realworld`, run `slk-current`, result `dump`, generation and image `-`.  It
is in the corpus before it is any HoltTest2 source, so golden_plans.rs
notes it.  Its golden plan lists four Problems, Decision 5's device names
against the corpus's sdq (elilo.conf's root= twice, fstab's / and
/boot/efi), as slackware15's do; at boot it runs the command geninitrd's
setup.01.mkinitrd would (mkinitrd_command_generator.sh's, `-L -R -o
/boot/initrd-7.3.5.img`) in the chroot, copies the image over both ESP
`initrd.gz` copies, and makes the `UEFI OS` and `Slackware` NVRAM entries.
Building it found a redaction gap, fixed in redact.rs before it entered the
tree: the A100's PXE entries name the onboard NIC's MAC only in their
device path's MAC() node (their descriptions have none), so redact.rs
never learned it; it now reads the MAC() nodes of every
`load_option_hex`.  bs1-ubuntu2610-zfsenc, from the same machine, was built
before the fix and had that MAC in its two PXE entries' `load_option_hex`;
its raw dump is gone, so on 2026-11-22 the MAC was replaced there by hand
with this dump's placeholder for it (`bc0000000003`), same length, its
golden plan unchanged (the plan never named it).
ubuntu24-uefi (`make-ubuntu.sh --uefi`, 24.04.5: Subiquity's default, GPT
with an ESP at /boot/efi and one ext4 /, UEFI under Secure Boot) and
ubuntu24-luks (`--uefi --luks`: ubuntu26-luks's guided LVM on LUKS2 on
24.04.5, an ext4 /boot beside the ESP and `dm_crypt-0` holding
`ubuntu-vg/ubuntu-lv`, ext4 /), ubuntu26-uefi's and ubuntu26-luks's
24.04 twins built on 2026-11-14, were added on 2026-11-17 from their
HoltTest1 runs u24c on chopin, PASS, bko-holt 0.2.4 (collected on
2026-11-14 into a private directory, the image the same as the run
recorded).  Both were already HoltTest2 sources in classes.json, so
golden_plans.rs had them as unplanned until now.  Their golden plans are
their twins' but for what the sources are: mke2fs without `orphan_file`
and `metadata_csum_seed` (24.04's ext4s were made without them), and
`update-initramfs -u -k all` where the twins run dracut (24.04 is on
initramfs-tools); ubuntu24-luks's `cryptsetup luksFormat` has the twin's
cipher, key size, offset and LUKS2 area sizes and the source keyslot's own
argon2id cost (1004442 KiB, 4 iterations, where ubuntu26-luks has 97932
and 59), then `cryptsetup open ... dm_crypt-0` and `vgcfgrestore`, and both
keep GRUB and shim (`grub-install --no-nvram`, `update-grub`, the `Ubuntu`
entry for `\EFI\ubuntu\shimx64.efi`).
slackware15 (`make-bootstrap.sh slackware`: Slackware 15.0, BIOS, an MBR
with swap on vda1 and ext4 / on vda2, LILO in the MBR, the huge kernel with
no initrd, fstab and lilo.conf by device name) and slackware15-uefi
(`make-bootstrap.sh slackware-uefi`: UEFI without Secure Boot, GPT with the
ESP at /boot/efi, swap and XFS /, ELILO in EFI/Slackware and its fallback
copy in EFI/BOOT, the generic kernel with mkinitrd's initrd;
docs/design/slackware.md) were added on 2026-11-18 from dumps of the live
guests on chopin (run `s4`, 2026-11-15, the static bko-holt 0.2.6 built
from 039ca25, each guest under `vm-run --snapshot` with its own
vm-run-options, the image's sha256 the same before and after: `4486e177...`
and `d4a0947a...`; their provenance.tsv written by hand).  Those are the
2026-11-15 images, since rebuilt with only the CA-bundle and GPG-key fixes
of testvm/bootstrap/slackware.sh.  Theirs are the first golden plans with
Problems that come from the corpus's own disk names: Slackware names its
devices (fstab, lilo.conf's boot=, disk= and root=, elilo.conf's root=,
mkinitrd's -r), the fake rescue system's disk is sdq where the source's was
vda, and load doesn't rewrite the names (slackware.md, Decision 5), so each
plan lists six.  slackware15's sixth is the stock fstab's `/dev/fd0`
floppy line (noauto), which slackware15-uefi's plan only notes.  At boot,
slackware15's plan writes `/etc/lilo.conf.bko-holt` (lilo.conf with
`root=/dev/vda2` added to the image's append=, since lilo would record
root= as the rescue kernel's major:minor), runs `lilo -C` on it with `-t`
and then for real (the MBR and /boot/map), and removes it; nothing else is
made (no initrd).  slackware15-uefi's reruns the source's mkinitrd command
(`/boot/initrd-tree/command_line`, with `-k 5.15.19`), copies the new
`/boot/initrd.gz` over the ESP's EFI/BOOT and EFI/Slackware copies, and
makes the `Slackware` NVRAM entry for `\EFI\Slackware\elilo.efi`.
alpine325 (`make-bootstrap.sh alpine325`: alpine324's layout from Alpine
3.25.0's minirootfs; BIOS, GRUB on the MBR, / on XFS, an ext4 /boot, swap,
OpenRC; linux-lts 7.3), built on 2026-12-07, was added the next day from its
HoltTest2 run `t2h-20261207T2305-5977` on chopin, PASS, dumped by the
bko-holt 0.2.6 that run built.  Its golden plan differs from alpine324's only
in its header's source line.
gnomeos51 and gnomeos51-tpm (`make-gnomeos.sh`: GNOME OS 51.1 by its own
installer, updated once into slot B; UEFI, systemd-boot through shim in
EFI/org.gnome.os, the ESP at /boot by gpt-auto's automount, two /usr slots
of erofs on dm-verity as raw partitions, / on btrfs at its top level;
gnomeos51 without Secure Boot, gnomeos51-tpm with Secure Boot and its root
in LUKS2 sealed to its swtpm by pcrlock; docs/design/gnome-os.md), built on
2026-12-02, were added on 2026-12-09 from dumps of the live guests on
cinqcent (run `gn8`, GN8 of gnome-os.md: the debug bko-holt 0.2.6 built
from this tree at bf8e0929, each guest under `vm-run --ram` with its own
vm-run-options, gnomeos51-tpm unlocked by its TPM on a copy of its swtpm
state and variables; gnomeos51-tpm's with `--keep-luks-header vda6
--luks-header-dir /run/bko-gn8-hdr`, the header deleted in the guest after
the dump, which its warning and `written_to` name; the images' size, mtime
and inode the same before and after; their provenance.tsv written by hand,
generation `-`).  They are the first with `boot.sysupdate` and with raw
partitions in `storage.backup_sources` (`/.bko-holt/rawpart/UUID.img`, not
mounts: golden_plans.rs checks that the restore stage writes each back).
On 2026-12-12 they became HoltTest2 sources (gnome-os.md, "What
registration did"), and their dumps were replaced by GN7's HoltTest1 PASS
runs' source dumps: gnomeos51 from run `gn7b` on chopin, gnomeos51-tpm from
`gn7e` on chopin (PASS, the bko-holt 0.2.6 built from 472ebb56's holt/,
the images the same as the runs recorded; `collect-dumps.sh --sources`,
generation `-`).  Their plans changed only in the header's dump time
(plan.json also in the ESP's `used_bytes`).  Their
golden plans make the GPT exact with the empty slot's entry kept, write the
four slot partitions back from the snapshot's images with `bko-holt
raw-write`, mount the btrfs top level at / (on gnomeos51-tpm, the header
put back with `luksHeaderRestore` and opened as `root` with `--key-file`)
and the ESP at /boot, and at boot run `bko-holt gnomeos-check` and make the
`org.gnome.os` NVRAM entry for `\EFI\org.gnome.os\shimx64.efi`: no chroot,
no bootctl, no initramfs.
pearos2611 (`make-pearos.sh`: pearOS NiceC0re 2026.11, Arch-based, as its
Calamares installs it, replayed; UEFI without Secure Boot, GPT with a FAT32
ESP at /boot/efi and a LUKS1 root holding ext4, mkinitcpio's `encrypt` hook
with `/crypto_keyfile.bin` in `FILES=`, GRUB in EFI/pearOS_NiceC0re opening
the volume itself; docs/design/pearos.md), built on Chopin and published on
2026-12-12, was added the same day (os/pearos) from its first HoltTest1 run
`pear1` on cinqcent, PASS, dumped by the promoted holt-bin's bko-holt 0.2.6
(25848b09, with `boot.initramfs.encrypt_key`), the image the same as the
run recorded (generation `-`).  Its golden plan makes LUKS1 again with the
source's cipher, key size and digest iterations (`luks1-digest`), asks for
the new passphrase for the keyslot GRUB reads, and at boot adds the
restored `/crypto_keyfile.bin` as a keyslot with the temporary key, then
runs `mkinitcpio -P`, `grub-install --bootloader-id=pearOS_NiceC0re
--no-nvram` and `grub-mkconfig`, and makes the `pearOS_NiceC0re` NVRAM
entry.
kdelinux (`make-kdelinux.sh`: KDE Linux by testvm/kdelinux/install.sh from
the rescue stick, two versions, 202611240254 and 202611270255 by sysupdate;
UEFI, systemd-boot with a Type #2 UKI a version, the ESP at @system/boot by
gpt-auto, the btrfs top level holding @system, etc.mstack.v and an erofs
image file a version, simple quotas; docs/design/kde-linux.md) was added on
2026-12-12 from its HoltTest1 run `k7f` on cinqcent, PASS, dumped by the
bko-holt 0.2.6 that run used (holt-bin 0b642f729731), collected with
`--hosts chopin,cinqcent --sources` (the newest PASS of `k7e` and `k7f`).  Its
golden plan makes the btrfs with `-O ...,squota,...`, the subvolumes in path
order (a placeholder for the source's ID 262, @system/.etc.EPOCH's, deleted
before quotas are on; the restore makes that snapshot), restores the image
files, UKIs, loader.conf and /etc layers as they were, and makes the two
systemd-boot NVRAM entries: no chroot, no bootctl install, no initramfs.
steamos3 (`make-steamos.sh`: SteamOS from Valve's recovery image by its own
installer, 3.8.14 in slot A and the update to 3.9.5 in slot B, which is
booted; UEFI without Secure Boot, an NVMe disk with esp, efi-A and efi-B
(FAT), rootfs-A and rootfs-B (read-only btrfs), var-A and var-B, home; steamcl
choosing the slot; /etc an overlay on /var; docs/design/steamos.md) was added
on 2026-12-14 from its HoltTest1 run `s7b` on chopin, PASS, dumped by the
bko-holt 0.2.6 that run used. The guest is only on Chopin and Cinqcent and
never in the vm-store (Valve's EULA, Decision 13 there): collect its dump from
one of those two. The dump has the installer's filesystem labels (both efi
partitions `efi`, both var partitions `var`, FAT32); the system image's own
(`efi-A` and `efi-B`, FAT16) are in no dump: `steamos_load_plans`
(holt/src/scenarios/steamos.rs) plans them from a made-up one. Its golden plan
makes the eight partitions with their own names, types and PARTUUIDs, mounts
both slots where `storage.backup_sources` has them (golden_plans.rs checks
that the two agree), restores the boot chain as it was, checks the partsets,
boot records and each slot's GRUB against the new GPT, puts the /etc overlays'
origins back, makes the `SteamOS` NVRAM entry for steamcl.efi and, last, makes
both rootfs read-only again: no chroot, no mkinitcpio, no grub-install.
deepin25 (deepin 25's deepin-immutable, ostree-based, as deepin's installer
makes it with full-disk encryption; UEFI on an NVMe disk, GPT with a FAT32
ESP at /boot/efi, an ext4 /boot, and a LUKS2 volume holding LVM with Roota
at / and _dde_data at /persistent, both ext4; docs/design/deepin.md) was
added on 2026-12-15 from its first HoltTest2 PASS, `t2h-20261215T0027-33f7`
on cinqcent, dumped by bko-holt 0.2.6 with the source's LUKS2 header kept,
the image the same as the run recorded (generation `-`).  Like steamos3's
(step 3 below), its binary data held a disk serial: OVMF's NVMe boot entry
(`boot.efi.entries[1]`, "UEFI QEMU NVMe Ctrl SERIAL 1") carries it in the
UTF-16 description inside `load_option_hex`.  It is the first dump whose
serial redact.rs replaces there itself, with a stand-in of the same length
(9897f63a), where steamos3's was left to corpus_build's step 3; the parsed
description takes the usual `SERIAL1`.  Its golden plan puts the source's LUKS2 header
back with `luksHeaderRestore` (no luksFormat), restores the VG with
`vgcfgrestore`, restores /boot, the ESP, the deployments and their layers
verbatim, and makes the `deepin` NVRAM entry for `\EFI\deepin\shimx64.efi`:
no chroot, no update-initramfs, no update-grub, no grub-install.
mageia10-luks (`make-mageia-luks.sh`: Mageia 10 as BackShot1's
`mageia-bootstrap.sh --luks` installs it; UEFI without Secure Boot, GPT with
a 300 MiB ESP at /boot/EFI, a 1 GiB ext4 /boot of its own, ext4 / in LUKS2
(`crypt_root`) and swap; GRUB 2 without shim in EFI/mageia, one kernel,
6.18.60; docs/design/mageia.md) was added on 2026-12-26 from its first
HoltTest2 PASS, `t2h-20261226T1836-23a7` on chopin, dumped by bko-holt 0.2.6,
the image the same as the run recorded (generation `-`).  Its golden plan
makes the LUKS2 volume again with `cryptsetup luksFormat --type=luks2` and
the source's parameters and UUID, runs dracut for each kernel,
`grub2-install --target=x86_64-efi --efi-directory=/boot/EFI
--bootloader-id=mageia --no-nvram` and `grub2-mkconfig`, makes the `mageia`
NVRAM entry with efibootmgr, and closes `crypt_root`.
ultramarine45 (`make-ultramarine.sh`: Ultramarine Linux 45, KDE edition, a
Fedora 45 remix, as Anaconda's "Use entire disk" with "Encrypt" lays it out;
UEFI, GPT with a FAT32 ESP at /boot/efi, an ext4 /boot, and a LUKS2 volume
holding btrfs with the subvolumes root and home; shim and GRUB with BLS
entries, dracut, SELinux enforcing; docs/design/ultramarine.md) was added on
2026-12-26 from its first HoltTest2 PASS, `t2h-20261226T1923-f27e` on chopin,
dumped by the bko-holt 0.2.6 that run used, the image the same as the run
recorded (generation `-`).  Its golden plan makes the LUKS2 volume again with
the source's parameters and `allow-discards` flag, asking for the new
passphrase, makes the btrfs and its two subvolumes, and at boot remakes each
kernel's initramfs with `dracut --force`, runs `grub2-mkconfig` (os-prober
off), makes the `Ultramarine` NVRAM entry for `\EFI\fedora\shimx64.efi` and
labels what the boot stage wrote with `setfiles`: no grub-install.
qubes43 (`make-qubes.sh`: Qubes OS 4.3.2; UEFI, GPT with a FAT32 ESP at
/boot/efi, an ext4 /boot, and a LUKS2 volume holding the group `qubes_dom0`:
dom0's root on the thin pool root-pool, and the qubes' volumes with their
revisions, thin snapshots of each other, on vm-pool; GRUB 2 without shim, Xen;
docs/design/qubes.md) was added on 2026-12-27 from its third HoltTest1 PASS,
`qf7c` on chopin, dumped by a bko-holt 0.2.6 built from the tree, chrooted into
dom0's root in the rescuer; the image the same as the run recorded (generation
`-`).  Its golden plan makes the LUKS2 volume and the group again
(`vgcfgrestore`, `lvcreate`), restores the files, then writes 23 raw volumes
from their images, each snapshot made of its origin after the origin's own
write, and at boot remakes the initramfs with dracut and grub.cfg with
`grub2-mkconfig` (`20_linux_xen`), and makes the `Qubes OS` NVRAM entry with
efibootmgr: no grub-install.  Its `backup_sources` has
`/mnt`, the harness's 9p share that held bko-holt in the chroot, which load
doesn't mount ("The golden plans", below).
kinoite45 (`make-fedora.sh --ostree`: Fedora Kinoite 45, kinoite44's layout;
docs/design/bazzite45-aurora.md) was added on 2026-12-28 from its HoltTest1
PASS, `p3k2` on clementi, dumped by a bko-holt 0.2.6 built from 958a9cc54; the
image the same as the run recorded (generation `-`; `--vms` named the
directory it ran from, as the guest wasn't in the hosts' `vms/` yet).  Its
dump is the first here whose boot entries start with `/boot` and whose /boot
is mounted `ro`.  Its golden plan is kinoite44's but for what newer dumps say
of a FAT's geometry and time zone, a btrfs's size and an ext4's orphan file
size (`orphan_file_size=128`).
dragonfly6-uefi (`make-dragonfly.sh --uefi`: DragonFly BSD 6.4.2; UEFI, GPT
with a FAT32 ESP that no fstab line names and one DragonFly slice, whose
disklabel64 holds a UFS /boot, swap and a HAMMER2 /; holt/README.md, "DragonFly
on a GPT disk") was added on 2027-01-01 from its first HoltTest1 PASS,
`dflygpt2` on czerny, dumped by a bko-holt 0.2.6 built from 787ad7494, the
image the same as the run recorded (generation `-`).  Its golden plan writes
the GPT and the ESP's own bytes back with `write-table`, then the slice's
disklabel64 with `disklabel64 -R -B`; makes the UFS with `newfs -g 16384 -i
65536` (the source's cylinder groups and inodes) and the HAMMER2 with the PFS
ROOT; and restores the files.  The swap is the label's partition b, and needs
nothing made.  The firmware starts the ESP's `EFI/BOOT/BOOTX64.EFI`, as on
the source, which has no NVRAM entry: the plan makes none.
The others weren't collected again ("Adding a source", below).  index.tsv's `host`, `run`, `result`,
`report_time` (report.txt's mtime), `generated` (the dump's own time),
`tool_version` and `generation` (the guest's image-state generation at
collection; `-` for the guests without one) say which, and `image` whether
the guest's qcow2 still had the size, mtime and inode its run recorded
(`changed` for 34 of r4all's: debian13's, for one, kept its size and inode
and only its mtime moved, to 03:52Z on 2026-11-08, after r4all; `same` for
the eight added since).

The raw dumps hold the guests' serials, UUIDs and host names.  They stay on
chopin, in the collector's directory (by default `/bkoscratch/test2/h1-raw`,
mode 0700), and never reach the Mac or the repository.  The four added on
2026-11-10 were collected into private directories and deleted after the
build, so that default directory holds only r4all's 45 until the next full
collection.

## What was done to them

`holt/tests/corpus_build.rs` (an `#[ignore]`d test, run by hand where the
raw dumps are), for each dump:

1. `bugreport::check_plan` on the raw dump: load's plan of its redaction is
   its own, pseudonyms aside, and no identifier is left.  index.tsv's
   `check_plan_raw` is `ok:IDENTIFIERS:PLAN_LINES`, or the failure's class.
2. `redact::redact`, the dump on its own (twice: the same bytes), then its
   own leak checks on the redacted dump and on its plan
   (`Redactor::leaks`).
3. Every e-mail-shaped token in a string value becomes
   `builder-at-redacted`: redact.rs has no kind for them, and two dumps
   carry a kernel build signature (alpinebsd's and netbsd11's
   `os.kernel_version`, NetBSD's build address), as are the eight GRUB
   locale names, NAME@VARIANT with a `.mo` suffix, on elementary8's and elementary8-luks's
   ESPs.  A word of
   `os.kernel_version` or `os.kernel_release` (which redact.rs leaves as
   they are) that is a hostname redact.rs replaced becomes that hostname's
   pseudonym (dragonfly6's build signature, debian13's release tag).
   A disk's serial in a `load_option_hex` becomes its pseudonym too, at the
   same length (steamos3's: OVMF's own entry for an NVMe disk holds the
   serial in UTF-16, and redact.rs replaced it in `description` only).
   Since 9897f63a redact.rs gives it a stand-in of its own length itself
   (deepin25's), so this backstop finds nothing in a build with that
   redact.rs: steamos3's src.json, built before it, has step 3's form
   (the pseudonym filled with `_`), and a build of its raw dump today
   would have redact.rs's (filled with `x`).
   index.tsv's `scrubbed` counts all three.
4. Third-party boot code (FreeBSD's and NetBSD's boot blocks, illumos's and
   Sculpt's ESP images, MBR boot code) is replaced by a fixed filler of the
   same length (the bytes `bko-holt corpus: boot code left out, see
   holt/tests/corpus/README.md\n`, ending in a newline, repeated): every `esp_image[].b64`,
   `boot_code.image_b64`, `boot_code.code_b64` and `boot_code.gap_b64`,
   and Ubuntu Core's `boot.snapcore.boot_areas.mbr_code_b64` (the pc
   gadget's 440 bytes) and `bios_boot.image_b64` (since uc24's).  An ESP
   image's checksum (`esp_image_format.crc32`, in dumps since 2026-12-18)
   becomes the filled image's: write-table refuses an image that its checksum
   doesn't fit.
   index.tsv's `filled` lists each as `PATH=BYTES/CRC32`, the length and
   CRC-32 of its redacted bytes; `blobs` and `blob_bytes` sum them (139
   blobs, 7.7 MB decoded, in 15 dumps).  EFI load options (`load_option_hex`) and
   `first_bytes` stay: they are data, and redact.rs has redacted them.
5. The filled dump is planned against the unfilled one (`fill_plan`:
   `same` for all 61) and passes check_plan itself (`check_plan`).

Two builds of the same raw dumps give the same bytes.

### A raw dump that fails step 1

All 61 raw dumps pass check_plan.  A dump that one day fails it is still put
in the corpus (step 2's leak checks, step 5 and leakscan below still apply);
corpus_build then fails at its end, and so does `redact_dumps` over the raw
dumps.  Nothing would show that dump's golden plan is its guest's own, so
golden_plans.rs reads index.tsv and lists each such dump (and its variants)
in diff.json's `differ` with `"unverified"`, even when the plan is the same,
and HoltTest2 runs them on any plan-visible change instead of carrying them.
Check mode only logs them.

### Checked for leaks

`testvm/test2/t2lib/leakscan.py` found nothing:

- (a) patterns, on chopin and on the Mac: MAC addresses other than
  redact.rs's pseudonyms, private and link-local addresses, e-mail
  addresses, keys, the hosts' names; in every string value, every blob
  (decoded, read as latin-1 and as UTF-16LE), every plan; the Mac's run with
  the repository's git e-mail as a string too;
- (b) with both hosts' strings (the guests' passphrase files, disk serials
  and WWIDs, LAN addresses, MACs; 125 of 8 bytes or more) and each raw
  dump's own identifiers (serials, WWIDs, UUIDs as text and as bytes,
  machine-ids, GUIDs, MACs).  `collect-dumps.sh --scan` now runs (b) on each
  host against that host's own strings, which never leave it (the corpus,
  public anyway, is copied there), and the raw identifiers on chopin; a
  corpus dump without its raw twin, a torn strings line or a git without an
  e-mail is an incomplete scan, exit 2.

The three added on 2026-11-10 went through (a) and (b) the same way, 0
findings: chopin with its 66 strings and their raw dumps' identifiers,
cinqcent with its 69, and (a) again on the Mac with the git e-mail, before
they entered the working tree.  So did ubuntu26-luks, scanned from cinqcent
(chopin with its 66 strings, cinqcent with its 71 and the raw dump's
identifiers) and on the Mac, 0 findings.  So did chimera (2026-11-11), collected
on chopin into private directories that were deleted after the build: chopin
with its 78 strings and the raw dump's identifiers, cinqcent with its 82,
and the Mac with the git e-mail, 0 findings.  Its two builds gave the same
sha256.  So did kinoite44 (2026-11-11), collected on chopin into a private
directory in its RAM disk, deleted after the build: chopin with its 79 strings
and the raw dump's identifiers, cinqcent with its 83, the Mac with the git
e-mail, 0 findings, and the same sha256 from both builds.  So did chimera-uefi
and chimera-zfs (2026-11-11), collected into private directories to be
deleted after the build: chopin's and cinqcent's scans 0 findings, the Mac
with the git e-mail 0 findings, and two builds of each the same sha256.
So did gentoo (2026-11-12), built from a private directory in chopin's RAM
disk: chopin with its 83 strings and the raw dump's identifiers, cinqcent
with its 89, the Mac with the git e-mail, 0 findings, the same sha256 from
both builds.  So did gentoo-systemd (2026-11-12, the same way): chopin
with its 84 strings and the raw dump's identifiers, cinqcent with its 88,
the Mac, 0 findings, the same sha256 from both builds.  So did cachyos-zfs
(2026-11-13), built from a private directory in copland's RAM disk (Chopin
was down): copland with its 76 strings and the raw dump's identifiers,
cinqcent with its 77, the Mac with the git e-mail, 0 findings, the same
sha256 from both builds.  So did pikaos4 (2026-11-14), built from a private
directory in cinqcent's RAM disk: cinqcent with its 81 strings and the raw
dump's identifiers, chopin with its 80, the Mac with the git e-mail, 0
findings (its plan scanned too), the same sha256 from both builds.  So did
pikaos4-luks (2026-11-14, the same way, its two builds run outside the
ledger, which a queue of HoltTest1 runs held): cinqcent with its 89
strings (its console-passphrase among them) and the raw dump's identifiers,
chopin with its 90, the Mac with the git e-mail, 0 findings, its plan
scanned too, the same sha256 from both builds.  So did
anduinos2 (2026-11-14), built from a private directory in cinqcent's RAM
disk: cinqcent with its 81 strings and the raw dump's identifiers, chopin
with its 80, the Mac with the git e-mail, 0 findings (its plan scanned
too), the same sha256 from both builds.  So did neon24 (2026-11-14), built
from a private directory on chopin (/bkoscratch, its warm holt build):
chopin with its 80 strings and the raw dump's identifiers, cinqcent with
its 81, the Mac with the git e-mail, 0 findings (its plan scanned too),
the same sha256 from both builds.  So did garuda (2026-11-14), built from
a private directory on chopin (/bkoscratch, its warm holt build): chopin
with its 90 strings and the raw dump's identifiers, cinqcent with its 89,
the Mac with the git e-mail, 0 findings (its plan scanned too), the same
sha256 from both builds.  So did biglinux (2026-11-14), built from a
private directory on cinqcent (/bkoscratch/holt-warm/bl3, deleted after):
chopin with 91 of its 96 strings, cinqcent with 93 of its 97 and the raw
dump's identifiers, the Mac with the git e-mail, 0 findings (its plan
scanned too), the same sha256 from both builds.  So did freebsd15-geli (2026-11-14),
built from a private directory in chopin's RAM disk (its warm holt build
at /bkoscratch/holt-warm/geli): chopin with its 90 strings (its
console-passphrase among them) and the raw dump's identifiers, cinqcent
with its 89, the Mac with the git e-mail, 0 findings, and a check of the
src.json, index row and plan for the passphrase's bytes (as is and as
UTF-16LE): none; the same sha256 from both builds.  So did freebsd15-geli-bios and
freebsd15-geli-ufs (2026-11-17), built twice from a private directory on
chopin (/bkoscratch, its warm holt build at /bkoscratch/holt-warm/geli2):
chopin with its 143 strings and the raw dumps' identifiers, cinqcent with
its 121, the Mac with the git e-mail, 0 findings (their plans scanned
too). A separate check of the src.json files, index rows and plans looked
for both guests' passphrases, the slot-1 passphrase and p4's key file (as
they are, as UTF-16LE, in hex and in base64) and found none. Both builds
gave the same sha256.  So did kali
(2026-11-14), built from a private directory in cinqcent's RAM disk (its
warm holt build at /bkoscratch/holt-warm/kali): cinqcent with its 92
strings and the raw dump's identifiers, chopin with its 91, the Mac with
the git e-mail, 0 findings (its plan scanned too), the same sha256 from
both builds.  So did guix15 and guix15-bios (2026-11-14), built from a
private directory on chopin (/bkoscratch, its warm holt build at
/bkoscratch/holt-warm/guix) and again on cinqcent from a host-to-host copy
of the raw dumps: chopin with its 94 strings and the raw dumps'
identifiers, cinqcent with its 95, the Mac with the git e-mail, 0 findings
(their plans scanned too), the same sha256 from all three builds (src.json
`1936101...` and `c504094...`, the rows `9a3227c...`).  So did proxmox9
and proxmox9-mirror (2026-11-14), built from a private directory on chopin
(/bkoscratch, its warm holt build at /bkoscratch/holt-warm/proxmox): chopin
with its 98 strings and the raw dumps' identifiers, cinqcent with its 99,
the Mac with the git e-mail, 0 findings (their plans scanned too), the same
sha256 from both builds (src.json `8efb9b6c...` and `d0b597ea...`).  So did
vanilla3 (2026-11-14), built from a private directory on chopin
(/bkoscratch, its warm holt build at /bkoscratch/holt-warm/vanilla): chopin
with its 98 strings and the raw dump's identifiers, cinqcent with its 99,
the Mac with the git e-mail, 0 findings (its plan scanned too), the same
sha256 from both builds (src.json `a95eef1e...`).  Its first build had
one finding in (b), the raw `lvol0_pmspare` UUID that redact.rs had left
(above); it never left chopin, and the build after the fix had none.  So
did truenas25 (2026-11-14), built from a private directory on chopin
(/bkoscratch, its warm holt build at /bkoscratch/holt-warm/truenas):
chopin with 98 of its 103 strings and the raw dump's identifiers, cinqcent
with 100 of its 106, the Mac with the git e-mail, 0 findings (its plan
scanned too), and a check of the src.json and index row for its
admin-password's bytes (as is and as UTF-16LE): none; the same sha256 from
both builds (src.json `0b5f0b6f...`).  So did void-zbm (2026-11-14), built
from a private directory on chopin (/bkoscratch, its warm holt build at
/bkoscratch/holt-warm/zbm): chopin with 101 of its 106 strings and the raw
dump's identifiers, the Mac with the git e-mail, 0 findings (its plan
scanned too), the same sha256 from both builds (src.json `7c1de82a...`).
Cinqcent's scan with its own strings came later (2026-11-15, from
chopin with `--hosts cinqcent`): 116 strings, 0 findings.  So did leap16
(2026-11-14), built from a private directory on chopin (/bkoscratch, its
warm holt build at /bkoscratch/holt-warm/l16-opensuse): chopin with its
101 strings and the raw dump's identifiers, cinqcent with its 106, the Mac
with the git e-mail, 0 findings (its plan scanned too), the same sha256
from both builds (src.json `23a09f8e...`).  Its first build stopped at check_plan's leak
check, which isn't a leak: the warm build's directory was named after the
guest, whose host name is `leap16`, and check_plan's plan holds the test
binary's path (golden_plans.rs names it `bko-holt`; check_plan doesn't).  So did
microos (2026-11-14), built from a private directory on chopin
(/bkoscratch/m3, its warm holt build at /bkoscratch/holt-warm/m3-microos):
chopin with its 101 strings and the raw dump's identifiers, cinqcent with
its 106, the Mac with the git e-mail, 0 findings (its plan scanned too),
the same sha256 from both builds (src.json `6d605e1f...`, plan.txt
`a8e87cb3...`).  Its first builds had one finding in (b), the protective
MBR's signature (above); they never left chopin, and the builds after the
fix had none.  So did solus49 (2026-11-14), built from a private directory
on chopin (/bkoscratch, its warm holt build at /bkoscratch/holt-warm/solus):
chopin with 101 of its 106 strings and the raw dump's identifiers, cinqcent
with 106 of its 112, the Mac with the git e-mail, 0 findings (its plan
scanned too), the same sha256 from both builds (src.json `89c50dd1...`,
the row `9022931f...`).  So did uc24 and uc24-fde (2026-11-15), built from a
private directory on chopin (/bkoscratch, its warm holt build at
/bkoscratch/holt-warm/uc-u7) from a host-to-host copy of the raw dumps from
copland: chopin with 107 of its 112 strings and the raw dumps' identifiers,
cinqcent with 110 of its 116, copland with 86 of its 91, the Mac with the
git e-mail, 0 findings (their plans scanned too), and a check on chopin of
the src.json files, the rows and the plans for uc24-fde's recovery key (as
typed, as its 40 digits, each 5-digit group, and its 16 key bytes raw, in
hex and in base64; as is and as UTF-16LE) and for any recovery-key-shaped
string (eight dashed groups of five digits): none; the same sha256 from
both builds (src.json `f6654a89...` and `0f0883f7...`).  So did elementary8 and elementary8-luks (2026-11-15), built
from a private directory on chopin (/bkoscratch/elem-holt, its warm holt
build at /bkoscratch/holt-warm/elementary): chopin with 109 of its 114
strings (elementary8-luks's console-passphrase among them) and the raw
dumps' identifiers, cinqcent with 110 of its 116, the Mac with the git
e-mail, 0 findings (their plans scanned too), the same sha256 from both
builds (src.json `44ab47f9...` and `1b38135b...`, the rows `ccfea5b7...`).
So did hardenedbsd15-zfs (2026-11-15), built from a private directory on
chopin (its warm holt build at /bkoscratch/holt-warm/hbsdzfs): chopin with
its 110 strings and the raw dump's identifiers, cinqcent with its 116, the
Mac with the git e-mail, 0 findings (its plan scanned too), the same sha256
from both builds (src.json `8aab1604...`, and index.tsv).  So did
bs1-ubuntu2610-zfsenc (2026-11-18), built from a private directory on
chopin (/bkoscratch/holt-warm/zfsenc, its warm holt build there): chopin
with 113 of its 118 strings and the raw dump's identifiers, cinqcent with
116 of its 122, the Mac with the git e-mail, 0 findings (its plan scanned
too), the same sha256 from both builds (src.json `db660138...`).  So did void-zbm-enc (2026-11-16), built
from a private directory in chopin's RAM disk (its warm holt build at
/bkoscratch/holt-warm/zbm): chopin with 134 of its 139 strings (its
zfs-passphrase among them) and the raw dump's identifiers, cinqcent with
110 of its 116, the Mac with the git e-mail, 0 findings (its plan scanned
too), and a check on chopin of the src.json, the index row and the plan
for the passphrase's bytes (as is, as UTF-16LE and in hex): none; the same
sha256 from both builds (src.json `fff7adb5...`, the row `4389b276...`).
So did ubuntu24-uefi and ubuntu24-luks (2026-11-17), built from a private
directory on chopin (/bkoscratch, its warm holt build at
/bkoscratch/holt-warm/u24): chopin with 110 of its 115 strings
(ubuntu24-luks's console-passphrase among them) and the raw dumps'
identifiers, cinqcent with 111 of its 117, the Mac with the git e-mail, 0
findings (their plans scanned too), the same sha256 from both builds
(src.json `adbecc72...` and `9cffbfc9...`, index.tsv `1a433419...`).  So did slackware15 and slackware15-uefi (2026-11-18), built from a
private directory on chopin (/bkoscratch, the warm holt build at
/bkoscratch/holt-warm/slackware): chopin with 111 of its 116 strings and
the raw dumps' identifiers, cinqcent with 115 of its 121, the Mac with the
git e-mail, 0 findings (their plans scanned too), the same sha256 from both
builds (src.json `4650fa0f...` and `4adb565c...`, index.tsv `5025f770...`).
So did bs1-slackware-current (2026-11-22), built twice from a private
directory on cinqcent (/bkoscratch/holt-warm/slk-current-raw, deleted
after; the warm holt build beside it at /bkoscratch/holt-warm/slk-current):
cinqcent with 115 of its 121 strings and the raw dump's identifiers, chopin
with 112 of its 117, the Mac with the git e-mail, 0 findings (its plan
scanned too), and a check of the src.json for the machine's disk serial,
NIC MAC, machine-id, DMI UUID, partition UUIDs and host name: none; the same
sha256 from both builds (src.json `ea6d6111...`).  The first two builds,
before redact.rs's MAC() fix, had the NIC's MAC in two load options, which
none of the scans flagged (no host string names it, and the raw dump's
identifiers didn't either); they never left cinqcent.  So did guix15-luks
(2026-11-24), built twice from a private directory on chopin
(/bkoscratch/glk-corpus-raw, the holt build in /mnt/bko-ram): chopin with
115 of its 120 strings (the guest's console-passphrase among them) and the
raw dump's identifiers, cinqcent with 116 of its 121, the Mac with the git
e-mail, 0 findings (its plan scanned too), the same sha256 from both builds
(src.json `8353b2cf...`).  So did guix15-lvm and guix15-zfs (2026-12-02),
built twice from a private directory on czerny
(/bkoscratch/holt-warm/gxreg-raw, its warm holt build of HEAD's holt/ at
/bkoscratch/holt-warm/gxreg): czerny with 116 of its 121 strings and the
raw dumps' identifiers, chopin with 125 of its 130, cinqcent with 124 of
its 129, cage with 116 of its 121, choubox with 93 of its 97, the Mac with
the git e-mail, 0 findings (their plans scanned too), and a check on czerny
of both src.json for guix15-lvm's and guix15-luks's console-passphrase:
none; the same sha256 from both builds (src.json `9691ec11...` and
`ff5ea8db...`, index.tsv `d70aed33...`).  So did pclinuxos and
pclinuxos-bios (2026-12-02), collected and built twice from a private
directory on chopin (/bkoscratch/pclos-pc6, the holt build in its RAM disk):
chopin with 125 of its 130 strings and the raw dumps' identifiers, cinqcent
with 126 of its 131, copland with 121 of its 126, cage with 118 of its 123,
czerny with 116 of its 121, choubox with 94 of its 98, the Mac with the git
e-mail, 0 findings (their plans scanned on the Mac too); the same sha256 from
both builds (src.json `deee1d02...` and `d9b9960d...`, index.tsv
`10fd27fc...`).  So did oi2610, omnios60 and omnios60-mirror (2026-12-03),
collected with `--records` naming only the runs above and built twice from
a private directory on chopin (/bkoscratch/oi-fo3-s4, the holt build in its
RAM disk): chopin with 126 of its 131 strings and the raw dumps'
identifiers, cinqcent with 127 of its 132, cage with 118 of its 123, czerny
with 116 of its 121, choubox with 94 of its 98 (copland was out of reach),
the Mac with the git e-mail, 0 findings.  Outside the boot code, only UUIDs
(the boot environments' among them, in the properties and in `beadm list`),
GUIDs and hostnames had been replaced; the BEs' names stay, release names
and dates that identify no machine.  The same sha256 from both builds
(src.json `74ee9a50...`, `83f8e2b7...` and
`2fa9b2e2...`, the rows' index.tsv `8dda98a3...`).
So did mageia10 (2026-12-03), built twice from a private
directory on chopin (/bkoscratch/mga-f17-raw, the holt build in its RAM
disk): chopin with 126 of its 131 strings and the raw dump's identifiers,
cinqcent with 127 of its 132, cage with 118 of its 123, czerny with 116 of
its 121, choubox with 94 of its 98 (copland was down), the Mac with the git
e-mail, 0 findings (its plans scanned too); the same sha256 from both builds
(src.json `4642297a...`, index.tsv `717d4fd0...`).
So did sculpt2610 (2026-12-03), collected and built twice from a private
directory on chopin (/bkoscratch/sc-corp, the holt build in its RAM disk):
chopin with 129 of its 134 strings and the raw dump's identifiers, cinqcent
with 130 of its 135, copland with 123 of its 128, cage with 120 of its 125,
czerny with 118 of its 123, choubox with 96 of its 100, the Mac with the git
e-mail, 0 findings (its plans scanned too); the same sha256 from both builds
(src.json `ea3317b6...`, the row's index.tsv `20326c8c...`).
So did alpine325 (2026-12-08), collected and built twice from a private
directory on chopin (/bkoscratch/c325, the holt build in its RAM disk):
chopin with 132 of its 137 strings and the raw dump's identifiers, cinqcent
with 133 of its 138, copland, cage and czerny with 127 of their 132, choubox
with 105 of its 109, the Mac with the git e-mail, 0 findings (its plans
scanned on the Mac too); the same sha256 from both
builds (src.json `7fcf313e...`, the row's index.tsv `806c3dab...`).
So did gnomeos51 and gnomeos51-tpm (2026-12-09), built twice from a
private directory on cinqcent (/bkoscratch/linux-og-gn8, its warm holt
build at /bkoscratch/holt-warm/linux-og-gn8): chopin and cinqcent with 133
of their 138 strings (cinqcent with the raw dumps' identifiers too),
copland, cage and czerny with 127 of their 132, choubox with 106 of its
110, Bigfoot (the controller) with the git e-mail, 0 findings (their plans
scanned too), and a check on cinqcent of the src.json files and plans for
gnomeos51-tpm's recovery key (as typed, without its dashes, in capitals,
each of its eight groups, and as UTF-16LE) and for any modhex
recovery-key-shaped string (eight dashed groups of eight): none; the same
sha256 from both builds (src.json `64322185...` and `205dcbc2...`, the
rows' index.tsv `caf6897f...`).  Their first scans had 112 findings, all
of one kind: sysupdate's match patterns (`gnomeos_@v` with an `.efi` suffix and the like)
taken for e-mail addresses; leakscan.py and corpus_build's step 3 now
leave a match pattern whose every `@` is a sysupdate specifier alone, at
that JSON path only (`boot.sysupdate.transfers[].{source,target}.match_pattern[]`).
Their GN7 PASS dumps (2026-12-12) were collected and built twice the same
way, from a private directory on cinqcent (/bkoscratch/linux-og-gnreg, the
warm holt build at /bkoscratch/holt-warm/linux-og-gnreg): chopin with 140
of its 145 strings, cinqcent with 142 of its 147 and the raw dumps'
identifiers, copland with 127 of its 132, cage and czerny with 129 of
their 134, choubox with 108 of its 112, Bigfoot with the git e-mail, 0
findings (their plans scanned too), and the recovery-key check on cinqcent
again: none; the same sha256 from both builds (src.json `f2d2618f...` and
`b313bbfa...`, the rows' index.tsv `f8dc35b5...`).
So did kdelinux (2026-12-12), collected and built twice from a private
directory on Bigfoot (the linux-og controller, a farm host: the raw dump
never left the farm, and was deleted after the build): Bigfoot with 32 of its
39 strings and the raw dump's identifiers, and with the git e-mail, 0
findings (its plans scanned too); the same sha256 from both builds (src.json
`b29ceb3e...`, the row's index.tsv `5200f9f1...`).  The other hosts' strings
(collect-dumps.sh --scan on chopin, cinqcent and the small hosts) were not
scanned: that session ran nothing on the farm.  Its plan.json was blessed on
aarch64 and its `here.arch` set back to `x86_64` by hand, as every other
plan.json has it (plan_json.rs's check passes only on x86_64 hosts).
So did steamos3 (2026-12-14), collected and built twice in a private
directory on cinqcent (/bkoscratch/linux-og-steamos-s8, deleted after the
build): chopin with 143 of its 148 strings, cinqcent with 143 of its 148 and
the raw dump's identifiers, copland with 127 of its 132, cage and czerny with
129 of their 134, clementi with 131 of its 136, Bigfoot (the controller) with
the git e-mail, 0 findings (its plans scanned too); the same sha256 from both
builds (src.json `6a00dcc8...`, index.tsv `66cf828e...`).  Its first build
had 1 finding, the disk's serial in UTF-16 in a `load_option_hex`: step 3
replaces it since.

So did tinyhat64 (2026-12-08; Tiny Hat 1.0.9, docs/design/tinyhat.md TH7),
collected from HoltTest1 run `th9reg` on chopin (PASS, bko-holt 0.2.6, the
image the same as the run recorded) and built twice from a private directory
on chopin (/bkoscratch/th7-raw, the holt build in its RAM disk): chopin with
133 of its 138 strings and the raw dump's identifiers, cinqcent with 133 of
its 138, copland, cage and czerny with 127 of their 132, choubox with 106 of
its 110, the Mac with the git e-mail, 0 findings; the same sha256 from both
builds (src.json `580d5c5e...`, index.tsv `944a831b...`).  Its `fill_plan`
differs (the MBR code's filler, 440 bytes, is no GRUB boot code, which load's
Tiny Hat arm checks).  Its golden plan has `+bigger` (1 GiB, as every
`+bigger` here; HoltTest1's cell c is 4 GiB) and no `+smaller` plan
(golden_plans.rs has none; the plan.json is `bko-holt load --json`'s).  The
`/ mounted` invariant (holt/tests/common/invariants.rs) knows Tiny Hat: no
`/` of its own, THDATA at /persist, TINYHAT at /run/tinyhat/boot, the ESP at
/run/tinyhat/esp.

So did deepin25 (2026-12-15), collected and built twice from a private
directory on cinqcent (~/backotter-work/deepin-corpus, mode 0700, the holt
build in its RAM disk, all deleted after the build): chopin with 144 of its
149 strings, cinqcent with 143 of its 148 and the raw dump's identifiers,
copland with 127 of its 132, cage and czerny with 129 of their 134,
clementi with 131 of its 136, the Mac with the git e-mail, 0 findings (its
plans scanned on the Mac too); the same sha256 from both builds (src.json
`f50ab926...`, index.tsv `3fbf4ecc...`), 29 identifiers, a plan of 256
lines, check_plan ok, nothing scrubbed or filled.  Its first collection, on
2026-12-15 before 9897f63a, failed the scan on cinqcent only: the serial
in `load_option_hex` (above).  `golden_plans` report: only deepin25
differs (new), no invariant broken; plan.txt and plan.json blessed on
cinqcent, no other guest's files changed.

So did mageia10-luks (2026-12-26), collected and built twice from a private
directory on chopin (/bkoscratch/linux-og-mga-corpus, mode 0700, deleted
after the build; the warm holt build at /bkoscratch/holt-warm/linux-og-mga):
chopin with 157 of its 162 strings and the raw dump's identifiers, cinqcent
with 151 of its 156, copland with 131 of its 136, cage with 127 of its 132,
czerny with 129 of its 134, clementi with 133 of its 138, Bigfoot (the
controller) with the git e-mail, 0 findings (its plans scanned too); the same
sha256 from both builds (src.json `6c2fbc6b...`, index.tsv `4642b6d3...`),
19 identifiers, a plan of 157 lines, check_plan ok, nothing scrubbed or
filled.  `golden_plans` report: only mageia10-luks differs (new), no
invariant broken; plan.txt and plan.json blessed on chopin, no other guest's
files changed.

So did ultramarine45 (2026-12-26), collected and built twice from a private
directory on chopin (~/backotter-work/um45-corpus-priv, mode 0700, the holt
build in its RAM disk, all deleted after the build): chopin with 157 of its
162 strings and the raw dump's identifiers, cinqcent with 151 of its 156,
copland with 132 of its 137, cage with 128 of its 133, czerny with 129 of
its 134, clementi with 133 of its 138, Bigfoot (the controller) with the git
e-mail, 0 findings (its plans scanned too, on all seven); the same sha256
from both builds (src.json `f9d1c50a...`, index.tsv `34e6289d...`), 21
identifiers, a plan of 142 lines, check_plan ok, nothing scrubbed or filled.
`golden_plans` report: only ultramarine45 differs (new), no invariant
broken; plan.txt and plan.json blessed on chopin, no other guest's files
changed.

So did qubes43 (2026-12-27), collected and built twice from a private
directory on chopin (/bkoscratch/linux-og-q43corp, mode 0700, the holt build
in its RAM disk, all deleted after the build): chopin with 157 of its 162
strings and the raw dump's identifiers, cinqcent with 153 of its 158, copland
with 131 of its 136, cage with 129 of its 134, czerny with 131 of its 136,
clementi with 135 of its 140, Bigfoot (the controller) with the git e-mail, 0
findings (its plans scanned too, on all seven); the same sha256 from both
builds (src.json `c31fa22e...`, index.tsv `e9c041d5...`), 64 identifiers, a
plan of 305 lines, check_plan ok, nothing scrubbed or filled.  `golden_plans`
report: only qubes43 differs (new), no invariant broken; plan.txt and
plan.json blessed on chopin, no other guest's files changed.

So did kinoite45 (2026-12-28), collected from clementi and built twice in a
private directory on chopin (mode 0700, the holt build in its RAM disk, all
deleted after the build): chopin with 158 of its 163 strings and the raw dump's
identifiers, cinqcent with 155 of its 160, copland with 133 of its 138, cage
with 131 of its 136, czerny with 134 of its 139, clementi with 137 of its 142,
the Mac with the git e-mail, 0 findings; the same sha256 from both builds
(src.json `323e69dd...`, index.tsv `ecdaa7b9...`), 20 identifiers, a plan of
162 lines, check_plan ok, nothing scrubbed or filled.  `golden_plans` report:
only kinoite45 differs (new), no invariant broken; plan.txt and plan.json
blessed on chopin, no other guest's files changed.

So did dragonfly6-uefi (2027-01-01), collected from czerny and built twice in
a private directory on chopin (mode 0700, the holt build in its RAM disk, all
deleted after the build): chopin with 158 of its 163 strings and the raw
dump's identifiers, cinqcent with 155 of its 160, copland with 134 of its 139,
cage with 132 of its 137, czerny with 134 of its 139, clementi with 138 of its
143, the Mac with the git e-mail, 0 findings (its plans scanned too, on all
seven); the same sha256 from both builds (src.json `0f3db352...`, index.tsv
`3c260b3b...`), 11 identifiers, a plan of 87 lines, check_plan ok, one string
scrubbed (the kernel's build signature), 8 blobs filled (the ESP's image,
27,136 bytes).  It is the first dump here whose ESP image has a checksum
(`esp_image_format`): the first build kept the source's, which the filler
doesn't have, so `golden_plans` report said that the partition table couldn't
be written; corpus_build gives the filled image its own since ("What was done
to them", step 4).  `golden_plans` report after that: only dragonfly6-uefi
differs (new), no invariant broken; plan.txt and plan.json blessed on chopin,
no other guest's files changed.

## The golden plans

Each dump is planned as check_plan plans it, through holt's public API
only (holt/tests/common/mod.rs): a fake rescue system with a blank disk
`sdq`, `sdr`, ... of each dumped disk's size (1 GiB more for `+bigger`),
`--map NAME=TARGET`, `--repo /srv/bko-repo`, a rustic-bko that says it is
BackOtter's, every tool the plan asks for installed.  Unlike check_plan it
maps no RAM disk or ZFS volume (alpine324's 16 RAM disks would each be a
Problem), installs load's own binary where it runs from, and names it
`bko-holt` in the plan, which would otherwise hold the test binary's path.
A ZFS encryption root with a passphrase gets `--key-file NAME=/srv/bko-keys/NAME`,
and each LUKS2 header the dump kept (`storage.luks_headers`, uc24-fde's two)
`--key-file LABEL=/srv/bko-keys/LABEL` by its LUKS label, where a real load
gives the recovery key's bytes (`bko-holt recovery-key-file`): fixed test
paths, never a real key.  Load
restores a kept header from the file dump wrote and checks it by its
SHA-256, and the corpus holds no header, so the fake rescue system has a
test file for each (a line naming it), given with `--luks-header-dir` and
named `/srv/bko-luks-headers` in the plan, and the dump planned has their
SHA-256 in place of the real headers' (in memory only: src.json keeps the
dump's).
All 86 plans exit 0, without Problems.  They are Linux's plans (load's
run directory is /run/bko-holt there, /var/run/bko-holt elsewhere): run
golden_plans.rs on a Linux host.

Each plan must keep five invariants: / mounted (on Ubuntu Core, which has
none, its four run-mode roots at /mnt/bko-target/run/mnt); every fstab mount on a
dumped device or filesystem planned (or named in a Note); the archiver
found; the disks of every ZFS pool, md array, LVM volume group and
multi-device btrfs named by the command making it; the disk IDs
round-tripped (an MBR's signature and a GPT's GUIDs in sfdisk's input, and
for the tables load writes itself, `load::writetable::plan`'s bytes read
back by `parttable`).  golden_plans.rs's header says how each is checked;
each has a synthetic negative test there (`golden_invariant_*`).

One more check ties `dump` to load (docs/design/bazzite.md, decision 4):
`golden_backup_sources_are_loads_mounts` plans every dump that has
`storage.backup_sources` (the tree BackShot1 backs up, which `dump` writes
since Bazzite's B2) and fails unless its paths are exactly the mount points
the plan's mount stage mounts at /mnt/bko-target (a `zfs mount` counts by its
dataset's mountpoint).  Load builds its tree from fstab, `dump` from the
running mounts, so this holds the two rules together.  The older dumps have
no `backup_sources` and are passed over; kinoite44's, kinoite45's,
chimera-uefi's, chimera-zfs's, gentoo's and gentoo-systemd's have it, and so do oi2610's,
omnios60's and omnios60-mirror's, with illumos' inactive boot environments
(`golden_backup_sources_of_illumos_bes`).  A folder that a VM's host shares
(9p or virtiofs, on no device, in no fstab entry) is passed over: qubes43's
/mnt, bound there by ht1-offline.sh, not the source's.
`golden_backup_sources_check` is its synthetic test.

```
cd holt
cargo test --test golden_plans                                     # check: any difference fails
BKO_HOLT_GOLDEN=report BKO_HOLT_PLANS_OUT=DIR cargo test --test golden_plans -- --nocapture
                                                                   # DIR/NAME.plan and DIR/diff.json; only invariants fail
BKO_HOLT_GOLDEN=bless cargo test --test golden_plans -- --nocapture
                                                                   # rewrite the plans that differ, unless an invariant fails
```

diff.json is `{"v":1, "corpus":61, "plans":64, "planned":[NAME...],
"sources":62, "differ":{NAME:{"stages":[...], "lines_changed":N[, "new":true]
[, "unplanned":WHY][, "unverified":CHECK_PLAN_RAW]}}, "invariants":{NAME:[...]},
"invariants_skipped":{NAME:[...]}}`; `stages` are the plan's sections that
changed (header, partition, assemble, format, mount, restore, boot, close,
trailer), as `testvm/test2/t2lib/plandiff.py` splits them.

The corpus must hold together in every mode: a directory with a plan but no
src.json, a `plan+VARIANT.txt` that variants.txt doesn't list, or variant
plans without a variants.txt fail the test.  Where
`testvm/test2/classes.json` is beside holt/ (a checkout or a private copy),
every HoltTest2 source (holt.families, holt.no_family) needs a dump here and
every `holt.variants.bigger` guest a `plan+bigger.txt`; a cell without one is
a difference, `"unplanned"` in diff.json, so it runs instead of being
carried.  `testvm/test2/tests/test_plandiff.py` checks the same lists on the
Mac.  Every test in golden_plans.rs
is named `golden_*`, and GateTest2 runs the rest of holt's tests with
`cargo test -- --skip golden_`.

After a change to load: run `report`, read the plans that differ, and
`bless` them in the same commit as the change.  HoltTest2 then runs the
guests whose plans changed.

## Rebuilding it

On chopin, as m, from the root of a private copy of the tree, with the Rust
build in a reserved RAM directory (NAME, yours).  RAW and OUT are absolute
paths: cmp-run.sh changes to ~/backotter-work, and cargo test runs in holt/.

```
testvm/test2/h1/collect-dumps.sh --out RAW         # default T2_HOST_ROOT/h1-raw
~/backotter-work/cmp-run.sh --reserve 2 4 env RUSTUP_TOOLCHAIN=1.95.0 CARGO_TARGET_DIR=/mnt/bko-ram/NAME/target \
    BKO_HOLT_CORPUS_RAW=RAW BKO_HOLT_CORPUS_OUT=OUT ~/.cargo/bin/cargo test \
    --manifest-path "$PWD/holt/Cargo.toml" --test corpus_build -- --ignored --nocapture
                                                   # twice, into two OUTs: the same sha256s
testvm/test2/h1/collect-dumps.sh --scan OUT --out RAW
                                                   # leakscan (a) and (b) on each host: 0 findings
rm -rf /mnt/bko-ram/NAME
```

Then copy OUT's `GUEST/src.json` and `index.tsv` to a staging directory on
the Mac, outside the repository, and scan it there first:
`leakscan.py scan --git-email . STAGING` must give 0 findings and exit 0.
Only then copy them into holt/tests/corpus (corpus_build refuses an OUT
that holds dumps it doesn't make, so build into an empty one), and bless
the plans.  A corpus dump never enters the working tree with a finding, and
a plan is never blessed with a broken invariant.  The corpus is 12.5 MB (61
dumps of 3 KB to 3.3 MB, the 64 plans 0.5 MB); 15 MB is its budget.

### Adding a source

A new guest doesn't need the others collected again.  It must already be
one of classes.json's HoltTest2 sources: otherwise golden_plans.rs only
notes it, and test_plandiff.py fails.
RAW and OUT here are new, private directories: never the default RAW,
because a collection removes every dump that isn't one of its sources.
Both absolute, and run from the copy's root, as above.

```
printf '%s\n' GUEST... > SOURCES
testvm/test2/h1/collect-dumps.sh --sources SOURCES --out RAW
~/backotter-work/cmp-run.sh --reserve 2 4 env RUSTUP_TOOLCHAIN=1.95.0 CARGO_TARGET_DIR=/mnt/bko-ram/NAME/target \
    BKO_HOLT_CORPUS_RAW=RAW BKO_HOLT_CORPUS_OUT=OUT ~/.cargo/bin/cargo test \
    --manifest-path "$PWD/holt/Cargo.toml" --test corpus_build -- --ignored --nocapture
                                                   # twice, into two OUTs: the same sha256s
testvm/test2/h1/collect-dumps.sh --scan OUT --out RAW
                                                   # 0 findings on each host
rm -rf /mnt/bko-ram/NAME
```

Scan OUT on the Mac as above.  Then copy OUT's `GUEST/src.json` in, merge
the rows of OUT's index.tsv into index.tsv in guest order (the columns are
the same), and check the merge, because golden_plans.rs doesn't notice a
dump with no row.  From holt/tests/corpus this must print nothing:

```
diff <(tail -n +2 index.tsv | cut -f1) <(for d in */src.json; do echo "${d%/src.json}"; done | LC_ALL=C sort)
```

Then run `report`.  `differ` must name only the new guests, each
with `"new":true`, and `invariants` must be empty.  Then `bless`, check
that no other guest's files changed, and run the plain check.  Delete RAW
and OUT, and `/mnt/bko-ram/NAME` if `report` or `bless` built there again.
`collect-dumps.sh --scan` over the whole corpus needs every
dump's raw twin, so it needs a full collection first.
