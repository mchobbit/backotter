# Obarun support

2026-12-15. The user's task: add Obarun (current ISO) to bko-holt's
supported Linux OSes by the OS-branch flow (docs/os-branches.md), on branch
`os/obarun`, cut from `origin/main` (7e83c4a7).

## Sources

- Site <https://web.obarun.org/>, wiki <https://wiki.obarun.org/>
  (getting-started/download, install-wizard, install-cli; services/
  introduction, everyday, boot-module), news <https://news.obarun.org/>.
- ISO directory <https://cloud.server.obarun.org/iso/2026.12.01/>
  (`latest.json` names it; nothing newer on 2026-12-15). Obarun publishes
  only `md5sums.txt`, with no sha256 or signature.

| File | `obarun-JWM-2026.12.01-x86_64.iso` |
|---|---|
| Size | 1791410176 bytes |
| md5 (published) | `11386c08293d6f50b3b00b35f7b03fe7` |
| sha256 (computed on download) | `ca85156cfe4b48c4e8c7ec703fa545c0f6b86b78caec193385f1ceb48f5649bf` |
| Stored | Clementi `/bkoscratch/rebuild-inputs/obarun/` |

The user chose the JWM ISO (2026-12-15) over the minimal one
(`obarun-2026.12.01-x86_64.iso`, md5 `baf6384b239a3a6fa02f9fa6a8b53f7b`).

## What Obarun is

- Arch-based, pacman, its own repositories on top of Arch's.
- Init: 66. Since 66 0.9.0.0 (news 2026-10-28, "Why 66 left s6"), 66 no
  longer links skalibs, s6 or execline: PID 1 is `66-scandir`, with
  `66-supervise`, `66-log`, `66-oneshotd`, `66-fdholderd`, `66-eventd` and
  `66-shutdownd`. The task's premise ("66 on s6") is out of date. 66
  0.9.2.0 and 66-tools 0.3.0.0 reached Obarun's testing repositories on
  2026-11-08.
- Service frontends: `/usr/share/66/service` (distribution),
  `/etc/66/service` (local; wins). Enabling: `66 enable [--start] NAME`,
  trees (`global` default, `boot` for the boot module). Boot settings are
  the `boot@system` module (HOSTNAME, TZ, KEYMAP, FSTAB, LVM, BTRFS,
  CRYPTTAB ...), changed by `66 configure -r KEY=value boot@system` and
  applied with `66 reconfigure boot@system`.

## The installer and the layout

`obinstall` (a browser wizard on 127.0.0.1:7666; it replaced
`obarun-install`) and `obinstall-cli --config install.toml`. The wiki says
it "deliberately leaves out ... LUKS encryption". Bootloaders: syslinux,
GRUB, EFISTUB (UEFI). XFS and btrfs are not mentioned.

The user's decision (2026-12-15): **manual LUKS2 + XFS**. Partition the
disk by hand (ESP, LUKS2 root with XFS inside), mount the target, run
`obinstall-cli` on it with GRUB, and set the initramfs and crypttab by hand.
Each manual step is recorded here. GRUB, not syslinux or EFISTUB: bko-holt's
restore has no syslinux or EFISTUB arm (`holt/src/load/commands.rs`, the
Unsupported error), so either would need new restore work.

## What bko-holt needs (expected)

- A `SUPPORTED` row in `holt/src/osrel.rs` (`ID` matched exactly; ID_LIKE
  is never used), its every-row assert and an os-release test.
- Restore: Arch family, so `mkinitcpio -P` and grub-mkconfig, if the ISO's
  initramfs tool is mkinitcpio. The encrypt hook paths already exist.
- 66 is not in `holt/src` and needs none there for the restore itself: no
  Rust code enables services. Init handling lives in
  `testvm/realworld/backshot1/bs1-adopt` (`init_system()` works from PID
  1's name and knows no `66-scandir`; `start_service`), and in
  `bs1-common`'s `system_settled`. A 66 arm goes there.
- A scenario (`holt/src/scenarios/obarun.rs`, modelled on `kaos.rs`) and
  the QEMU rehearsal scripts (modelled on `kaos-bootstrap*.sh`).

## How the script replays obinstall

`testvm/realworld/obarun-bootstrap.sh SERIAL ISO KEYS_DIR HOSTNAME`, run
as root on the rescue stick, does what a person does with the ISO and
`obinstall-cli` (the CLI, not the wizard), with the ISO's own tools:
`airootfs.sfs` under a tmpfs overlay, chrooted into, as archiso runs it.
Read from obinstall 0.4.0's source (the ISO's
`/usr/lib/python3.14/site-packages/obinstall`, read only):

