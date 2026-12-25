# Q4OS 6.11 "Andromeda" Plasma on the Thinkpad (BackShot1)

Q4OS 6.11 x64 Plasma (Debian trixie 13.8, `/etc/q4os_version`
6.11-deb13u1), installed on the Thinkpad (the Lenovo A100) as Q4OS's own
installer does it, and then used for BackShot1. The installer is
Calamares 3.3.14 (Q4OS's build) with calamares-settings-debian
13.0.13-deb13.1.7 and Q4OS's three shell hooks. Its default with
encryption is "Erase disk" with "Encrypt system" ticked, with the swap
choice left at "Swap (with Hibernate)". Secure Boot is off on the A100.

- `testvm/realworld/q4os-bootstrap.sh SERIAL ISO KEYS_DIR HOSTNAME`
  runs on the rescue stick and replays the installer's exec sequence.
- `testvm/realworld/q4os-bootstrap-qemu.sh TEST_IMG ISO WORK_DIR [PORT]`
  is the QEMU rehearsal.
- `testvm/test2/tests/test_q4os_bootstrap.py` holds the unit tests.

The ISO is `q4os-6.11-x64.r1.iso`: MD5 1f49477e6516181e117e95fdc574561e
(as q4os.org gives it), sha256
e29032193ac73f97184e520935ce6af24dbb2cd3bbf813fe25d4c33b89775463 (which
the script checks). Q4OS publishes no signature. A copy is at
`czerny.local:/bkoscratch/rebuild-inputs/q4os611/`. Everything below was
read from that ISO's live root (its squashfs, extracted under
`extract/` there) and from Calamares 3.3.14's and kpmcore 24.12's sources.

## What the installer makes

On UEFI, with GPT, kpmcore's sfdisk backend makes three partitions:

| | Where | What |
|---|---|---|
| p1 | sector 4096 (2 MiB), 614400 sectors (300 MiB) | ESP, GPT name `EFI`, `mkfs.fat -F32 -I`, no label, at `/boot/efi` |
| p2 | 618496 up to the swap | LUKS1 (`-s 512 --batch-mode --force-password --type luks1`), opened as `luks-<UUID>`, holding ext4 (`mkfs.ext4 -qF`), no label, at `/`, with `/boot` inside |
| p3 | the rest up to the disk's last sector less 67 | LUKS1 the same way, holding swap (`mkswap`, then `swaplabel --label swap`) |

`partition.conf` sets `luksGeneration: luks1`, `initialSwapChoice:
suspend`, ext4, `efi.recommendedSize: 300MiB` and `efi.label: EFI`, and has
no `partitionLayout`.

The swap's size is Calamares's `swapSuggestion` for FullSwap. Let R be
sysinfo's RAM (MemTotal). The base is 2R up to 4 GiB of RAM, 8 GiB up to 8
GiB, and R above that. The size is the base times 1.1, rounded, with no cap.
With the A100's 8 GiB the swap comes to about 8.8 GiB. doAutopartition makes
the swap only when the space after the ESP is more than `requiredStorage` (9
GiB, from welcome.conf) plus 600 MiB plus the swap. The script refuses a disk
too small for that.

### Mounts and tables

- **Mounts:** every mount is `defaults`, since mount.conf has no
  `mountOptions`. The mount module swaps on the swap volume first.
  `extraMounts` (/dev, /dev/pts, /proc, /run, /run/udev, /sys, efivars) are
  mounted sorted by mount point.
- **unpackfs:** `rsync -aHAXSr --filter=-x trusted.overlay.*` of
  `/run/live/medium/live/filesystem.squashfs`, with the extra mounts
  excluded.
- **luksbootkeyfile:** `/crypto_keyfile.bin` (2048 random bytes, mode 600)
  goes into a second key slot of both volumes. The passphrase is on
  `cryptsetup luksAddKey`'s stdin.
