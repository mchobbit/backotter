# pearOS NiceC0re 2026.11 on the Thinkpad (BackShot1)

2026-12-11. `testvm/realworld/pearos-bootstrap.sh` installs pearOS NiceC0re
2026.11 (`pearOS-NiceC0re-2026.11-x86_64.iso`, sha256
`9f3cab6015c99cf013d4a0d62a04312809c6a2d21999a00463ebbb6ea125452c`) on the
A100 from the rescue stick. It lays the disk out the way the ISO's own
installer does when a person picks "Erase disk" and "Encrypt system". That
installer is Calamares 3.4.2-3 with kpmcore 26.08.3, and pearOS's own
shellprocess scripts. The result is a stock installer-made system for
BackShot1. `pearos-bootstrap-qemu.sh` rehearses the install and bs1-adopt
in QEMU. Unit tests are in `testvm/test2/tests/test_pearos_bootstrap.py`.

**The QEMU rehearsal passed (rehearsal 3, 2026-12-12, all three boots).**
Rehearsal 1 stopped at the write guard; rehearsal 2 failed only at a
case-sensitive sshd -T check (see "Rehearsal"). The Thinkpad has not been
touched by the rehearsal; the real run is under "Real run".

**os/pearos is ready to merge (2026-12-12).** The OS-branch gate
(docs/os-branches.md), item by item:

- design doc: this file;
- QEMU rehearsal: PASS (rehearsal 3, chopin);
- bko-holt: pearOS's os-release says `ID=arch`, so it is already
  supported as Arch Linux (no osrel.rs row). The key-file keyslot fix
  (8da7317e, 4a57881c) has unit tests and a scenario
  (`luks1_mkinitcpio_files_key_file_pearos`) and passed its adversarial
  review;
- restore output: the fsmeta/judge comparison of old and new bko-holt
  showed no difference; the user approved the change;