- The CLI's steps are `prepare pacstrap customize initramfs`
  (`ALL_STEPS`); the bootloader step exists only in the wizard. Its
  install-cli page: "Partitioning, mounting and bootloader installation
  are the operator's responsibility".
- The layout is the one obinstall's partition step (`_plan_auto`,
  `_apply_partitions`) makes on a UEFI disk: GPT, the ESP (1024 MiB,
  `_ESP_MIB`) at 1 MiB (`_GPT_RESERVE_MIB`), FAT32 (`mkfs.fat -F 32`),
  mounted at `/boot` ("on UEFI the ESP IS /boot"); the root partition to
  1 MiB before the end, no GPT names, `mkfs.xfs -f`; plain `mount`.
- `install.toml`: `[target] newroot=/mnt`, the default cache dir;
  `[install] theme="jwm"` (the ISO's themes are jwm and minimal: the user
  chose the JWM ISO), `packages_extra=["openssh","sshd-66serv"]`,
  `services_extra=["sshd"]`; `[system] hostname`; `[root]` and one
  `[[users]]` `tester` (the theme user's shell and groups) with random
  passwords (SHA-512 crypt by the live `openssl passwd -6`), kept in
  `/root/root-password` and `/root/tester-password`; `[network]
  mode="default"`; `[bootloader] name="grub"` (obinstall adds `grub` and
  `efibootmgr` on UEFI). Checked by `obinstall-cli validate` and a
  `--dry-run` before the disk is erased.
- `obinstall-cli --no-update --config install.toml --no-cleanup`: prepare
  (its pacman.conf, the host preflight `pacman -S --needed
  archlinux-keyring obarun-keyring glibc`, the chroot stack, `pacman -Sy`
  into the target), pacstrap (the theme's packages, its rootfs,
  `genfstab -U`), customize (keyrings, locale, time zone, keymap, users,
  `66 enable` of boot@system, the theme's services and sshd, `66
  configure -r` + `66 reconfigure` of boot@system's HOSTNAME, KEYMAP, TZ),
  initramfs (nothing: no LVM).
- Then obinstall's own bootloader step, run from Python in the live root
  (`obinstall.lib.steps.bootloader.run_step` with the resolved config):
  `grub-install --target=x86_64-efi --efi-directory=/boot
  --bootloader-id=obarun`, `grub-mkconfig -o /boot/grub/grub.cfg`, the
  copy to `EFI/BOOT/BOOTX64.EFI`.
- Then `obinstall-cli cleanup` (it unmounts the chroot stack and `umount -R
  /mnt`).

### Where the script is not obinstall

Each is a comment in the script.

1. LUKS2 by hand (the user's decision): `cryptsetup luksFormat --type luks2`
   with cryptsetup's defaults on the root partition, opened as `cryptroot`
   (the Arch wiki's name), XFS inside. The passphrase only on cryptsetup's
   stdin.
2. `/boot` is the ESP, as obinstall does on UEFI. So the kernel and
   initramfs are not encrypted and GRUB never opens the volume: no
   `GRUB_ENABLE_CRYPTODISK`, one passphrase prompt (the encrypt hook's).
3. mkinitcpio.conf: `encrypt` inserted just before `filesystems` (the stock
   HOOKS have `keymap` and `block` before it), and `dmsetup` in `BINARIES`,
   then `mkinitcpio -P`; every image is checked with `lsinitcpio` for the
   hook, cryptsetup, dmsetup, dm_crypt, xfs and the disk's drivers.
   `dmsetup` because Obarun's `device-mapper` 2.03.44-2 (obcore, built for
   eudev) ships `95-dm-notify.rules` as `RUN+="$env{DM_SBIN_PATH}/dmsetup
   udevcomplete $env{DM_COOKIE}"`; mkinitcpio's `add_udev_rule` skips a
   binary that starts with `$`, so the encrypt hook's image has the rule but
   no dmsetup, udev never completes the dm cookie, and `cryptsetup open`
   waits forever after the passphrase (rehearsal 1, seen with `rd.debug` on
   a serial console). Arch's rule names `/usr/bin/dmsetup`. obinstall never
   meets it: its LVM step adds the `lvm2` hook, which adds dmsetup itself.
   This is an Obarun bug worth reporting upstream; bko-holt's restore must
   keep `BINARIES` (it regenerates the image from the restored
   mkinitcpio.conf, so it does).
4. `/etc/default/grub`: `GRUB_CMDLINE_LINUX="cryptdevice=UUID=<LUKS
   UUID>:cryptroot root=/dev/mapper/cryptroot"` (the package's line was
   empty), set before the bootloader step so grub-mkconfig takes it.
5. boot@system: `CRYPTTAB=!yes` by `66 configure -r` + `66 -zv3
   reconfigure` (as obinstall sets its own keys). With LUKS volumes present
   and `CRYPTTAB=no`, boot@system's configure warns. `/etc/crypttab` keeps
   no line: the initramfs opens root; crypttab is for other volumes.
6. The operator's `pacman -Sy` in the live root before obinstall: the ISO
   ships no sync databases (`/var/lib/pacman/sync` is absent from the
   squashfs), and obinstall's host preflight (`pacman -S --needed`, no
   `-y`) needs them. The wiki doesn't mention it; the wizard's live session
   may refresh them at boot.
7. `--no-update`: obinstall would otherwise rebuild itself from git master
   before running; the ISO's 0.4.0 is what was read.
8. archiso's `/run/archiso/sfs/airootfs` is bind-mounted in the live root,
   so obinstall takes it for the live ISO (its host preflight).
9. The package cache (the live system's RAM on the ISO) is a directory on
   the target, removed before cleanup. The live root's resolv.conf is the
   stick's.
10. The theme's live user `oblive` (published password) is replaced by
    `tester`; root gets a random password.
11. BackShot1 only: root's `authorized_keys`, root by key only (checked with
    `sshd -T`), the fixed host key. sshd itself is installed and enabled
    under 66 by obinstall (`packages_extra`, `services_extra`): the
    `sshd-66serv` frontend in observice.

## Resolved from the ISO (2026-12-15)

1. The initramfs tool is mkinitcpio 42.2; cryptsetup 2.8.9 ships the
   `encrypt` hook. Stock HOOKS `(base udev autodetect microcode modconf kms
   keyboard keymap consolefont block filesystems fsck)`.
2. `boot@system` ships `CRYPTTAB=!no`; its `devices-crypttab` runs
   `crypt.awk` over `/etc/crypttab`, which skips comments: an empty
   crypttab is a no-op. With `CRYPTTAB=!yes` and the root opened by the
   initramfs, the boot settles (rehearsal 2): `devices-crypttab: info:
   decrypt volumes` runs; `66 status` calls it "disabled, done", as it
   does `devices-branch`.
3. `obinstall-cli` takes a target the operator mounted (`[target]`, no
   `[disk]`); it never installs a bootloader; its GRUB step reads
   `/etc/default/grub` as the package ships it.
4. os-release: `ID=obarun`, `ID_LIKE=arch`, `BUILD_ID=rolling`, no
   `VERSION_ID`.
5. Kernel `linux` 7.3.6 on the ISO, 7.3.8 installed (Arch's `core`); xfs
   and dm_crypt are modules (checked against `modules.builtin`).
   `cryptsetup` comes from Arch's `core` (Obarun has none of its own);
   `device-mapper`, `eudev` and `mkinitcpio` are Obarun's (obcore). The
   initramfs's udev is eudev's (`hooks/udev` owned by eudev).
6. Timeshift: not on the ISO, not in the theme.
7. No avahi 66 frontend exists in Obarun's repositories (obextra has avahi
   but no `avahi-66serv`): BackShot1's `HOST.local` needs a frontend or
   another way to reach the testbed (a finding for the BackShot1 step).

8. What bko-holt's restore meets (from the rehearsal's installed system):
   `/etc/mkinitcpio.conf` `HOOKS=(base udev autodetect microcode modconf
   kms keyboard keymap consolefont block encrypt filesystems fsck)` and
   `BINARIES=(dmsetup)`; one image `/boot/initramfs-linux.img` (no
   fallback image); `/etc/default/grub` `GRUB_CMDLINE_LINUX="cryptdevice=
   UUID=<LUKS UUID>:cryptroot root=/dev/mapper/cryptroot"`, and
   grub-mkconfig also writes `root=UUID=<XFS UUID>` before it (the last
   `root=` wins in mkinitcpio's init); `/etc/crypttab` without a line;
   fstab by UUID (`/` xfs, `/boot` vfat); 66's boot settings in
   `/etc/66/conf/boot@system/0.9.2.0/boot@system` (`CRYPTTAB=!yes`,
   `HOSTNAME=!<host>`), changed only by `66 configure` (66's man page:
   nothing under 66's directories is edited by hand). A restore onto a new
   LUKS volume must rewrite the cryptdevice UUID in `/etc/default/grub`
   and regenerate grub.cfg, as for Arch and KaOS.
9. Root's login shell is zsh (the jwm theme's): anything run over ssh as
   root must not depend on bash or sh syntax (the rehearsal wraps its
   commands in `sh -c`; bs1-adopt will need the same).

## bko-holt support (2026-12-15)

What the restore needs was read from the rehearsal's installed disk (run
2, mounted read-only by `vm-mount --ro`): its files are those in
"Resolved from the ISO" 8, and also `/etc/vconsole.conf` `KEYMAP=us`,
`/etc/hostname`, `/etc/adjtime` (UTC), `/etc/localtime` a link to
`zoneinfo/UTC`, `/etc/mkinitcpio.d/linux.preset` (`PRESETS=('default')`),
`/etc/os-release` a link to `../usr/lib/os-release`, `/sbin/init` an
execline script (`66 boot`), `EFI/BOOT/BOOTX64.EFI` the same bytes as
`EFI/obarun/grubx64.efi`, and `/boot/syslinux/splash.png` (the `syslinux`
package is installed; nothing boots it).