- **/etc/fstab:** the ESP by UUID (`vfat defaults 0 2`),
  `/dev/mapper/luks-<R> / ext4 defaults 0 1`,
  `/dev/mapper/luks-<S> swap swap defaults 0 0`, and on an SSD
  `tmpfs /tmp tmpfs defaults,noatime,mode=1777 0 0`. All are formatted as
  the fstab module's Python does it.
- **/etc/crypttab:** both volumes, as
  `luks-<X> UUID=<X> /crypto_keyfile.bin luks,discard,keyscript=/bin/cat`
  (fstab.conf's `crypttabOptions`). The key file field is filled because
  `/` is encrypted and `/boot` is not on its own partition.

### Boot

- **initramfscfg** puts the keyed `encrypt_hook` in
  `/usr/share/initramfs-tools/hooks/`. It copies `/crypto_keyfile.bin` and
  `/etc/crypttab` into the initramfs.
- **initramfs** writes `calamares-safe-initramfs.conf` (`UMASK=0077`) and
  runs `update-initramfs -k all -c -t`. cryptsetup-initramfs then opens
  root, and the swap for resume, from the key file with no prompt. Its
  `RESUME=auto` takes the largest `/dev` entry of `/proc/swaps`. The
  script swaps the volume on from the stick's own root, not chrooted into
  the live root: the kernel names a swap there by its path from the
  namespace's root, so a chrooted swapon shows up as
  `/run/bko-q4os/live/dev/dm-N`, which that `^/dev/` match skips (rehearsal
  run 2). Once the swap volume is on, the script turns the stick's own
  swaps (its zram) off until the end, through systemctl where a unit holds
  them. It knows the swap volume by its major:minor, under any name. Then
  it checks the swap volume is the largest `/dev` swap, on the stick and
  again as the target's chroot sees it before update-initramfs. A swapoff
  that fails (no room for what the swap holds) stops the run. The stick's
  swaps come back on at the end and in the cleanup after an error
  (rehearsal run 1 found the zram larger than the swap volume).
- **grubcfg** has `overwrite: false`, so it edits the image's
  `/etc/default/grub` in place. `GRUB_CMDLINE_LINUX_DEFAULT` becomes
  `'quiet cryptdevice=UUID=<R>:luks-<R> root=/dev/mapper/luks-<R> resume=/dev/mapper/luks-<S> loglevel=3 systemd.log_color=0 systemd.show_status=1'`.
  The module's own parameters come first, then the image's, less quiet,
  resume, splash and repeats. There is no Plymouth, and no dracut, so no
  `rd.luks.uuid`. `GRUB_DISTRIBUTOR='Q4OS_Andromeda'` is rewritten in place
  (the image's last line), and `GRUB_ENABLE_CRYPTODISK=y` is appended.
- **bootloader:**
  - It runs
    `grub-install --target=x86_64-efi --efi-directory=/boot/efi --bootloader-id=Q4OS_Andromeda --force`.
    This is Debian's grub-install with grub-efi-amd64-signed and
    shim-signed, which bootloader-config installs from the ISO's pool
    (grub 2.12-9+deb13u4, shim-signed 1.51~1+deb13u1).
  - That puts shimx64.efi, grubx64.efi, mmx64.efi and a grub.cfg stub
    (`cryptomount -u <R>`) in `EFI/Q4OS_Andromeda`, and makes an NVRAM entry
    `Q4OS_Andromeda` for `\EFI\Q4OS_Andromeda\shimx64.efi`.
  - installEFIFallback copies grubx64.efi to `EFI/boot/bootx64.efi`, then
    grub-mkconfig runs.
  - Q4OS's hook 3 then runs `efi_fallback_boot.sh --installer`. That makes
    the fallback shim (`BOOTX64.EFI`) with GRUB, mm and the stub beside it,
    and sets debconf's `force_efi_extra_removable`.

### Q4OS's hooks

Q4OS's hooks run as Calamares runs them, on the live system, through
`/bin/sh -c` in their module's directory:

- **hook 2 (`debian_adjust2.sh`):**
  - binds the medium into the target
  - keeps shim-signed (`shim_signed_enable.stp`, since
    `try_omit_sb.stp` isn't in the image)
  - writes `install_type=live` in `/etc/q4os/q4base.conf`
  - records the live user's screen DPI in `q4base.conf` (no live user
    here, so none)
  - disables the keyboard module's X.org file (renamed
    `.00-keyboard.conf.disabled`), leaving the layout to
    `/etc/default/keyboard`
  - runs `q4os-hook2a.sh` in the target, which adds the first user to
    adm, systemd-journal and users, and writes the keyboard
- **bootloader-config:**
  - `apt-get -y install cryptsetup-initramfs cryptsetup keyutils`, then
    `grub-efi`, both from the ISO's pool (this replaces the image's grub-pc)
  - the modinfo.sh check