- HoltTest: waived by the user; the farm guest pearos2611 was added
  anyway (user's override) and its first HoltTest cell PASSed, its corpus
  dump is in and its hold released;
- the A100 run: the second restore asked for the passphrase only at GRUB;
  verify's only unexpected files were pearOS's own boot churn, which
  bs1-manifest now expects;
- `docs/design/bs1-all.md` row 50 and a memory note.

`t2 self-test` on the merged head (72881135 + 3d8c8ea3) fails only in
test_mocaccino_bootstrap, test_rescue_bin and test_img_round_run, which
failed the same way before this branch's guest work and touch nothing of
pearOS. The main machine merges it with `--no-ff`.

The script takes the same arguments as kubuntu-bootstrap.sh: `SERIAL ISO
KEYS_DIR HOSTNAME`. KEYS_DIR holds the same files: `authorized_keys`,
`ssh_host_ed25519_key{,.pub}` and `disk-passphrase`. The disk checks are
also the same, plus ZFS:

- It picks the target disk by serial and refuses a USB disk.
- It refuses a disk that is mounted or that holds the stick, the ISO or the
  keys. A ZFS dataset holding the ISO or the keys counts as on the disks
  under its pool's devices.
- It refuses a disk with a device of an imported ZFS pool on it (lsblk
  shows no mount point for those; kubuntu-bootstrap.sh doesn't check).
- Before the wipe, it stops if an md array or an LVM volume on the disk also
  sits on another disk.
- It closes or stops the holders that sit only on this disk (crypt, LVM,
  md), children first.
- Each check stops the run if its own command fails.

## Release, source, checksum

| Fact | Value | Where it came from |
|---|---|---|
| Release | pearOS NiceC0re 2026.11 (os-release `NAME="pearOS NiceC0re"`, `VERSION="26.11"`, `ID=arch`, `IMAGE_VERSION=2026.11`; branding version 26.08) | The squashfs's `/etc/os-release` and `branding.desc` |
| Source | https://pearos.xyz/nicecore/ (the page signs its download links) | The task brief |
| Checksum | sha256 `9f3cab60…25452c`, pinned in the script as `ISO_SHA256` | The task brief; it matches the copy on cinqcent |
| Signature | None. There is no GPG signature, so the pinned sha256 is the only check on the image. | The task brief |
| Copy | `m@cinqcent.local:/bkoscratch/rebuild-inputs/pearos2611/` | The task brief |
| Base | Arch, archiso. Kernel `linux-cachyos-lts` 6.18.60-2, mkinitcpio 42.2, GRUB 2.16, cryptsetup 2.8.8, systemd 262.2, Plymouth | The squashfs's pacman database and `/usr/lib/modules` |

Each fact below was read from the ISO itself:

- `arch/x86_64/airootfs.sfs` was extracted on cinqcent, and the facts come
  from its `/etc/calamares` and `/usr/share/calamares/modules`.
- The Python modules came from `/usr/lib/calamares/modules/*/main.py`.
- The C++ modules (partition, keyboard, machineid, luksbootkeyfile,
  initcpio, removeuser, umount) came from the strings in their plugins.
- pearOS's own scripts came from `/usr/local/bin` and
  `/etc/calamares/scripts`.

The script pins every installer file it replays by sha256 (`PINS`, 42
files). It stops before the erase if any of them differs.

## Layout

UEFI, GPT. This is kpmcore's `doAutopartition` with pearOS's
`partition.conf`, which sets these options:

- `efi.mountPoint` is `/boot/efi`, `efi.recommendedSize` is 300MiB and
  `efi.label` is "EFI".
- There is no `partitionLayout` and no `luksGeneration`. The shipped
  default conf documents "The default is luks1".
- `initialSwapChoice` is none, `defaultFileSystemType` is ext4, and LVM is
  off.

| Part | Start, size | GPT name | Contents | Mount |
|---|---|---|---|---|
| p1 | 2 MiB, 300 MiB | `EFI` | FAT32 (`mkfs.fat -F32 -I -v`), no FAT label | `/boot/efi`, `defaults,umask=0077` (mount.conf's efi entry) |
| p2 | the rest, to `alignEndSectorTo4K(total-67)` | `root` | LUKS1 (`cryptsetup -s 512 --batch-mode --force-password --type luks1 luksFormat`), opened as `luks-<UUID>`, holding ext4 (`mkfs.ext4 -qF`) with no label | `/`, `defaults` |

- `/boot` is inside LUKS, so GRUB opens the volume (cryptodisk) and asks for
  the passphrase.
- There is no swap.
- `/tmp` is a tmpfs (`defaults,noatime,mode=1777`) when the root's disk is
  an SSD. That comes from the ssd entry of fstab.conf's `tmpOptions`. The
  A100's NVMe is an SSD.
- `/etc/crypttab` is `luks-<UUID> UUID=<UUID> none luks`. The key field is
  none because the fstab module runs before luksbootkeyfile, and the
  options field is the default crypttabOptions.
- luksbootkeyfile then makes `/crypto_keyfile.bin` (2048 random bytes, mode
  600) and adds it as a second key slot.
- initcpiocfg builds `/etc/mkinitcpio.conf` from the live system's file. It
  sets these lines:
  - `HOOKS=(base udev autodetect microcode kms modconf block keyboard keymap consolefont plymouth encrypt filesystems fsck)`
  - `MODULES=()`: the image's `i915 amdgpu vmwgfx virtio_gpu` are dropped.
  - `FILES=(/crypto_keyfile.bin)`
  - `BINARIES=()`
- The initramfs carries the key file, so the encrypt hook opens `/` without
  asking again. pearOS's encrypt hook is the stock one and uses
  `/crypto_keyfile.bin` by itself.
- grubcfg writes these settings:
  - `GRUB_CMDLINE_LINUX_DEFAULT='quiet cryptdevice=UUID=<U>:luks-<U> root=/dev/mapper/luks-<U> splash loglevel=3'`.
    There is no dracut and no systemd hook, so it uses the `cryptdevice=`
    form. `loglevel=3` is carried over from the image's own line.
  - `GRUB_DISTRIBUTOR='pearOS NiceC0re'`. pearOS's alg-finalisation later
    rewrites it to `"pearOS NiceC0re"`.
  - `GRUB_ENABLE_CRYPTODISK=y`, written in place of the image's commented
    line.
- The bootloader module runs `grub-install --target=x86_64-efi
  --efi-directory=/boot/efi --bootloader-id=pearOS_NiceC0re --force`. It
  copies `EFI/pearOS_NiceC0re/grubx64.efi` to `EFI/boot/bootx64.efi`, then
  runs `grub-mkconfig -o /boot/grub/grub.cfg`.
- **An earlier pearOS's firmware entry (x13, 2027-01-01):** the image's
  GRUB 2.16 makes no entry when the firmware has one with the same loader
  path, even if that entry names an erased partition ("GRUB already
  registered with EFI"). A second install on the same PC would then have no
  entry of its own. So the script deletes earlier pearOS entries just before
  `grub-install`. The installer doesn't.

## How the script replays the installer

The exec sequence is `partition mount unpackfs machineid fstab locale
keyboard localecfg luksbootkeyfile luksopenswaphookcfg
shellprocess@algmkinitcpio initcpiocfg initcpio removeuser
shellprocess@pear-autouser displaymanager networkcfg hwclock
services-systemd packages shellprocess@chwd grubcfg
shellprocess@remove-livecd bootloader umount`. The script checks it against
settings.conf, and the script's header documents each step.

- **Live system.** The live system is the squashfs under a tmpfs overlay,
  chrooted into. The target is mounted inside it at
  `/tmp/calamares-root-*`, so that the live tools see it as the installer's
  do.
- **pearOS's shellprocess instances.**
  - The script runs the commands the ISO's own conf files give. It reads
    them with the live system's python3 and yaml, and their sha256 pins
    their content.
  - Each `${ROOT}` is expanded, and each command runs through `/bin/sh -c`
    under its timeout. Commands for the target run in the target. Commands
    with dontChroot true run on the live system, where they call
    `arch-chroot`.
  - A command with a leading `-` may fail. Any other failure stops the run,
    as it stops Calamares.
  - The four instances do this:
    - **algmkinitcpio:** `alg-preset`, then `alg-remove-nvidia`. The second
      removes `linux-cachyos-lts-nvidia-open nvidia-utils egl-wayland` when
      lspci shows no NVIDIA card, which is the case on the A100's N100 and
      in QEMU.
    - **pear-autouser:**
      - Copies the installer files into the target.
      - Adds the first-login autostart `xyz.pearos-post-install.desktop` to
        `/etc/skel`.
      - Makes the user `default`, with password `pearos`, in the groups
        wheel and autologin.
      - Runs a `%wheel` sed on sudoers. It matches nothing, because
        pearOS's sudoers has `(ALL:ALL)`.
      - Appends `default ALL=(ALL) NOPASSWD:ALL` to `/etc/sudoers`.
    - **chwd:** `chwd-install`.
    - **remove-livecd:** `alg-finalisation`.
- **Python modules.** These are replayed line for line from their 3.4.2
  code: fstab, localecfg, initcpiocfg, grubcfg, displaymanager, networkcfg,
  hwclock, packages, mount, unpackfs and bootloader.
  - **displaymanager:** configures both plasmalogin and SDDM. There is no
    users module, so there is no autologin user: the module only removes
    `User=` and sets `Session=plasma`. alg-finalisation then overwrites
    `/etc/sddm.conf` with `User=default`, `Session=plasma.desktop`.
  - **packages:** runs `pacman -Rs` on each package in turn. All eight
    are installed in the image (arch/pkglist.x86_64.txt), so all eight
    leave the target; a removal that fails (a dependency blocking it)
    only produces a warning. None of them owns `/usr/local/bin/alg-*`,
    `/etc/calamares/scripts` or `/usr/share/pearOS-installer`, so the later
    shellprocess steps still find their files. arch-install-scripts
    leaves the target, but chwd's `arch-chroot` runs on the live system
    (`dontChroot: true`), so that step is unaffected.
- **C++ modules.** These were read from their strings and the 3.4.2
  behaviour that mocaccino-bootstrap.sh replays:
  - **machineid:** writes the two entropy files (512 bytes each), runs
    `systemd-machine-id-setup --root`, and links D-Bus's machine-id to it.
  - **keyboard:** writes `KEYMAP=us`, the X11 `00-keyboard.conf` and
    `/etc/default/keyboard`. The last is in 3.4.2's form
    (SetKeyboardLayoutJob.cpp, writeDefaultKeyboardData): an `XKBOPTIONS`
    line only with an additional layout, so none here, and
    `BACKSPACE="guess"` straight after `XKBVARIANT`. The ISO's plugin has
    `XKBOPTIONS="` but no `XKBOPTIONS=""` literal, which matches that form
    and not 3.2's.
  - **locale:** links the zone and writes `/etc/timezone`.
  - **luksbootkeyfile:** makes the key file described under "Layout".
  - **initcpio:** runs `mkinitcpio -p linux-cachyos-lts`.
  - **removeuser:** runs `userdel -f -r liveuser`.
  - **umount:** copies no log.
- **What a person picks:** "Erase disk", "Encrypt system" with the
  passphrase from KEYS_DIR, time zone Europe/Paris, every locale value
  en_US.UTF-8, and the US keyboard. These are the same choices as the other
  bootstraps.

Deliberate departures, all listed in the script's header:

1. **BackShot1's own steps, done last:**
   - `/etc/hostname` becomes HOSTNAME. A stock install keeps the image's
     "pearOS-Live-System", because there is no users module. pearOS's
     first-login setup would write the person's choice later.
   - Root gets `authorized_keys`.
   - The fixed ed25519 host key is installed, and `ssh-keygen -A` makes the
     other host keys.
   - avahi-daemon is enabled (installed, not enabled, in the image).
   - No sshd drop-in is written. The image's `sshd_config` has no
     `Include`, so a drop-in would be ignored, and it already says
     `PermitRootLogin prohibit-password`. sshd.service is already enabled.
2. **The live session's `/etc/resolv.conf`** (NetworkManager's, from DHCP)
   is replaced by the stick's own, copied into the live overlay.
   networkcfg copies it into the target, and arch-chroot binds it for
   chwd-install.
3. **rsync's `--progress` is left out.** It only feeds Calamares's progress
   bar. The squashfs is bind-mounted rather than loop-mounted by unpackfs.
4. **Processes left in the chroots get TERM before the unmount.** The main
   one is gpg-agent from alg-finalisation's `pacman-key --init`.
5. **No os-prober departure is needed.** GRUB 2.16 keeps os-prober off, and
   the image only has `#GRUB_DISABLE_OS_PROBER=false`. The script still
   stops if grub.cfg lists another disk's system.

Stock behaviour that is written down and left alone (the user decided on
2026-12-12 to keep all of it stock, the SSH password login and tty1's root
autologin included):

- Root's password is empty in the image's `/etc/shadow`.
- The user `default` has password `pearos` and passwordless sudo.
- sshd is enabled in the image and accepts passwords, because Arch's
  `sshd_config` leaves `PasswordAuthentication` at its default. So a stock
  pearOS install is root-equivalent over SSH to anyone on the LAN who knows
  the published default. The Thinkpad sits on the user's LAN during a run.
  Kept stock (user, 2026-12-12): BackShot1 does not set
  `PasswordAuthentication no`.
- tty1 logs root in with no password. The image keeps archiso's
  `/etc/systemd/system/getty@tty1.service.d/autologin.conf`
  (`agetty --autologin root`). alg-finalisation removes only SDDM's
  autologin, `g_wheel`, the polkit rule and root's `.zlogin` and
  `.automated_script.sh`, and no package the packages module removes owns
  the drop-in. So anyone at the Thinkpad's console gets a root shell with
  Ctrl+Alt+F1. Kept stock (user, 2026-12-12).
- The image also enables other live-session units: choose-mirror,
  livecd-talk, reflector, cloud-init, systemd-networkd beside
  NetworkManager (archiso's `20-ethernet.network` is still there), and
  vboxservice and vmtoolsd.
- The first boot logs `default` in to Plasma automatically. Plasma then
  runs `bin_post`, which copies `post_setup` into `/usr/local/bin` with sudo
  and opens pearOS's Electron first-login setup. A BackShot1 backup taken
  after that boot includes those changes. The setup itself is a person's
  step at the desktop and is not run.

## Expected bs1-luks family: A (attended)

The expected record is `family=A generator=mkinitcpio volumes='' own='luks-<U>:<U>'`,
with the reason `GRUB asks for the passphrase of luks-<U> before Linux:
/boot is inside LUKS (GRUB_ENABLE_CRYPTODISK=y in /etc/default/grub)`.

- bs1-luks's mkinitcpio (family E) branch sees `FILES=(/crypto_keyfile.bin)`
  and an early encrypt hook. It therefore treats the volume as **own**:
  the initramfs opens it with no one typing.
- `lk_grub_luks` then puts `grub_luks_reason` first in the unhandled list.
  GRUB asks before Linux and nothing on the drive can answer it, so the
  install is **family A**.
- This is the same case as Manjaro's GRUB cryptodisk: bs1-all.md row 9,
  commits 490571c (holt's key-file keyslot) and c4917fc (GRUB LUKS
  attended). backshot1's cycle refuses an attended record ("restore it by
  hand"), so the backup and restore are done by hand.
- bs1-adopt's `pkg_install` on pacman (`ID=arch`) has nothing to install:
  openssh, python, util-linux and avahi are all in the image.

A hands-free pearOS would need what Manjaro or Guix would need: GRUB's
`cryptomount -k` with a key from the drive, as family G does. It is not
built.

## What only a rehearsal can tell (unverified)

- The commands the C++ modules run, which come from their strings and the
  3.4.2 behaviour rather than from source on the ISO:
  - machineid's entropy size: assumed to be max(poolsize, 512) bytes.
  - That the keyboard job still writes files when `useLocale1` is on (a
    Wayland live session).
  - luksbootkeyfile's `luksAddKey` form.
  - That initcpio fixes permissions before mkinitcpio runs.
- That `arch-chroot` from the live overlay works under the stick's kernel.
  It needs `unshare --pid` and a mount point at the target.
- What chwd-install gets. It depends on the network and the mirrors, and
  the image's sync databases date from 2026-11-11. The packages module may
  already have removed `/etc/calamares/scripts/chwd-install` along with the
  calamares package; the command is tolerated to fail either way.
- That `pacman -Rns` of the NVIDIA stack succeeds offline, and what pacman's
  hooks do meanwhile.
- That GRUB's prompt reaches OVMF's serial console with the pearOS theme
  set. The prompt comes from the early config, before the theme loads.
- That the initramfs really asks nothing. The rehearsal types only at GRUB,
  so this is checked by the boot reaching SSH.
- That `lsinitcpio` lists `crypto_keyfile.bin` and `hooks/encrypt` the way
  the script's check reads them.
- Which units fail on a stock boot. The rehearsal writes them down and does
  not check them.
- Whether systemd-resolved's own mDNS fights avahi for HOSTNAME.local.

## Rehearsal

**Rehearsal 1 (2026-12-11) stopped right after unpackfs**, at the write
guard: `the image's /var/lib/dbus/machine-id resolves to /etc/machine-id,
outside the target`. The guard (`check_writes`) resolves every path the
script writes from outside the target as the script itself would follow
it, so the image's own absolute link `var/lib/dbus/machine-id ->
/etc/machine-id` (Arch's dbus) looked like an escape. Nothing writes
through that link: machineid removes it first and makes it anew in the
target. The guard now has three lists:
  - `WRITE_FILES` are written through. The whole path must resolve inside
    the target, so an absolute link there is still refused.
  - `REPLACE_FILES` (the entropy files, `etc/machine-id`,
    `var/lib/dbus/machine-id`, `etc/resolv.conf`) are `rm -f`'d right
    before they are made anew. Only their directory must resolve inside
    the target; their own link may point anywhere.
  - `WRITE_DIRS` must resolve inside the target, as before.

In the image, `var/lib/dbus/machine-id` is the only listed path that is a
link (`etc/localtime` is one too, but only the target's chroot touches
it). The next rehearsal waits for the user's permission.

**Rehearsal 2 (2026-12-11)**: the install, the GRUB-only unlock boot (SSH
52 s after power-on), every layout check and bs1-adopt's family A record
passed. It failed only at the `sshd -T` check, which wanted a lowercase
`permitrootlogin`, while pearOS's OpenSSH prints `PermitRootLogin
prohibit-password` (the setting was right), so the pearos-nodrive boot
did not run. The check now takes either spelling of the keyword. The only
failed unit on the stock boot was bootsound.service; chwd installed no
headers, dkms or nvidia packages (no NVIDIA card).

**Rehearsal 3 (2026-12-12, chopin, commit 02c36eb4): PASS.** All three
boots: the install and its teardown; the GRUB-only unlock boot (every
layout check, bs1-adopt's family A record, a second bs1-adopt changing
nothing, `sshd -T` root by key only); and pearos-nodrive (SSH 36 s after
power-on, `bs1-verify --unlock` says `UNLOCK=attended`, the passphrase in
no file of /etc, /root, /var/log or /boot). The only failed unit was again
bootsound.service. Logs: `chopin:/bkoscratch/pearos-wt/pass3/`.

```
cd /mnt/bko-ram && WEAR_TAG=pearos:rehearse DISK_DIR=/bkoscratch/pearos-wt \
  ~/backotter-work/cmp-run.sh --reserve 8 12 ~/backotter-work/pearos-wt/testvm/realworld/pearos-bootstrap-qemu.sh \
  <rescue test img> <ISO> /mnt/bko-ram/pearos-wt
```

- **Setup:**
  - Run it on a host from `pick-host --reserve 8 12`.
  - The guest has 8 GiB of RAM, NVMe serial BKOPEARTEST and host name
    peartest.
  - The drive is a fake mybig512, staged as the real one is.
  - The SSH port is 2971, which no other bootstrap rehearsal uses.
  - It uses QEMU's user network, which chwd-install needs.
- **Three boots:**
  - **rescue:** runs the bootstrap and checks the teardown and the NVRAM
    entry.
  - **pearos:** boots from NVRAM, with the passphrase typed at GRUB only.
    Then it checks the layout, the initramfs and GRUB settings, the
    removed installer, the user `default` and leaks. bs1-adopt then runs
    twice and must write the family A record above.
  - **pearos-nodrive:** `bs1-verify --unlock` must say `UNLOCK=attended`.
- **Nothing is typed after GRUB.** SDDM's autologin puts the keyboard in
  Plasma and pearOS's setup window.

## The farm guest (pearos2611)

The user decided (2026-12-12) that this branch adds the Test2 guest itself,
so HoltTest can back up and restore pearOS on the farm.
`testvm/make-pearos.sh NAME ISO TEST_IMG WORK_DIR` builds the QEMU farm
guest pearos2611 (rebuild-one.sh's recipe, `--reserve 8 10`; the ISO in
`/bkoscratch/rebuild-inputs/pearos2611`, the rescue image in
`/bkoscratch/rebuild-inputs/pearos2611-rescue/rescue-test.img`). It runs
the rehearsal above in its guest mode: `PEAROS_GUEST=NAME` and
`PEAROS_GUEST_SETUP=FILE` (the farm's setup script).

- The install goes onto a 32 GiB virtio disk (vda, serial BKOPEARTEST)
  with OVMF without Secure Boot, and the host name NAME. The fstab module
  reads vda's rotational flag (1 on the farm), so fstab gets no /tmp line;
  the guest mode's checks follow the flag. The rest is the layout above.
- The pearos boot is the disk alone, the passphrase typed at GRUB by
  console-boot.py. SDDM logs `default` in to Plasma as on the A100, so the
  first-login `bin_post` runs once (its `post_setup` copy and npm log are
  in the image). The setup script then runs in adopt's place:
  - root gets a password (`root-password`; the image's is empty, and SSH
    stays key-only by the image's own `PermitRootLogin prohibit-password`);
  - multi-user.target becomes the default, so the later boots start no
    Plasma autologin and no first-login setup;
  - `console=ttyS0,115200n8 console=tty0` goes after the installer's
    `GRUB_CMDLINE_LINUX_DEFAULT` words, then `grub-mkconfig`. The kernel's
    messages reach the serial log, and tty0, the last `console=`, stays
    /dev/console. The encrypt hook asks nothing while the key file's slot is
    there; if a restore lost it, the hook would ask on the screen, where
    nothing types, and the boot fails rather than being typed past
    (8da7317e's case).
  No drive or nodrive boot; the run prints `INSTALLED`.
- A check boot then boots the guest as `vm-run-options` says, with
  `--snapshot`, types the passphrase at GRUB's prompt on the serial console
  (OVMF's console, as in the rehearsal) and checks it over SSH
  (`check-boot.txt`): no failed unit but bootsound.service, the command
  line, ext4 on luks-<UUID>, LUKS1 with two key slots (one the key file),
  crypttab, mkinitcpio.conf, the NVRAM entry booted, and no prompt after
  GRUB's on the serial log. Then the qcow2 snapshot `fresh-install` is
  taken.

Everything else stays stock: `default`/`pearos` with NOPASSWD sudo,
sshd's password logins (the guest is only on QEMU's user network), tty1's
root autologin, and the live session's units (reflector rewrites the
mirrorlist at boot, cloud-init, choose-mirror).

The guest dir holds `pearos2611.qcow2`, `console-passphrase`,
`root-password`, `id_ed25519` (root's key), `uefi-vars.fd` and
`vm-run-options`: `--uefi --no-secure-boot --guest-vars uefi-vars.fd --memory 4096`.
No `--disk-serials`: nothing in the install names the disk by its serial
(fstab and crypttab use UUIDs, and GRUB's image uses `cryptomount -u`).

Test2 registered it as a held guest (`testvm/test2/holds.json`) until its
corpus dump was in; the hold is released (2026-12-12). It is a
GuestTest2 guest (pacman, S-pac/L-grub/K-pac, `established` false) and a
HoltTest2 source of family A (`holt/spec.json`: linux, uefi,
nvboot-efivars.sh and console-boot.py; ht1.sh finds `console-passphrase`
and types it at the source's and the restored disk's GRUB). The
holttest1all batch's h1all line has it too. Its estimates and its
ram-sizes.tsv row (D 19) are omarchy's until measured. Releasing it took:
build it on Chopin, publish it (vm-store), run its first HoltTest cell, add
its corpus dump (`holt/tests/corpus/README.md`, Adding a source), then
delete its holds.json line; all done (below).

### Built, published, first cell (2026-12-12)

- Build on Chopin (user's choice) from `~/backotter-work/pearos-wt`
  (os/pearos 5481df10), `cmp-run.sh --reserve 8 10`, Kubuntu's Dec 10
  `rescue-test.img` copied to `/bkoscratch/rebuild-inputs/pearos2611-rescue/`:
  install 875 s, every check-boot line ok (LUKS1 with two key slots, one
  `/crypto_keyfile.bin`; only bootsound.service failed), `pearos2611.qcow2`
  11G, snapshot `fresh-install`.
- `vm-store publish pearos2611` on Chopin (user's OK, 2026-12-12):
  version `ib2aef2dabb498d85`, linked on cinqcent, cage, czerny, choubox
  and clementi; copland refused for room (84 GiB free against its 100 GiB
  floor) and was left alone; Bigfoot gets it at the next `vm-store push`.
- First HoltTest cell by hand on cinqcent (pick-host), ht1.sh from the
  `-wt` copy, `pear1`, promoted holt-bin 25848b09 (has 8da7317e and
  4a57881c): **RESULT: PASS**. Every load stage exit 0; the plan
  re-added the `/crypto_keyfile.bin` keyslot; fsmeta 0 differences (415
  from the boot stage); the restored disk booted by itself through the
  source's NVRAM entry and answered SSH; dumps agree (0 differences of 578
  fields). Ledger row `cinqcent-20261212T171721Z-4d2824dc`; run kept in
  `cinqcent:/bkoscratch/holttest1d/pear1/pearos2611`.
- Corpus dump (2026-12-12, `holt/tests/corpus/README.md`, Adding a
  source), on cinqcent (pick-host) from the `-wt` copy:
  `collect-dumps.sh --sources` took `pear1`'s dump (PASS, image same);
  corpus_build twice gave the same bytes (14 identifiers, a plan of 128
  lines, nothing scrubbed or filled, check_plan ok); `--scan` 0 findings
  on every host and on Bigfoot. golden_plans' `report` named only
  pearos2611 (`new`, no invariant broken); blessed `plan.txt` and
  `plan.json`, no other guest's files changed. Then its holds.json line
  was deleted: Test2 runs its cells now.

### What GuestTest2 found (2026-12-26)

Both runs (`t2v-20261214T0530-a4ad` on Czerny, 401 packages;
`t2v-20261225T0654-dcbb` on Clementi, 492) updated and rebooted the guest,
and FAILed only on `degraded`, bootsound.service and log lines not yet
accepted. The unit is pearOS's own (package pearos-bootsound 26.6.2-1,
unmodified): at every boot it runs `mpv --volume=80
/usr/share/extras/boot-sound.wav`, with no condition on a sound card. The
farm's VM has no sound card, so mpv says "Could not open/initialize audio
device" and exits 2 (the same command run on the read-only image without
`/dev/snd`; with `--ao=null` it plays). It is not a fault on every pearOS
install: on the A100, which has a sound card, both backups' baselines and
both restored boots list no failed unit and systemd says `running`
(make-pearos.sh's comment that names the A100 is wrong). The unit stays
as it is, and `testvm/test2/guest/limits.json` classes its two lines for
pearos2611. The updates showed no keyring, signature, mirror or cloud-init
error. The image also enables qemu-guest-agent.service, which waits 90 s
for a virtio port that vm-run doesn't give, so each boot takes that long
to settle ("Dependency failed for QEMU Guest Agent"; not a failed unit).

## Real run (the Thinkpad)

**Done 2026-12-12, from Bigfoot (linux-og), attended.** Result: the
install, the backup and the restore all ran; verify FAILED on 3 files that
pearOS's own boot rewrites, and the restore lost the key file's keyslot.

- Install: `pearos-bootstrap.sh` (b7746649) from the stick, 7 min,
  `BKO-PEAROS-INSTALL-OK`, NVRAM `Boot0027 pearOS_NiceC0re` first. chwd's
  autoconfigure failed (two mirrors 404 on clang/lld 23.1.4, dkms's CachyOS
  signature invalid) and alg-finalisation's `pacman-key` called the
  pearos-trusted keyring's fingerprint invalid; both tolerated, as in a
  stock install on that day.
- First boot: the passphrase typed at GRUB only (the initramfs used
  `/crypto_keyfile.bin`). `backshot1 adopt`: family A, `UNLOCK=attended`;
  preflight OK (`/` ext4, `/boot/efi` vfat).
- Backup: `arch-20261212-034945` (bko-holt 744132fc…, rustic-bko
  0.12.0+backotter.7, scripts from b7746649), `check --read-data` OK.
- `to-stick` needed `STICK_SERIAL=FC27186B4E209` in the drive's bs1.conf
  (mybig512 is a BackOtter disk too), and `find-rescue` needs `arp`, which
  Bigfoot lacks: the stick was found by its MAC by hand (192.168.68.50).
- Restore: `plan` and `phase2` PASS (only nvme0n1 written). The plan makes
  LUKS1 with the passphrase's slot only, no `luksAddKey` of the key file.
- Restored boot: **the passphrase was asked twice**, at GRUB and again by
  the initramfs's encrypt hook (`luksDump`: Key Slot 0 only, while
  `/crypto_keyfile.bin` and `FILES=` are still there). This is the
  fidelity gap under "Other repo changes" (bko-holt), now seen; fixed
  in 8da7317e (a backup dumped by that bko-holt or later is needed).
- avahi on the restored boot hit a host name conflict and took
  `thinkpad-2.local`; a restart of avahi-daemon gave `thinkpad.local`
  back (no file changed).
- `verify`: every check ok (host name, root on the restored nvme0n1, no
  new failed unit, firmware booted the restored entry, package list,
  `bko-holt dump`), 604,448 files compared, 20 missing / 57 added / 451
  changed, of which **3 unexpected**, all written by the restored boot
  itself: `usr/local/bin/post_setup` (pearOS's first-login `bin_post`
  `sudo cp`s it at each Plasma autologin), `etc/pacman.d/mirrorlist`
  (`reflector.service`, left enabled by the image) and a new
  `home/default/.npm/_logs/*-debug-0.log` (the first-login Electron app,
  one per login). RESULT: FAIL: 1 checks. bs1-manifest now expects these
  three on a pearOS baseline (one with `usr/local/bin/post_setup`):
  post_setup with a new mtime alone (`PEAROS_REMADE`), the npm debug logs
  made or gone (`PEAROS_EXPECTED`), and the mirrorlist changed only when
  the baseline has reflector.service enabled in multi-user.target.wants
  (`PEAROS_BY_WRITER`).

**Second restore, with the fixed bko-holt (2026-12-12).** The first
restore's system had one keyslot, so slot 1 was re-added by hand
(`cryptsetup luksAddKey --key-slot 1 … /crypto_keyfile.bin`) to stand
for a stock install, and a new backup taken with bko-holt 0b642f72…
(8da7317e + 4a57881c, staged on mybig512; the old binary kept as
`bko-holt.prev-20261212`).

- Backup `arch-20261212-055715`; its plan adds the key file's slot
  (`luksAddKey` of the restored `/crypto_keyfile.bin`) before
  `mkinitcpio -P` and `grub-install`.
- `phase2` PASS; the restored header has Key Slots 0 and 1 (as the
  source), and the passphrase opens it.
- Restored boot: **the passphrase asked only at GRUB** (the user,
  watching the screen); the encrypt hook opened the root with the key file.
  The restored system came up at 192.168.68.69 (`thinkpad.local`).
- `verify`: 604,485 files compared, 17 missing / 24 added / 450 changed,
  2 unexpected, both pearOS's own boot churn as before
  (`usr/local/bin/post_setup`, a new `home/default/.npm/_logs/*-debug-0.log`;
  reflector did not rewrite the mirrorlist this time). Every other check
  ok. RESULT: FAIL: 1 checks, for the boot churn only (bs1-manifest's
  pearOS rules, above, now expect it).
- fsmeta/judge comparison of the old (5ad2220d) and new bko-holt
  (stacks-judge.py `--backup-by-each`) on ubuntu26-luks (chopin) and
  debian13-stack (cinqcent): old against new 0 unexpected, 0 intended
  differences, identical dumps. The only fsjudge FAIL is atime on 5
  symlinks (dev/fd, dev/std*, run/shm), which the old build shows too
  (judge.py has no rule for symlink atime). Outputs in
  `/bkoscratch/pearos-wt/judge-*` on each host.

```
mkdir -p /mnt/bs1-backup && mount -t ext4 LABEL=bs1-a100 /mnt/bs1-backup
bash /mnt/bs1-backup/backshot1/pearos/pearos-bootstrap.sh S7XMNF0Y787118 \
    /mnt/bs1-backup/backshot1/pearos/pearOS-NiceC0re-2026.11-x86_64.iso \
    /mnt/bs1-backup/backshot1/keys a100
```

The stick needs its wired network for chwd-install. The passphrase is then
typed at GRUB at each boot, and the backup and restore are done by hand,
attended, as with Manjaro.

## BackShot1All on x13 (2027-01-01): pearOS's own firmware update

Row bs-pearos, `arch-20270101-054036`, failed its verify: "the package list is
unchanged", and files of the `linux-firmware` packages differ. The cause is
pearOS's package pear-temp-fix 26.8.4-3, not the restore. Its
`pear-firmware-realign.service`, enabled, runs at each boot until it has
succeeded once: when the network is up it rates the mirrors with reflector,
then runs `pacman -S --noconfirm` on the `linux-firmware*` packages. It is
`Type=simple`, so systemd calls the boot finished while it works. Each part
that succeeds leaves a stamp in `/var/lib/pear-temp-fix`.

- Seen: the baseline's manifest has pacman's lock and the first two stamps,
  all from 05:42:43, and `linux-firmware-*-1:20261224-3` half downloaded at
  05:43:01. `packages.txt` was written at 05:41 (20261019-1), and the backup
  read the tree from 05:43:06 to 05:45:32. The service, its script and the
  package's install script have the SHA-256 of those in pearOS's public
  `pkgbuilds` repository.
- Not known: whether the new packages were already in the backup or came at the
  restored system's first boot. "No differences" in the strict comparison
  doesn't tell: it excuses what the running source changed meanwhile. The
  restore's `strict.txt`, on the backup drive, counts those ("changed on the
  running source meanwhile").
- The hold came at 05:40:22, before the service started. `bs1-hold` now waits
  until it has run and ended, before the baseline and before the verify, and
  then masks it for that boot (`FINISH_UNITS`). If its pacman fails, there is
  no stamp and it tries again at the next boot: a verify can then still fail so.

## Other repo changes pearOS support needs (described, not made unless marked done)

- **bko-holt: done** in 8da7317e and the review follow-up after it (a
  keyslot only when the source's header had two or more without a token,
  the container named by a boot entry's `cryptdevice=` device under /,
  no /proc/cmdline) (approved by the user 2026-12-12; the
  fsmeta/judge comparison showed no difference and the A100's second
  restore asked only at GRUB, see "Real run").
  holt re-added a key file's keyslot only from crypttab's key field
  (`restored_key_files`), while pearOS's crypttab says `none` and the key
  file lives in `FILES=` of mkinitcpio.conf, so the restore lacked the
  `/crypto_keyfile.bin` slot and the encrypt hook asked again. Now dump
  records `boot.initramfs.encrypt_key` (mkinitcpio, `encrypt` in HOOKS,
  the hook's key file in FILES, the `cryptdevice=` values of the boot
  command lines; keyboard.rs's FILES parsing), and load makes the
  `cryptdevice=` container as a GRUB-read crypttab one: a temporary key
  plus a new passphrase (or `--key-file`'s), then in boot the restored
  key file's `luksAddKey` and the temporary key's removal, before
  mkinitcpio and grub-install (docs/design/layload.md, "Keys follow the
  original system"). Dumps made before it have no field and restore as
  before.
- **bko-holt, os/linuxlite (2026-12-20; approved for pearOS 2026-12-20):**
  Linux Lite's key-slot fix (docs/design/linuxlite.md, "The key file's
  key slot") changes pearOS's restore output too.  A dump from that
  bko-holt also tries `/crypto_keyfile.bin` read-only and records it in
  the LUKS content (`key_files`, slot 1, its iterations), and load then
  puts the slots back as the source's: the temporary key in slot 7, the
  new passphrase in slot 0, the key file in slot 1 at the source's
  slot-1 cost (before: the key file in slot 2 at cryptsetup's benchmark,
  slot 0 empty), and the boot step checks the restored file first (a
  warning and no slot if it isn't a plain file).  A dump without the
  field restores as before.  It needs the user's approval and its own
  fsmeta/judge comparison on pearos2611 (both dumps from the new
  bko-holt, live, as root) before os/linuxlite merges.
  **The comparison (2026-12-20, Chopin, HoltTest1 on pearos2611):** OLD
  `pr1-old` (bko-holt d31d60db) and NEW `pr1-new` (from 512bf7ba, code
  a7d7cf9e) both PASS: fsmeta 0 differences (415 from the boot stage),
  judge 0 differences (580 fields OLD, 583 NEW: the three are NEW's
  `key_files` record, equal on both sides, `/crypto_keyfile.bin` slot 1
  at 6432980 iterations). The rebuild logs' cryptsetup lines show the
  change: OLD adds the key file with no `--key-slot` and at the rescue's
  benchmark cost; NEW adds the passphrase with `--key-slot=0` at slot 0's
  6472690 and the key file with `--key-slot=1
  --pbkdf-force-iterations=6432980`, the source's. ht1.sh gives load
  `--key-file`, so the new luksAddKey prompt wasn't met. Records:
  `chopin:/bkoscratch/holttest1d/pr1-{old,new}/pearos2611/`. **Approved
  by the user 2026-12-20.**
- **bs1-luks / bs1-common:** nothing is needed for family A. Hands-free
  would need a GRUB `cryptomount -k` family for mkinitcpio (see above).
- **testvm/janitor-rules.tsv:** the rehearsal's WORK_DIRs and the NVMe image
  under DISK_DIR.
- **backshot1 README and docs/design/bs1-all.md:** a pearOS row (attended,
  family A) once it has been run.
- **HoltTest (the OS-branch gate's item): waived** by the user on
  2026-12-12. The A100's second restore with the fixed bko-holt and the
  fsmeta/judge comparison of old and new bko-holt stand in for it.
- **A Test2 guest and its spec.json entries:** wanted (user, 2026-12-12),
  built and registered from this branch (`os/pearos`, on Bigfoot), not
  handed to the Mac. The builder and the registration are done (held until the corpus dump),
  and the guest is built, published and passed its first HoltTest cell
  (2026-12-12, "The farm guest", "Built, published, first cell"); its
  corpus dump is in and the hold released (2026-12-12, same section).
