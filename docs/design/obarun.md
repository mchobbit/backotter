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

## Still unverified

- Real hardware: the testbed's NVMe and NIC drivers (the script checks
  them against the installed kernel and stops if one is missing).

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

## Gate

| Step | State |
|---|---|
| Design doc | this file |
| QEMU rehearsal | PASS 2026-12-15 (run 2, Clementi) |
| bko-holt support | not started |
| Adversarial review | not started |
| HoltTest + fsmeta/judge, user approval | not started |
| BackShot1 (testbed the user names) | not started |
| bs1-all.md row, memory note | not started |