- **hook 3 (`debian_adjust3.sh`):**
  - the EFI fallback above
  - the software profile picked on the packagechooser page: "Live", the
    image as it is, with nothing downloaded; it is applied by
    `appsetup2_helper.sh 7 "" q4os-live`
  - purges virtualbox guest packages, calamares, live-boot and the other
    live packages
  - removes its hook files, and copies its logs to `/var/log/live_inst/`
- **packages:** `try_remove` of the live-boot and live-config packages.
- **hook 5 (`debian_adjust5.sh`):** `update-grub`.
- **sources-media -u:** drops the pool's apt source and runs
  `apt-get update` against the network sources.

## How the script replays the installer

The skeleton is Kubuntu's (`kubuntu-bootstrap.sh`):

- the same disk-serial safety checks and KEYS_DIR
- the ISO's squashfs under a tmpfs overlay at `/run/bko-q4os/live`,
  chrooted into
- the target at the installer's `mkdtemp` name, `/tmp/calamares-root-*`,
  inside that live root
- kpmcore's and the modules' commands run with the live system's tools,
  the passphrase only on stdin

What is new for Q4OS:

- **The hooks run unchanged.** Each process job runs in the live chroot as
  `sh -c "cd /usr/lib/calamares/modules/<module> && <command>"`, with no
  terminal. The hooks find the target with
  `mount | grep proc | grep calamares`.
  - So the target's proc must be the only proc mount with "calamares" in its
    path. A name whose random part holds "proc" is drawn again.
  - Before each job, the script checks that the search finds exactly the
    target.
  - The ISO is bound at the live root's `/run/live/medium`, where live-boot
    has it and where sources-media and hook 2 look.
  - The packagechooser's choice is written to `/tmp/.pckgchooser.tmp`.
- **The installer's settings are checked first.** These include
  settings.conf's exec sequence, the branding's `bootloaderEntryName`,
  every module conf the replay depends on (no conf for the modules whose
  defaults it replays), the process jobs' `module.desc` commands, and
  users.conf's groups. Any difference stops the run before the disk is
  touched.
- **Both volumes and the swap.** The swap is sized from the machine's
  MemTotal (`swap_bytes`), swapped on, and checked to be the largest swap
  once the stick's own swaps are off. The teardown turns the stick's swaps
  back on, swaps the volume off and closes both volumes.
- **After update-initramfs, the initramfs itself is checked.** It must be
  mode 600 and hold the key file, `etc/crypttab`, and `cryptroot/crypttab`
  lines that open both maps with the key file.
- **Final checks:**
  - the shim, GRUB and stub on the ESP, and the stub's `cryptomount`
  - the NVRAM entry, on the ESP's PARTUUID
  - grub.cfg's `cryptomount`, with no other system listed
  - the installer's and live-boot's packages gone
  - `q4base.conf` (`install_type=live`, `appliedprofile=q4os-live`)
  - the key file (600, 2048 bytes)
  - the passphrase in no file of `/etc`, `/root`, `/boot` or `/var/log`