- `holt/src/osrel.rs`: the row `("obarun", "*", "Obarun Linux")`, after
  BigLinux.  `*` rather than `""` (Arch's, EndeavourOS's): as for Artix,
  KaOS and Chimera, a rolling system whose images are dated (the ISO's
  `IMAGE_VERSION=2026.12.01`) may start writing a `VERSION_ID`, and is
  still Obarun.  Matched by `ID` alone; `ID_LIKE=arch` is never used (the
  test refuses Hyperbola, Parabola and an `ID_LIKE=obarun` lookalike).
- Restore: nothing new in `holt/src/load`.  The scenario
  (`holt/src/scenarios/obarun.rs`: `obarun_dump`, `obarun_restore`,
  `obarun_new_uuids_refused`) shows the existing Arch paths do it all:
  GRUB from `BootCurrent`'s entry (not syslinux), mkinitcpio as the
  generator; the LUKS2 container made again with its own UUID and opened
  as `cryptroot`, so `cryptdevice=UUID=` in `/etc/default/grub` and
  grub.cfg stays right (load never edits `/etc/default/grub`, crypttab or
  mkinitcpio.conf, so `BINARIES=(dmsetup)` comes back as restored); the XFS
  and the ESP with their UUIDs, as fstab names them; the boot stage runs
  `mkinitcpio -P` once, `grub-install --target=x86_64-efi
  --efi-directory=/boot --bootloader-id=obarun --no-nvram`, renews the
  fallback copy (`EFI/BOOT/BOOTX64.EFI`, a copy of GRUB on the source),
  `grub-mkconfig`, then the `obarun` NVRAM entry.  `--new-uuids`, the one
  way a restore could make the container under another UUID, is refused
  (not built), so the `cryptdevice=` UUID can't go stale.
