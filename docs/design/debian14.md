# Debian 14 "forky" (testing): bootstrap and BackShot1

Status 2026-12-15: the QEMU rehearsal of the bootstrap
(`testvm/realworld/debian14-bootstrap.sh`, `debian14-bootstrap-qemu.sh`)
PASSED on cinqcent at its third run (install and teardown, typed boot,
bs1-adopt twice, drive and no-drive unlock; the first two runs failed on the
rescue's missing wget and on the missing systemd-cryptsetup package).
forky's os-release was read there (assumption 1). bko-holt's support is in
(`holt/src/osrel.rs` row and `debian_forky`, load's layout check, the
`debian14` scenario), and its adversarial review (High, Opus) found nothing
blocking (its fixes: 2d03f9a2). Branch `os/debian14`. Next on the gate
(docs/os-branches.md): HoltTest and the fsmeta/judge comparison.

## Source

| | |
|---|---|
| File | `debian-testing-amd64-netinst.iso` |
| From | <https://cdimage.debian.org/images/weekly-builds/amd64/iso-cd/> |
| Build | weekly, 2026-12-14 |
| Size | 976224256 bytes |
| SHA-256 | `99c06320d9d3cf4ffb3105511d58690a4c993644877e21233e317aef3191113a` |

The weekly builds are replaced each week, so the file is kept on the build
hosts. Its sha256 is checked against Debian's signed `SHA256SUMS` when it is
fetched; the bootstrap pins it (size and sha256).
`DEBIAN14_ISO_SHA256=SUM` makes the bootstrap (and the rehearsal, which
passes it on) take another weekly build; the size is then not checked.
The bootstrap also requires `.disk/info` to name a forky amd64 NETINST and
`dists/forky/Release` to say `Codename: forky`.

## The installer's layout

What d-i makes with manual partitioning on a GPT disk under UEFI, with
"physical volume for encryption" on p3-p5 and Secure Boot off:

| Part | Size | Holds | Mount | fstab options |
|---|---|---|---|---|
| p1 | 512 MiB at 1 MiB | ESP, FAT32 | `/boot/efi` | `umask=0077 0 1` |
| p2 | 1 GiB | ext4 (plain) | `/boot` | `defaults 0 2` |
| p3 | 40% of the middle | LUKS2 `<p3>_crypt`, XFS | `/` | `defaults 0 0` |
| p4 | 30% of the middle | LUKS2 `<p4>_crypt`, btrfs | `/home` | `defaults 0 0` |
| p5 | the rest | LUKS2 `<p5>_crypt`, ZFS pool `tank` | `/tank` | (zfs-mount) |
| p6 | 4 GiB, the last MiB left free | swap (plain) | | `sw 0 0` |

"The middle" is what lies between p2 and p6; the bootstrap wants at least
24 GiB of it. fstab names every file system by UUID, with d-i's
"was on ... during installation" comments. The mapping names are
partman-crypto's (`nvme0n1p3_crypt`). LUKS2 takes cryptsetup's defaults.
initramfs-tools' `conf.d/resume` says `RESUME=UUID=<swap>`.

- **Packages.** debootstrap's base from the ISO, then from deb.debian.org
  forky (main, contrib, non-free-firmware; `forky-security` and
  `forky-updates` when the mirror has them): linux-image-amd64 and its
  headers, cryptsetup-initramfs, systemd-cryptsetup (its own package
  since trixie, and nothing pulls it in: without its generator crypttab's
  key-file volumes never open, `/home` times out and the boot stops in
  emergency mode; rehearsal 2 found this), xfsprogs, btrfs-progs,
  grub-efi-amd64, grub-efi-amd64-signed, shim-signed, zfs-dkms,
  zfsutils-linux, the CPU's microcode, locales, console-setup, ifupdown
  with a DHCP client, sudo, task-ssh-server, and every `Priority:
  standard` package (tasksel's standard task). avahi-daemon and
  libnss-mdns for `HOSTNAME.local`.
- **GRUB.** `grub-install --target=x86_64-efi --efi-directory=/boot/efi
  --bootloader-id=debian`, then `update-grub`. shim, the signed GRUB, mm and
  the stub are in `EFI/debian`, and the NVRAM entry `debian` names
  `shimx64.efi`. No `EFI/BOOT` copy (d-i's default answer). No
  `GRUB_ENABLE_CRYPTODISK`, because `/boot` is plain. The command line is the
  stock `quiet`.
- **ZFS.** zfs-dkms builds the module for the target's kernel in the
  chroot. The pool is created by the rescue's OpenZFS (`zpool create -R`,
  default properties), limited to forky's feature set
  (`compatibility=openzfs-X.Y-linux`) when the rescue's OpenZFS is newer.
  Its cache file goes to `/etc/zfs/zpool.cache` before the export, so
  `zfs-import-cache.service` imports it after `cryptsetup.target`. No
  zfs-initramfs: it is a data pool.
- **Users.** `tester`, as d-i's user-setup makes it when the root password
  is left empty: root locked, the user in sudo and user-setup's default
  groups. The random password is in `/root/tester-password` (mode 600).
  en_US.UTF-8, Europe/Paris, US keyboard.
- **Network.** netcfg's `/etc/network/interfaces`: DHCP on the interface
  the rescue's default route uses.
- **For BackShot1.** Root logs in by key only, with the fixed host key.

## Decisions

- **debootstrap, not d-i's own run.** d-i can't run unattended from the
  rescue. Its steps are replayed with Debian's tools instead.
  base-installer's debootstrap is the ISO's own `debootstrap-udeb`, with the
  ISO's pool as the mirror. If the ISO has none, the bootstrap falls back to
  the d-i initrd's copy, then the rescue's. The ISO's `Release` is the CD's
  and is not signed by the archive, so debootstrap runs `--no-check-gpg`.
  The ISO's sha256 is the trust there. apt then checks deb.debian.org
  against the `debian-archive-keyring` that debootstrap installed.
- **One prompt.** The initramfs (cryptroot) asks for the root's
  passphrase; crypttab's key field is `none`, as d-i writes it. `/home`'s
  and tank's volumes each get a second key slot with a key file,
  `/etc/cryptsetup-keys.d/<name>_crypt.key` (512 random bytes, mode 400).
  The key file is on the encrypted root and crypttab names it.
  systemd-cryptsetup opens those volumes after the root, so nobody types
  twice.
  - No key file goes in the initramfs: `/boot` is plain, so it would lie
    in the clear. The bootstrap checks that the initramfs has none.
  - This differs from the Q4OS and Peppermint scripts. There `/boot` is
    inside LUKS and GRUB asks first.
- **Tools.** The rescue's sfdisk, cryptsetup, mkfs.\* and zpool make the
  disk, in partman's layout. d-i's udebs are not used for this.
- **Left out.** os-prober (it would list the stick), installation-report
  and popcon. `policy-rc.d` stops services from starting in the chroot; it
  is removed at the end.

## Which os-release is Debian 14

bko-holt (`holt/src/osrel.rs`) takes Debian 14 two ways:

- **Released:** `ID=debian`, `VERSION_ID="14"` (a point release by its
  major), by the `SUPPORTED` row.
- **Testing:** `ID=debian`, no `VERSION_ID`, `VERSION_CODENAME=forky`
  (`debian_forky`), at dump and in load's layout check.

Testing and unstable share base-files, so during forky's cycle sid's
os-release is the same file, "forky/sid" included; Debian never writes
`VERSION_CODENAME=sid`. Nothing in os-release tells them apart, so a sid
machine in forky's cycle is taken as Debian 14 too. Its boot path is the
same (initramfs-tools, GRUB through shim in `EFI/debian`, update-grub).
After forky's release sid says the next codename (duke) and is refused,
as is a Debian with no `VERSION_ID` and no codename, or another
release's codename with no `VERSION_ID`.

## How BackShot1 unlocks it

bs1-adopt should record **family D** (initramfs-tools' cryptroot). The
root's line gets BackShot1's keyscript after `luks,discard`, and the key
field stays `none`. `/home`'s and tank's volumes are **own** (a key file of
their own in crypttab), and adopt leaves them alone. Expected record:
`family=D generator=initramfs-tools volumes=<p3>_crypt:<UUID>:D` with
`own=<p4>_crypt:<UUID> <p5>_crypt:<UUID>`.

With the drive in, nothing is typed. Without it, the keyscript waits 30 s,
then asks.

## Rehearsal

```
debian14-bootstrap-qemu.sh TEST_IMG ISO WORK_DIR [PORT]
```

Use port 3047, NVMe serial `BKODEB14TEST`, host name `deb14test`, a 40 GiB
disk, 8 GiB of RAM, and OVMF Secure Boot with an empty store. The guest needs
QEMU's user network to reach deb.debian.org.

The rehearsal makes four boots:

- **rescue:** the install, then the teardown checks.
- **debian14:** the passphrase is typed blind through the QEMU monitor,
  because the prompt shows on the screen only. The layout is checked, then
  bs1-adopt runs twice.
- **debian14-drive:** nothing is typed; the result must be `UNLOCK=drive`.
- **debian14-nodrive:** the passphrase is typed after the 30 s wait; the
  result must be `UNLOCK=attended`, `typed`.

Run it under `cmp-run.sh --reserve 10 16` with `WEAR_TAG=debian14:rehearse`,
WORK_DIR `/mnt/bko-ram/debian14-rehearse` and
`DISK_DIR=/bkoscratch/debian14-rehearse`. Both are in
`testvm/janitor-rules.tsv`.

## Unverified assumptions

1. Verified in the rehearsal: forky's os-release says `ID=debian`,
   `VERSION_CODENAME=forky`, `PRETTY_NAME="Debian GNU/Linux forky/sid"`
   and has no `VERSION_ID`. bko-holt matches it (see "Which os-release is
   Debian 14").
2. The weekly netinst carries `debootstrap-udeb` in its pool, and its
   `forky` script works with the rescue's perl and dpkg-deb. The rescue is
   Ubuntu-based and has no debootstrap of its own.
3. The ISO's pool holds every package debootstrap's default variant needs
   for forky, as base-installer assumes.
4. forky's zfs-dkms builds against forky's kernel on the day. Testing
   sometimes carries a kernel newer than OpenZFS supports, and then the
   install stops at the dkms step.
5. The rescue's OpenZFS has the `openzfs-X.Y-linux` compatibility file for
   forky's OpenZFS, if forky's is older. An exported pool imports from the
   copied cache file under the target's own hostid.
6. Under Secure Boot, the module zfs-dkms builds (signed with DKMS's own
   MOK key, which is not enrolled) won't load. The rehearsal and the A100
   run with Secure Boot off.
7. `forky-security` and `forky-updates` exist on the mirrors. The bootstrap
   drops them in turn if `apt-get update` fails.
8. Some d-i details are recalled rather than read from the ISO's udebs:
   - partman leaves GPT partition names empty and gives LUKS partitions the
     Linux-filesystem type;
   - fstab gives XFS and btrfs pass 0;
   - partman-crypto takes cryptsetup's LUKS2 defaults;
   - apt-setup writes one-line `sources.list`.
9. The interface the rescue's default route uses keeps its name on forky's
   udev, which uses the same predictable naming. If it doesn't, the
   installed system gets no network and SSH never answers.
10. Every `Priority: standard` package installs together on the day. If one
    doesn't, the step is noted and skipped, as d-i lets the person skip it.
11. bko-holt has not been checked yet on LUKS2 under ZFS, or on restoring
    the key slots that hold `/home`'s and tank's key files. Both belong to
    the gate's bko-holt step.

## The farm guest (debian14)

`testvm/make-debian14.sh NAME ISO TEST_IMG WORK_DIR` builds the QEMU farm
guest `debian14` from the bootstrap's own install, as `make-kubuntu.sh`
builds kubuntu2604 and `make-peppermint.sh` builds peppermint. It runs the
rehearsal in its guest mode: `DEBIAN14_GUEST=NAME` and
`DEBIAN14_GUEST_SETUP=FILE` (the farm's setup script). A rehearsal never
sets them, and its QEMU line, checks and boots are unchanged.

- **The install** goes onto a 32 GiB virtio disk (vda, serial
  `BKODEB14TEST`) with OVMF without Secure Boot (vm-run `--no-secure-boot`'s
  firmware) and the host name NAME. The layout is the rehearsal's; the
  mappings are `vda3_crypt`, `vda4_crypt` and `vda5_crypt`. The rescue boot
  and its checks are the rehearsal's.
- **The network card** sits first, in vm-run's PCI slot 2. The bootstrap
  writes the rescue's name for the interface in `/etc/network/interfaces`
  (ifupdown), so that name must be the one every farm boot has (`enp0s2`,
  as mageia's guest).
- **Its first boot** is the disk alone, on the rescue boot's variable
  store, as kubuntu2604's. grub-install's `debian` entry is the only way to
  `EFI/debian`: d-i makes no `EFI/BOOT` copy, so a fresh store would not
  boot it. The passphrase is typed blind, as in the rehearsal, and the
  rehearsal's checks run.
- **The setup script** then runs in bs1-adopt's place:
  - root and `tester` get one password (SHA-512), and
    `/root/tester-password` goes;
  - `console=tty0 console=ttyS0,115200n8` goes after d-i's
    `GRUB_CMDLINE_LINUX_DEFAULT="quiet"`, then update-grub. It stops if
    Plymouth is installed.

  The initramfs, crypttab and the key files are unchanged. The run prints
  `INSTALLED`.
- **The check boot** boots the guest as `vm-run-options` says, with
  `--snapshot`. The last `console=` is `/dev/console`, where cryptroot's
  askpass asks, so `Please unlock disk vda3_crypt:` shows on ttyS0 and
  `console-boot.py` types `console-passphrase` there. The keyboard no
  longer reaches that prompt: askpass reads `/dev/console`. The boot must
  show that prompt and ttyS0's `debian14 login:`, and the checks run over
  SSH (`check-boot.txt`): no failed unit, the host name, the command line,
  `/`, `/home` and tank on their mappings, crypttab's three lines,
  BootCurrent `\EFI\debian\shimx64.efi`, zfs-dkms's module, sshd, both
  passwords, no `/root/tester-password`. Then the qcow2 snapshot
  `fresh-install` is taken.

The guest dir holds `debian14.qcow2`, `console-passphrase`, `uefi-vars.fd`,
`root-password`, `id_ed25519` (root's key) and `vm-run-options`:
`--uefi --no-secure-boot --guest-vars uefi-vars.fd --disk-serials
BKODEB14TEST --memory 4096`.

**ht1.sh and the guest.** ht1.sh takes the first of `console-passphrase`,
`zfs-passphrase`, `luks-passphrase`, `luks-keyfile` and `recovery-key`.
`console-passphrase` makes its boots go through `console-boot.py`, which
types at the serial prompt. `luks-passphrase` would mean blind typing
through the monitor, which this guest no longer needs. The same file is
vm-mount's and load's key for all three volumes.

- ht1.sh's key-file check (`keyfiles_record`) finds crypttab's two key
  files. It then writes `FAIL initramfs: asked for a passphrase` into
  `logs/source-keyfiles.txt` and `logs/restored-keyfiles.txt`, because the
  root's prompt is in the serial log. The check compares only the `ok`
  lines, so this fails nothing. The line is expected for this layout: the
  root is typed by design.

**The build** uses the rehearsal's reservation, `--reserve 10 16`. The
stick's copy and the fake mybig512 with the ISO go in `TMPDIR`, inside the
reservation (cmp-run.sh's `sudo -E` drops `TMPDIR`). The disk goes on
`/bkoscratch` (`/bkoscratch/*-wt` is in janitor-rules.tsv). From the
worktree, with the ISO and the rescue image that the rehearsal used
copied to `/bkoscratch/debian14-wt/inputs/` on the host:

```
H=$(testvm/pick-host --reserve 10 16 --needs rescuer-uefi --needs debs) &&
  rsync -a --delete --exclude .git --exclude target ./ "$H":backotter-work/debian14-wt/ &&
  ssh "$H" 'mkdir -p /bkoscratch/debian14-wt/vms && cd ~/backotter-work &&
    WEAR_TAG=debian14:guest setsid -f ./cmp-run.sh --reserve 10 16 env TMPDIR=/mnt/bko-ram \
      ~/backotter-work/debian14-wt/testvm/make-debian14.sh debian14 \
      /bkoscratch/debian14-wt/inputs/debian-testing-amd64-netinst.iso \
      /bkoscratch/debian14-wt/inputs/rescue-test.img \
      /bkoscratch/debian14-wt/vms/debian14 \
      >/bkoscratch/debian14-wt/make-debian14.log 2>&1 </dev/null'
```

It ends with `Done: .../debian14.qcow2`, or with `make-debian14:` and the
log to read. On os/debian14 the guest was neither published nor registered;
main did both on 2026-12-16 (below, "Published and registered").

**HoltTest1** runs on the same host, with this branch's bko-holt. Build it
first with `build-holt.sh linux` from the copy's `holt/`, as for
peppermint, into `/bkoscratch/debian14-wt/holt-bin`. Then link the guest
and run it:

```
ssh "$H" 'test -e ~/backotter-work/vms/debian14 || ln -sn /bkoscratch/debian14-wt/vms/debian14 ~/backotter-work/vms/debian14
  cd ~/backotter-work && WEAR_TAG=ht1:deb14a:debian14 HT_PORT=2695 HT_HOLT=/bkoscratch/debian14-wt/holt-bin/bko-holt \
    setsid -f ./cmp-run.sh --reserve 12 4 sudo -E ~/backotter-work/debian14-wt/testvm/holttest1d/ht1.sh debian14 deb14a \
    >/bkoscratch/debian14-wt/ht1-deb14a.log 2>&1 </dev/null'
```

- `HT_PORT` is a free by-hand port.
- ram-sizes.tsv has no row for the guest. `--reserve 12 4` is an
  estimate, not a measurement. A server install with zfs-dkms's toolchain
  makes an image of perhaps 4 GiB; peaks run about 2.5 times the image
  (guix15-luks). That gives a peak of about 10.5 GiB, and ceil(1.10 x
  10.5 + 0.25) = 12. MEM is 4, as for every guest. The run's peak
  replaces the estimate.
- Records go to `/bkoscratch/holttest1d/deb14a/debian14/`. Remove the
  `vms/debian14` link when done.

**Published and registered (2026-12-16, on main after the merge)**, the
way main published and registered ultramarine45 (7ab746b2):

- **vm-store.** Chopin's `vms/debian14` is a sha256-checked copy of
  Cinqcent's `/bkoscratch/debian14-wt/vms/debian14` (debian14.qcow2
  `ef52e580…`, every side file the same). `vm-store publish debian14
  --no-relink` stored it as `i9521afca6f519bc0`, its latest (the first
  version), with no override: 2.59 GiB against 377 GiB free and the
  200 GiB floor (a reflinked copy). It is not pushed to Bigfoot yet (the
  weekly `publish --changed --push`, or `vm-store push`). `--no-relink`
  because the second controller held the farm claim for a fingerprint
  round: no cache host links it yet (`vm-store relink-caches debian14`
  from Chopin, later). Cinqcent's `~/backotter-work/vms/debian14` is still
  deb14a's by-hand link to the build folder, which `vm-store link` refuses
  to replace: with the user's OK remove the link only, run
  `vm-store link debian14` there, and then the folder may go
  (janitor-rules.tsv parks `/bkoscratch/debian14-wt` for 30 days).
- `testvm/test2/classes.json`: holt family D (beside debian13), `holt.uefi`
  and `holt.needs_host_zfs` (vm-mount --ro imports tank on the host: deb14a's
  backup-mount.log), 110 HoltTest2 sources; make-debian14.sh leaves
  `policy.unmapped_ignore`, since guest/spec.json's harness names it.
- `holt/spec.json`: `debian14`, UEFI, nvboot-efivars.sh and console-boot.py.
- `guest/spec.json`: `debian14` for GuestTest2 (115 guests), pm apt
  (vm-update's Linux.apt; the committed vm-update types console-passphrase
  at cryptroot's `Please unlock disk` prompt), rules S-apt (forky,
  forky-security, forky-updates), L-grub, K-deb, B-lin, M-lin (tank is a
  data pool, the root XFS). The harness lists bs1-common, bs1-verify and
  ostree_paths.py because check-manifests --spec follows
  debian14-bootstrap-qemu.sh's references. `established` is false until
  its first GuestTest2 run.
- `estimates.tsv`: holt 4.28 gm (deb14a's 257 s), guest 6.50 gm (1.8 + 1.5
  for the new guest's smoke backup + 3.2 for zfs-dkms on a new kernel).
  `holttest1d/ram-sizes.tsv`: D 4 / MEM 4 (deb14a's peaks 2.6 GiB and
  2.6 GiB anon, the peak rule; one run so far).
- `holttest1all.batch`'s 1D line, the holttest1d README's 1D row, plan.py's
  source count (110), `rebuild-one.sh`'s `debian14` recipe (the ISO in
  rebuild-inputs/debian14, the rescue test image in
  rebuild-inputs/debian14-rescue; neither folder is seeded yet: both files
  are in Cinqcent's `/bkoscratch/debian14-wt/inputs`), with a test
  (testvm/test2/tests/test_debian14_guest.py).
- `holds.json` holds it until its first HoltTest2 PASS gives
  holt/tests/corpus its dump. The first run is the owner's, under the farm
  claim: `T2_UNHOLD=debian14 testvm/test2/t2 HoltTest2 debian14 --hosts chopin`.
  After a PASS: its dump (holt/tests/corpus/README.md, Adding a source), its
  measured peak in ram-sizes.tsv, then the hold goes.
- The p2 world gains the guest; goldens re-blessed with T2_GOLDEN=bless.

## The run on g3 (2026-12-16): BackShot1 PASS

The user asked for "BackShot1 on g3 for Debian 14" and confirmed the layout
(ESP, plain /boot, LUKS2 XFS /, LUKS2 btrfs /home, LUKS2 ZFS tank, 4 GiB
swap). g3's disk `TTSMA259LX00914` was confirmed on the machine (it held only
the on-hold openmamba test install; the lock file naming that session was
stale). Logs: Bigfoot `~/backotter-work/debian14-g3`; the run's record
`~/backotter-work/backshot1-runs/TTSMA259LX00914/debian-20261216-020015`.

- **Install:** `backshot1 --on g3 bootstrap bs-debian14 debian14-bootstrap.sh`
  from g3's stick: `BKO-DEBIAN14-INSTALL-OK` (01:29). Kernel 7.3.8+deb14.
- **First boot:** the root volume's passphrase typed once at the initramfs
  prompt by the user; /home and tank opened by their key files.
- **Adopt, twice:** family D, `sda3_crypt` unlocked by the drive; the second
  left the initramfs alone; after a restart with nothing typed, preflight:
  `UNLOCK=drive` (sda4_crypt and sda5_crypt own).
- **Cycle:** `cycle --phase1 1 --erase-serial TTSMA259LX00914`: restore PASS,
  verify `RESULT: PASS` (64,433 files: 6 missing, 9 added, 367 changed, 1 with
  other xattrs, none unexpected); the drive's key opened sda3_crypt, the
  firmware booted the restored ESP's entry, btrfs subvolumes and the swap as
  the baseline's. bko-holt was built from this branch (sha256 `e31cd932fa1f…`),
  rustic-bko `7098bc27ea65…`.

Gate evidence: rehearsal PASS (cinqcent, third run); adversarial review
(2d03f9a2 fixes); holt-warm 1814 tests; HoltTest1 deb14a, fsmeta 0 differences
(368 from the boot stage) and the one judged diff, the key-file keyslot's
argon2 cost on /home and tank (approved by the user 2026-12-15); BackShot1
PASS on g3 as above. Row `lib-debian14-g3` in bs1-all/rows.json.

Update (2026-12-16): the judged difference is gone. With the key-file
keyslot cost fix (os/nitrux, 2c1d0ad5 and 47e2c3c4), HoltTest1 dj1 (cinqcent,
bko-holt from os/nitrux c2257b1f) gave RESULT PASS: fsmeta 0 differences
(the same 368 from the boot stage), judge 0 differences, 30 ignored, of 1222
fields. The key-file slot 1 on /home and on tank is now argon2id with 1048576
KiB and 4 CPUs, as the source's (deb14a had 937031 and 882039 KiB, 2 CPUs).
The user approved this restore output on 2026-12-16. Records:
`cinqcent:/bkoscratch/holttest1d/dj1/debian14/`; see docs/design/nitrux.md.
That fix isn't on `main` (2026-12-25; docs/design/nitrux.md, "Key-file keyslot
cost"): there `key_file_keyslot_cost` (8010806e) gives a LUKS2 key file's
keyslot the cost of the source's keyslot that asks for the least memory, and
dj1 hasn't been run with it.