Choices a person makes in the installer:

- the time zone Europe/Paris
- the locale en_US.UTF-8 (already enabled in the image's locale.gen)
- the US keyboard: the module writes `vconsole.conf` (the image's link
  to `default/keyboard`, so `KEYMAP=us` is appended to that file), then
  the X.org file, then `/etc/default/keyboard` from its template, which
  for us/pc105 is the image's own file byte for byte, so the KEYMAP line
  is gone again and the file ends as the image ships it
- the user `tester`, with users.conf's groups, a random password in
  `/root/tester-password` (600), and root's password the same
  (`setRootPassword`, `doReusePassword`)
- sddm's `[Autologin] Session=plasma` (no autologin user)
- the host name

Where this differs from the installer:

- No live session, so there is no live user `adminq`. Hook 2 records no
  DPI setting from it.
- No GeoIP.
- `networkcfg` copies the stick's resolv.conf.
- The random seeds `machineid` copies from the live system are fresh
  random bytes.
- `/usr/sbin/policy-rc.d` (exit 101) keeps package scripts from starting
  services in the chroot. It is removed at the end.
- The image has no `hwclock`. The installer's hwclock job fails there too,
  and goes on.

For BackShot1 only, after the installer's steps:

- openssh-server from Debian's archive (the image has avahi-daemon but no
  sshd)
- root by key only, and the fixed host key
- ssh and avahi-daemon enabled (`HOSTNAME.local`)

It needs the stick's wired network for this and for the installer's last
`apt-get update`.

## BackShot1: family A, attended

bs1-adopt finds `initramfs-tools`, which makes this a family D candidate.
Both volumes' crypttab lines name a key file (`/crypto_keyfile.bin`), and
`keyscript=/bin/cat` is not one of the keyscripts bs1-luks treats as the
key field's user (`lk_ks_ours`). So both are **own**: they open with no
one typing. But GRUB reads `/boot` from the root's LUKS1 volume, and
`lk_grub_luks` puts its reason first in `unhandled`. So the family is **A**:

```
family=A generator=initramfs-tools volumes= own=luks-<R>:<R> luks-<S>:<S>
reason=GRUB asks for the passphrase of luks-<R> before Linux: /boot is inside LUKS (GRUB_ENABLE_CRYPTODISK=y in /etc/default/grub)
```

Nothing else changes: crypttab and the initramfs are left as the
installer made them. `bs1-verify --unlock` says `UNLOCK=attended`.
backshot1's cycle refuses an attended run, so the backup and restore are
done by hand, as with Manjaro's and Mocaccino's GRUB cryptodisk installs.
The unit test `AdoptFamilyA` runs bs1-luks's `luks_adopt` on a fake root
laid out this way and gets this record. It needs bash 4, so it is skipped
on the Mac's bash 3.2 and passed under bash 5.2.

Making this hands-free would need GRUB to get the key, and no BackShot1
family does that. It isn't needed for an attended BackShot1.

## Rehearsal

```
q4os-bootstrap-qemu.sh TEST_IMG q4os-6.11-x64.r1.iso WORK_DIR [PORT]
```

It is modelled on Mocaccino's. Run it on a KVM host under
`cmp-run.sh --reserve 8 12`, with `WEAR_TAG=q4os:rehearse` and `DISK_DIR`
on `/bkoscratch`. The default PORT is 2984, which no other rehearsal uses.

The setup: a 40 GiB NVMe disk (serial `BKOQ4OTEST`), host `q4otest`, a fake
mybig512, 8 GiB of RAM, and OVMF's Secure Boot build with an empty store.
There are three boots:

1. **rescue:** stages the script, the ISO and the keys as on mybig512, runs
   q4os-bootstrap.sh, and checks the teardown (the stick's own swaps on
   again among it). It then checks the NVRAM
   entry for `\EFI\Q4OS_Andromeda\shimx64.efi`.