- The keymap the passphrase is typed under: mkinitcpio's `keymap` hook
  (before `encrypt`) reads `/etc/vconsole.conf`, which keyboard.rs already
  reads; boot@system's `KEYMAP=!us` agrees with it (obinstall writes both).
  The hostname (`/etc/hostname`) and the hardware clock (`/etc/adjtime`)
  have readers too.  No reader of boot@system's file is added: nothing the
  dump or the restore does uses a value only it has.  Should a person set
  boot@system's KEYMAP apart from vconsole.conf, the console after boot and
  the unlock prompt differ; the prompt's is vconsole.conf's, as recorded.
- No restore output changes, for Obarun or any other OS: the only
  `holt/src` changes are the row, its tests and the scenario.

## BackShot1 under 66 (2026-12-15)

- `bs1-adopt`: `init_system` says `66` when PID 1 is `66-scandir` and the
  `66` command is there (before s6's test; a `/sbin/init` PID 1 by its
  executable, as KaOS's).  `start_service`'s 66 arm takes a frontend in
  `/etc/66/service` or `/usr/share/66/service` (sshd's is `sshd`, from
  sshd-66serv), runs `66 enable --start NAME`, and `66 restart NAME` when it
  was up already (obinstall enabled sshd; adopt's host key needs the
  restart), then waits for `66 status NAME`'s Status line to say `enabled,
  up`.  `set_hostname` writes /etc/hostname as before, and under 66 says so
  when boot@system's `HOSTNAME` names another host (it decides at boot, and
  only `66 configure` changes it; obarun-bootstrap.sh sets it).
- `bs1-common`: `is_66`, `s66_services changing|failed`, and 66 arms in
  `system_settled` (`66-finished` once no enabled service is starting,
  stopping, finishing or restarting), `failed_units` (enabled services
  neither up nor done) and `failed_units_by` (`66`); `bs1-verify`'s
  `boot_finished` takes `66-finished`.
- `backshot1`: root's login shell on Obarun is zsh, which stops at a glob
  that matches nothing (`has_disk`'s `/sys/block/*/serial` on an NVMe-only
  machine) and doesn't split an unquoted `$m` (DRIVE's).  `on_host` (Linux)
  sends `ON_HOST_SH`, `[ -z "${ZSH_VERSION:-}" ] || emulate sh;`, as a word
  ahead of every command: zsh goes into its sh emulation, any other shell
  only runs the test.  Checked with Obarun's own zsh 5.9.2 in a read-only
  chroot of the rehearsal disk: without it `no matches found`, with it the
  glob stays literal and `$m` splits.
- Tests: `testvm/test2/tests/test_bs1_obarun.py` (the rehearsal's `66
  status` outputs; its zsh case runs where zsh is installed).

- Bounds (a274bac5, after the adversarial review): every 66 call is under
  `timeout` (status 10 s; enable/restart/start 60 s); `system_settled` is at
  most 60 passes and 300 s; a hung `66 status NAME` counts as changing and
  ends the pass. An enabled-but-down service gets `66 start NAME` after
  `66 enable --start`. The hostname check reads only
  `/etc/66/conf/boot@system/version/boot@system` (fallbacks: the installed
  66's version dir, then the newest), `grep -xF`.

## Open items for the user

1. **mDNS: decided (user, 2026-12-15): skip it.** BackShot1 skips mDNS on
   Obarun. bs1-adopt's `start_mdns` returns at once under 66 when no
   `avahi-daemon`/`avahidaemon` frontend exists ("mDNS skipped, reach HOST
   by its address"); no frontend is added. backshot1's `find_host` reaches
   the testbed by its MACs' ARP entries (every conf has `ONBOARD_MACS`), or
   `BS1_HOST=ADDRESS` (a274bac5).
2. The hostname under 66: adopt doesn't run `66 configure` on boot@system
   (a live `66 reconfigure boot@system` brings the boot services down and
   up); it relies on obarun-bootstrap.sh's `HOSTNAME`, and warns otherwise.

## Still unverified

- Real hardware: an NVMe testbed (the A100, the x13). g3's SATA (`ahci`)
  and NIC (`igc`) held on 2026-12-15 ("Real run (g3)"); the script checks
  the drivers against the installed kernel and stops if one is missing.

## Rehearsal

`testvm/realworld/obarun-bootstrap-qemu.sh TEST_IMG ISO WORK_DIR [PORT]`
(PORT 3031), on Clementi, from `~/backotter-work/obarun-wt` (rsynced),
under `cmp-run.sh --reserve 8 12` with `WEAR_TAG=obarun:rehearse`:

```
cd /mnt/bko-ram && WEAR_TAG=obarun:rehearse DISK_DIR=/bkoscratch/obarun-wt/runN \
  ~/backotter-work/cmp-run.sh --reserve 8 12 \
  ~/backotter-work/obarun-wt/testvm/realworld/obarun-bootstrap-qemu.sh \
  /bkoscratch/rebuild-inputs/peppermint-rescue/rescue-test.img \
  /bkoscratch/rebuild-inputs/obarun/obarun-JWM-2026.12.01-x86_64.iso \
  /mnt/bko-ram/obarun-wt-runN
```

Boots: `rescue` (the stick runs obarun-bootstrap.sh from the fake
mybig512), `obarun` (the disk alone from NVRAM, the passphrase typed at
the encrypt hook's prompt; layout, cmdline, initramfs, 66 and SSH checks),
`obarun-again`. "66 settled" is every service `66 status` lists as
enabled being `up (pid N)` or `done` (`66 status NAME`'s Status line), and
sshd up.

| Run | Result |
|---|---|
| 1 | bootstrap PASS (359 s, obinstall-cli 299 s); first boot FAIL: the passphrase is accepted, then `cryptsetup open` hangs in the initramfs (no dmsetup for the dm udev rules, above). Found with debug boots (`console=ttyS0 rd.debug` on the throwaway disk, the passphrase sent over a serial socket). Logs: Clementi `/bkoscratch/obarun-wt/run1.log`, `run1/state/` |
| 2 | **PASS** (dmsetup in BINARIES; the settled check written for 66 0.9's `66 status`; root's commands through `sh -c`). Bootstrap 348 s; root's SSH with the fixed host key 28 s and 27 s after power-on; 66: 52 services enabled, 19 up, 33 done, sshd up; PID 1 `66-scandir`; firmware booted `\EFI\obarun\grubx64.efi`. Logs: Clementi `/bkoscratch/obarun-wt/run2.log`, `run2/state/` (bootstrap.log, obarun-facts.txt, obarun-66.txt); the installed disk `run2/internal.qcow2` |

The typer types the passphrase blind several times; rounds after the
unlock land on tty1 (echoed on screen, so the screenshots hold the test
passphrase); the obarun-again boot found it in no file of `/var/log`.

## HoltTest guest

**The exception (user, 2026-12-15).** An OS branch adds no farm guests
(docs/os-branches.md). For Obarun the user allowed one, as for KaOS: an
`obarun` guest for HoltTest1, built on ONE big farm host and kept there,
never put in the vm-store (no `vm-store publish`, no other host's copy). It
is the rehearsal's install as `obarun-bootstrap.sh` leaves it, booted once.

**Where.** Cinqcent (`pick-host --reserve 11 4 --needs rescuer --needs
debs`: the small hosts' ceilings are 9 GiB, and the estimate was D 11),
`~/backotter-work/vms/obarun` (5.1 GiB). The ISO and the rescue image
(`peppermint-rescue/rescue-test.img`, the rehearsal's) were copied from
Clementi to Cinqcent's `/bkoscratch/rebuild-inputs/obarun/` (the ISO's
sha256 checked there).

**How it is built.** `GUEST_OUT=DIR obarun-bootstrap-qemu.sh TEST_IMG ISO
WORK_DIR [PORT]` (9ff40725, a55767c7), from `~/backotter-work/obarun-wt`
under `cmp-run.sh --reserve 8 12`, `WEAR_TAG=obarun:holttest`, DISK_DIR
on /bkoscratch. The rehearsal's install with these differences:

- **The disk is virtio-blk** (`TARGET_BUS=virtio`, `/dev/vda`, serial
  BKOOBARUNTEST, on the root bus). mkinitcpio's `autodetect` keeps the
  modules of the devices the install saw (the stick's modaliases resolved
  against the target's kernel), so an NVMe install's image has no
  `virtio_blk`, and ht1.sh boots every guest on virtio. The guest's boot
  checks its image with `lsinitcpio` for `virtio_blk` and `virtio_pci`
  (or modules.builtin). `obarun-bootstrap.sh`'s own image check can't ask
  for `virtio_blk`: its list is the drivers whose module the stick's sysfs
  names, and the rescue stick's kernel has `virtio_blk` built in (no module
  link), so its list was `virtio_pci` alone. Guest build 1 failed on a
  check that read that list; the install was fine. (On the testbeds the
  stick names `nvme`, a module: rehearsal 2's list.)
- **The firmware is vm-run's `--uefi --no-secure-boot`:** `OVMF_CODE_4M.fd`
  on a plain q35 (no SMM; `hpet=off` stays), with `OVMF_VARS_4M.fd`'s
  store, so grub-install's `obarun` entry is in the store HoltTest boots.
- **The boots:** rescue, as in the rehearsal; then `obarun`, the disk
  alone, the passphrase typed, with the rehearsal's checks; no
  `obarun-again`. Then a clean power-off, the store read back
  (virt-fw-vars: `obarun` for `\EFI\obarun\grubx64.efi` on a partition,
  ht1.sh's `GV_ENTRY`), and DIR made as `DIR.part` and renamed.

| file | what |
|---|---|
| `obarun.qcow2` | the installed disk after the clean power-off (`qemu-img convert`) |
| `uefi-vars.fd` | the store, with the `obarun` entry (EFI/BOOT/BOOTX64.EFI is there too) |
| `vm-run-options` | `--uefi --no-secure-boot` |
| `id_ed25519`, `.pub` | root's login key |
| `luks-passphrase` | the volume's passphrase, as typed (24 lower-case letters and digits, no final newline) |

Guest build 2 PASSed (2026-12-15, Cinqcent): bootstrap 454 s; root's SSH
27 s after power-on; 66: 52 services enabled, 19 up, 33 done. Logs:
Cinqcent `/bkoscratch/obarun-wt/guest2.log`, `guest2/state/`.

ht1.sh types `luks-passphrase` on the keyboard through QEMU's monitor
(every 30 s from 25 s until SSH answers), as for KaOS, and gives it to
`vm-mount --key` and load's `--key-file`. Its boot-state check (`BOOTSTATE`)
has a 66 branch (9ff40725): PID 1 `66-scandir` and a `66` command; each
service `66 status` lists as enabled is asked `66 status NAME` for its
Status line, waited for (300 s at most) while one is starting, stopping,
finishing or restarting, then `down NAME` for each neither up nor done
(test_holt.py `Ht1BootState66`). Root's login shell is zsh: what ht1.sh
sends runs under it. Checked on the guest: zsh splits command
substitutions as sh does, and a pattern with no match is an error for that
command only (HEALTH's `ls /mnt/*/bko-holt/load.log` on the source, a line
ht1.sh filters out), so nothing else needed changing.

**bko-holt.** holt-bin's promoted Linux build has no Obarun row, so the run
takes `HT_HOLT=/bkoscratch/obarun-wt/holt-9ff40725/bko-holt`, built on
Cinqcent from this branch at 9ff40725 (holt/ as da717f27) by
`build-holt.sh linux` (Rust 1.94.1, static glibc; sha256 a6685a05a6be...,
`info.json` beside it).

## HoltTest1 result

Host Cinqcent; guest `~/backotter-work/vms/obarun`; run `obarun2`
(2026-12-15), `ht1.sh obarun obarun2` from `~/backotter-work/obarun-wt`
(a81fa5ba) under `cmp-run.sh --reserve 11 4`, `WEAR_TAG=obarun:holttest`,
`HT_PORT=2694`, `HT_HOLT` as above; rustic-bko the shipped set's (round
rel18). **`RESULT: PASS`**: the source booted through its own NVRAM entry
and was dumped; the backup (1.7G); the refusals and the dry run wrote
nothing; partition, assemble (LUKS2), format, mount, restore, boot and
close passed; the restored disk unlocked at the encrypt hook's prompt and
booted alone through the source's `obarun` entry; boot state `66` on both
sides (no service down); health as the source's (`no swap` on both: the
install has none).

- **fsmeta: 0 differences, 407 from the boot stage**: `var/log/bko-holt`
  and its `load.log` (load's log), `var/log` and `tmp` (directory times),
  `boot/initramfs-linux.img` (`mkinitcpio -P`), 399 under `boot/grub`
  (grub-install and grub-mkconfig), `boot/EFI/obarun/grubx64.efi`
  (grub-install again: the same bytes, a new mtime) and
  `boot/EFI/BOOT/BOOTX64.EFI` (load renews GRUB's fallback copy; judge.py
  excuses it by its rule for an ESP at /boot).
- **judge: 0 differences of 558 fields, 10 ignored**: the rebuilt
  initramfs's size; the dumps' times (`generated`, `time.measured_at`);
  usage (the XFS's free blocks and inodes, the two mounts' used and
  available bytes); XFS's allocated-inode count.
- RAM-disk peak 5.77 GiB, memory 2.5 GiB anon (ram-sizes.tsv's row: D 7,
  M 4, measured).
- Records: Cinqcent `/bkoscratch/holttest1d/obarun2/obarun` (report.txt,
  logs/, dumps/, the fsmeta records); console log
  `/bkoscratch/obarun-wt/obarun2.log`.

The first run, `obarun1` (the same binaries), FAILed on one fsmeta
difference only: `boot/EFI/obarun/grubx64.efi`'s mtime. judge.py had no
rule for grub-install's directory in an ESP at /boot for Obarun (Gentoo's
`boot/EFI/gentoo` is one); a81fa5ba adds `boot/EFI/obarun` (judge-test.py
`FsObarun`). Its judge figures were obarun2's. Its kept state is
`/bkoscratch/holttest1d/obarun1/obarun` (5.7 GiB).

The user approved this restore output on 2026-12-15.

## Real run (g3)

**BackShot1 on g3, 2026-12-15: PASS** (the user: "Run BackShot1 on g3";
the erase of serial `TTSMA259LX00914` confirmed for this run). g3 is the
GMKtec NucBox G3 Pro, i3-10110U, SATA disk TWSC TSC10N512-H6Q10S
`TTSMA259LX00914` behind Intel's AHCI controller, NIC Intel I226-V (`igc`),
UEFI, Secure Boot off (read on the stick: `SecureBoot` 0). Driven from
Bigfoot (`linux-og`) with this branch's `backshot1` (66 arm), state and logs
in Bigfoot `~/backotter-work/obarun-g3/`; the run's record in
`~/backotter-work/backshot1-runs/TTSMA259LX00914/obarun-20261215-175515`.
Times UTC (local is an hour later). bko-holt is this branch's
(`/bkoscratch/obarun-wt/holt-9ff40725/bko-holt` from Cinqcent, sha256
a6685a05a6be...; `holt/` unchanged since 9ff40725), rustic-bko the promoted
7098bc27ea65....

Before the erase: g3 ran the Ultramarine test install restored on
2026-12-14, no other login, Bigfoot's g3 lock stale (its pid gone).  The
disk drivers on paper, as KaOS's for the x13: the stick's sysfs names only
`ahci` for the disk (its kernel has sd built in, no module link), and Arch's
kernel on the ISO (7.3.6) has `ahci`, `libahci`, `libata`, `sd_mod` and
`scsi_mod` built in (modules.builtin) and `igc` as a module, so
`obarun-bootstrap.sh`'s checks hold for g3 with no change.

| Step | |
|---|---|
| Install | `backshot1 --on g3 bootstrap bs-obarun obarun-bootstrap.sh --erase-serial TTSMA259LX00914 --input clementi:/bkoscratch/rebuild-inputs/obarun/obarun-JWM-2026.12.01-x86_64.iso --ok BKO-OBARUN-INSTALL-OK -- {SERIAL} {INPUT:...} {KEYS} {HOST}`: 16:32 to 16:42, `BKO-OBARUN-INSTALL-OK` (the ISO's sha256 on the stick 4.5 min, the erase 16:37, obinstall-cli 5 min). Kernel 7.3.8-arch1-1; `disk drivers ahci (and dm_crypt, xfs)`; `enp1s0's driver igc is in the installed system's kernel`; the image has the encrypt hook, cryptsetup, dmsetup, dm_crypt, xfs |
| First boot | `backshot1 reboot` (the stick's switch to "internal"); the passphrase typed by the user at the encrypt hook's prompt (pushed for at 16:43; the first `wait-host` gave up after 60 min with nothing typed, the second found it); `Obarun Linux`, the firmware's `obarun` entry |
| Adopt | 66 arm: `obarun, under 66`, hostname g3, `no avahi frontend for 66 ... mDNS skipped`; family E (`cryptroot:...:E`), the bs1key hook and mkinitcpio -P; the second adopt changed nothing |
| Unlock | `restart`: back in 78 s with nothing typed, `UNLOCK=drive` (family E) |
| Backup | `hold on` (`HOLD=none`: no logind under 66), `preflight` OK, `phase1 --detach`: run `obarun-20261215-175515`, 128,195 files, 3.5 GiB, 1.6 GiB added to Bigfoot's REST store, `check` with all data read: no error (17:55 to 17:57) |
| Restore | `cycle obarun-20261215-175515 1 --erase-serial TTSMA259LX00914 --hold`: plan PASS; phase 2 17:59:48 to 18:01:50, `RESULT: PASS`, the plan wrote to sda alone, the restore stage 50 s, rustic-bko's diff 0 differences (113,208 files, 9,679 dirs, 14,987 symlinks); the boot stage: mkinitcpio -P, grub-install, grub-mkconfig, the `obarun` and `UEFI OS` entries |
| Verify | restored boot unlocked by the drive's key, up by 18:02:50. First verify: FAIL on 2 files only (below); after the fix, `bs1-verify`: **`RESULT: PASS`** (18:07:47): 137,874 files compared, 0 missing, 9 added, 410 changed, 0 xattrs, none unexpected; hostname, the restored sda, the boot finished (`66-finished`), no service failing, swap, the firmware booted the restored ESP's entry, package list unchanged, LUKS opened by the drive's key, `bko-holt dump` works |

**The two files the first verify held** (`changed: 412, of which
unexpected: 2`): `etc/hostname` and `etc/localtime`, the same bytes (and
link target), mode and owner, with the restored boot's mtime.  66's
boot@system runs `local-sethostname` (writes `/etc/hostname` from
`HOSTNAME`) and `local-time` (`s6-ln -nsf /usr/share/zoneinfo/${TZ}
/etc/localtime`) at every boot; the baseline's mtimes were the boot before
the backup's.  A boot change, not the restore's: bs1-manifest's
`BOOT66_REMADE` (723b75db, test `Boot66Churn`) lets each through with a new
mtime only, when the baseline has its writer; verify was run again on the
same boot after `stage`.  The expected differences, by directory: 398 under
`boot/grub` and 2 under `boot/EFI` (grub-install, grub-mkconfig), the
initramfs (mkinitcpio -P), `var/log` (17 changed, 9 added: the boots' and
load's logs), 3 under `var/lib`, `etc/resolv.conf` (connman), `tmp`, and
the two above.  Restore output is unchanged: nothing in `holt/src`.

Notes for a rerun: g3 is reached through Bigfoot's `/etc/hosts` line for
`g3.local` (or by its MACs' ARP entries), not mDNS; no sleep hold exists
under 66, and nothing suspended g3 during the run.

## Gate

| Step | State |
|---|---|
| Design doc | this file |
| QEMU rehearsal | PASS 2026-12-15 (run 2, Clementi) |
| bko-holt support | done 2026-12-15: osrel row, scenario, 66 arm in BackShot1's scripts (no restore output change) |
| Adversarial review | done 2026-12-15 (High, Opus): nothing serious in a6e7f5d1; its script findings fixed in a274bac5 |
| HoltTest + fsmeta/judge, user approval | HoltTest1 `obarun2` PASS 2026-12-15 (Cinqcent; fsmeta 0 differences, judge 0 of 558): approved by the user 2026-12-15 |
| BackShot1 (testbed the user names) | PASS on g3 2026-12-15 (run `obarun-20261215-175515`; "Real run (g3)"; the user: any testbed counts) |
| bs1-all.md row, memory note | rows.json `lib-obarun-g3` and bs1-all.md's g3 lane, 2026-12-15; memory note: the parent session's |