2. **q4os:** the disk and the drive. console-boot.py types the passphrase
   at GRUB's prompt on the serial console, and nothing else is typed:
   root's SSH answering proves the initramfs asked nothing. Then it checks:
   - the layout: p1 at 4096 with 614400 sectors, GPT name EFI; p2 at 618496;
     p3 ending 67 sectors before the end
   - both volumes LUKS1 with two key slots, the key file opening both
   - the swap on and labelled swap
   - `/sys/power/resume` set to the swap volume
   - fstab, crypttab, GRUB's line and `/proc/cmdline`
   - the ESP's files, BOOTX64.EFI being shim
   - the initramfs (600, with the key file and cryptroot)
   - no installer left, the user tester (sudo, SHA-512 hashes), no leak
   - then bs1-adopt twice: the record above, crypttab unchanged, the second
     run changing nothing
3. **q4os-nodrive:** the disk alone, typed. Checks `UNLOCK=attended`, and
   that the passphrase is in no file.

**2026-12-12, czerny: PASS** (third run, 47 checks, three boots), with the
Dec 12 test rescue image
(`images/linux/test/backotter-live-linux-dev.20261212.cf9c247-amd64.img`),
`cmp-run.sh --reserve 8 12` in `/mnt/bko-ram`, `WEAR_TAG=q4os:rehearse`,
`DISK_DIR=/bkoscratch/q4os-wt`, from `~/backotter-work/q4os-wt` (branch
`os/q4os`). The first two runs failed in the bootstrap's swap handling: the
stick's zram was the largest swap (8f34b32d), and the swap volume, swapped
on in the live chroot, was then taken for a stick swap (7db778b0). The
install took 265 s. bs1-adopt recorded `family=A generator=initramfs-tools`
with both volumes own and GRUB's reason, and `bs1-verify --unlock` said
`UNLOCK=attended`. Records: `/bkoscratch/q4os-r3-pass` on czerny (the
failed runs': `/bkoscratch/q4os-r1-fail`, `/bkoscratch/q4os-r2-fail`).

## Real run (the Thinkpad)

**Not done. It waits for the user's go** (the rehearsal has passed). Stage `q4os-bootstrap.sh` and the
ISO in `backshot1/q4os/` on mybig512, next to `backshot1/keys/`. Then, on the
stick:

```
mkdir -p /mnt/bs1-backup && mount -t ext4 LABEL=bs1-a100 /mnt/bs1-backup
bash /mnt/bs1-backup/backshot1/q4os/q4os-bootstrap.sh S7XMNF0Y787118 \
    /mnt/bs1-backup/backshot1/q4os/q4os-6.11-x64.r1.iso \
    /mnt/bs1-backup/backshot1/keys a100
```

Boot it, typing the passphrase at GRUB. Then run bs1-adopt, and do the
backup and restore by hand (attended).

## Other repo changes Q4OS support may need (not made)

- **testvm/janitor-rules.tsv:** the rehearsal's work dirs (WORK_DIR, and
  the NVMe image under DISK_DIR), if they should be swept. No rule there
  names any bootstrap rehearsal yet.
- **docs/design/bs1-all.md and the backshot1 README:** a row for Q4OS 6.11
  (attended, family A) once the real run is done.
- **bko-holt:** check, on the first restore, that it gives back what the
  installer made, as for Manjaro's and Mocaccino's GRUB cryptodisk:
  - the `/crypto_keyfile.bin` key slot on both volumes, with crypttab
    naming the key file
  - the LUKS swap partition, and `resume=` with the swap's new mapping
  - grub-install rerun for the new LUKS UUID (the stub's `cryptomount -u`)
  - the shim fallback on the ESP

  A fix there changes restore output, so it needs the user's approval and
  an fsmeta/judge comparison.
- **Optional:** a Test2 guest, if the user wants Q4OS in the farm.
