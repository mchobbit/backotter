# Kubuntu 26.04.1 on the Thinkpad (BackShot1)

2026-12-09. `testvm/realworld/kubuntu-bootstrap.sh` installs Kubuntu 26.04.1
LTS ("Resolute Raccoon", release 20260826.1) on the A100 from the rescue
stick. It lays out the disk the way Kubuntu's own installer does when a person
picks "Erase disk", "Encrypt system" and btrfs. The installer is Calamares
3.3.14-0ubuntu25 with kpmcore 25.12.3. The result is a stock installer-made
system for BackShot1. bs1-adopt adds family D's unlock afterwards.
`kubuntu-bootstrap-qemu.sh` rehearses the install and BackShot1's adopt and
unlock in QEMU. Unit tests are in
`testvm/test2/tests/test_kubuntu_bootstrap.py`.

## How the script replays the installer

The facts below come from the ISO itself. They were read from the
following sources:

- `/etc/calamares/settings.conf` and `modules/*.conf`.
- The Python modules in `/usr/lib/x86_64-linux-gnu/calamares/modules`.
- automirror in `/usr/lib/calamares/modules`.
- The C++ partition, users, luksbootkeyfile and initramfs modules, read by
  their strings and their disassembly.
- kpmcore's sfdisk backend and its file-system classes.

The script follows Calamares's exec sequence step by step, in order. The
tools it runs are the ISO's own: a tmpfs overlay of
`casper/filesystem.squashfs`, chrooted into, just as the live session runs
them.

**Disk** (GPT, UEFI):

| Partition | Start | Size | Type and format | Name and label | Mounted at |
|---|---|---|---|---|---|
| p1 | 2 MiB | 300 MiB (Calamares's built-in ESP size) | `mkfs.fat -F32 -I` | none | /boot/efi |
| p2 | after p1 | 4 GiB | ext4 (`mkfs.ext4 -qF`, then `e2label`) | `kubuntu_boot` (GPT name and label), not encrypted | /boot |
| p3 | after p2 | the rest | type 0FC63DAF, LUKS2 holding btrfs | GPT name `kubuntu_2604`; btrfs label `kubuntu_2604` | see below |

- **LUKS2 on p3:** created with
  `cryptsetup --use-random --key-size 512 --hash sha512 --batch-mode --force-password --type luks2 luksFormat`.
  Calamares never sets `--pbkdf`, so the PBKDF is cryptsetup's default,
  argon2id. The volume is opened as `luks-<LUKS UUID>`.
- **btrfs in the LUKS volume:** made with `mkfs.btrfs --force`. It holds the
  subvolumes `@` (/), `@home` (/home) and `@swap` (/swap). The swap file is
  `/swap/swapfile`: 512 MiB of written zeros, `chattr +C +m`, mode 600.

**Mount options.** The mount module decides whether a disk is an SSD by
taking the partition's base name and stripping its trailing digits. Its
`/dev/nvme` prefix test never matches a base name. So for `nvme0n1p3` it
reads `/sys/block/nvme0n1p`, finds nothing, and treats the disk as a hard
disk. On the A100 this gives:

- btrfs: `defaults,noatime,autodefrag`, without `discard,compress=lzo`.
- /boot: `defaults`.

The fstab module names NVMe disks correctly, so it still writes `/tmp` as a
tmpfs, its SSD rule. fstab.conf's `efiMountOptions` is read by nothing in
3.3, so the ESP is mounted with `defaults`. The fstab lines are the module's
Python formats exactly; the tests compare them against Python's `format`.

**crypttab.** The line is `luks-<UUID> UUID=<UUID> none`, followed by an
empty options field (a trailing space):

- /boot is not encrypted, so crypttabOptions is dropped.
- luksbootkeyfile skips the key file, so there is no `/crypto_keyfile.bin`.
- initramfscfg installs `encrypt_hook_nokey` as
  `/usr/share/initramfs-tools/hooks/encrypt_hook`.
- The initramfs module writes `calamares-safe-initramfs.conf`
  (`UMASK=0077`) and runs `update-initramfs -k <kver> -c -t`.

The root is unlocked at boot by initramfs-tools' cryptroot, which asks for
the passphrase behind Plymouth.

**GRUB.** grubcfg runs with overwrite false, and `/etc/default/grub`
already exists, so it rewrites two keys in place:

- `GRUB_CMDLINE_LINUX_DEFAULT='quiet cryptdevice=UUID=<U>:luks-<U> root=/dev/mapper/luks-<U> splash'`.
  There is no dracut, so it uses the non-systemd form.
- `GRUB_DISTRIBUTOR='Kubuntu'`.

grubcfg does **not** add `GRUB_ENABLE_CRYPTODISK`, for two reasons. The
config's defaults apply only when grubcfg writes a new file, and its own
`=y` applies only when /boot is encrypted.

**Boot loader.** The bootloader module runs, in order:

1. `grub-install --target=x86_64-efi --efi-directory=/boot/efi --bootloader-id=ubuntu --force`.
   This puts shim, GRUB and an NVRAM entry for `\EFI\ubuntu\shimx64.efi`
   in place.
2. It sets the debconf answer `grub-efi/install_devices`.
3. installEFIFallback copies `EFI/ubuntu/grubx64.efi` over
   `EFI/BOOT/BOOTX64.EFI`. The fallback path therefore boots GRUB, not shim.
4. `grub-mkconfig`.

**Other modules.**

- **Before the boot loader:** before_bootloader reinstalls
  grub-efi-amd64-signed and shim-signed from the ISO. Both are already in
  the image.
- **Kernel and initrd:** kerncopy copies `casper/vmlinuz` over the image's
  identical kernel. The LP#1829805 workaround touches the initrd.
- **Users:** the users module makes the user tester with
  `useradd -m -U -s /bin/bash`. It adds tester to adm, cdrom, dip, lpadmin,
  plugdev, sambashare and sudo, creating sambashare as a system group
  first. It also writes `/etc/sudoers.d/10-installer`, `/etc/hostname` and
  `/etc/hosts`. Root stays locked.
- **Locale:** localecfg enables en_US.UTF-8 in locale.gen and writes all
  ten keys of `/etc/locale.conf`. `/etc/default/locale` is a link to that
  file.
- **Display manager:** writes `/etc/sddm.conf`.
- **Network:** networkcfg writes netplan's NetworkManager file.
- **Clock:** hwclock runs `--systohc --utc`.
- **Architecture:** add386arch adds i386.
- **Apt sources:** automirror writes `ubuntu.sources` from its own template
  and removes `sources.list`. The A100's country has no mirror subdomain,
  so it uses archive.ubuntu.com.
- **Packages:** the packages module removes `^live-*`, Calamares and its
  settings, cifs-utils and kubuntu-installer-prompt, then autoremoves.
  casper stays.
- **Cleanup and logs:** rmcdrom runs. calamares-logs-helper fills
  `/var/log/installer`.

**BackShot1 additions:**

- openssh-server from the archive. The image has avahi but no sshd.
- Root login by key only.
- The fixed host key.
- ssh and avahi enabled.
- tester's password in `/root/tester-password`.

**Where the script is not the installer:**

- os-prober is off while the script builds. A build-time grub.d drop-in,
  removed afterwards, keeps the stick and the backup drive out of
  `grub.cfg`.
- fixconkeys' `loadkeys` is skipped because it only changes the live
  console. `setupcon --save-only` runs.
- The session logs in `/var/log/installer` are stub notes.
- pkgselect's buttons are all left off.
- The time zone is Europe/Paris. Every `LC_*` is en_US.UTF-8.
- The passphrase is BackShot1's `keys/disk-passphrase`, the one bs1-luks
  later uses for family D.

## Rehearsal (QEMU, on a KVM host)

```
testvm/realworld/kubuntu-bootstrap-qemu.sh TEST_IMG \
    /bkoscratch/rebuild-inputs/kubuntu2604/kubuntu-26.04.1-desktop-amd64.iso WORK_DIR [PORT]
```

`TEST_IMG` comes from `stick/make-img.sh --test`. The rehearsal runs in
QEMU with an 8 GiB guest, a 40 GiB NVMe disk with serial BKOKUBTEST, and
OVMF with Secure Boot supported but off. The drive is a fake mybig512: one
12 GiB XFS partition labelled `mybig512`, as the A100's is. The rescue
stick stages it over SSH the way mybig512 is staged: the script and the
ISO in `backshot1/kubuntu/`, the keys in `backshot1/keys/`. It has four
boots:

1. **rescue.** The install, then the teardown checks.
2. **kubuntu.** The disk and the drive, from NVRAM. The passphrase is typed
   through the QEMU monitor. Then the layout, crypttab, GRUB, ESP and
   package checks run, as listed in the script's header. Then BackShot1's
   scripts are put on the drive as `backshot1 stage` does, and bs1-adopt
   runs twice:
   - The first run must pick family D. The record says `family=D`,
     `generator=initramfs-tools`, the volume `luks-<UUID>:<UUID>:D` and
     the key on mybig512's XFS.
   - crypttab's line becomes
     `luks-<UUID> UUID=<UUID> none keyscript=/usr/local/lib/backshot1/unlock-key`,
     tab-separated. The key field stays `none`, and the keyscript is the
     only option. The installer's file is kept in `/etc/backshot1/orig/`
     for `--luks-off`.
   - The remade initrd has the keyscript, the record and xfs, and its
     `cryptroot/crypttab` names the keyscript.
   - The second run changes nothing and remakes nothing.
3. **kubuntu-drive.** The disk and the drive, nothing typed.
   `bs1-verify --unlock` must say `UNLOCK=drive`.
4. **kubuntu-nodrive.** The disk alone. The passphrase is typed after the
   keyscript's 30 s wait, and `bs1-verify --unlock` must say it was typed.
   The passphrase must be in no file of /etc, /root, /var/log or /boot.

bs1-luks reads the installer's crypttab line (three fields: no options, a
trailing space) as key `none` and no options, and family D adds the
keyscript to it. `test_kubuntu_bootstrap.py` runs bs1-luks on that exact
file in a fake root (bash 4 or later).

`DISK_DIR=DIR` puts the NVMe image on a cool disk.

## The farm guest (kubuntu2604)

`testvm/make-kubuntu.sh NAME ISO TEST_IMG WORK_DIR` builds the QEMU farm
guest kubuntu2604 (rebuild-one.sh's recipe, `--reserve 10 10`; the ISO in
`/bkoscratch/rebuild-inputs/kubuntu2604`, the rescue image in
`/bkoscratch/rebuild-inputs/kubuntu2604-rescue/rescue-test.img`). It runs
the rehearsal above in its guest mode: `KUBUNTU_GUEST=NAME` and
`KUBUNTU_GUEST_SETUP=FILE` (the farm's setup script).

- The install goes onto a 32 GiB virtio disk (vda, serial BKOKUBTEST) with
  OVMF without Secure Boot, and the host name NAME. The installer's two SSD
  tests read vda's rotational flag (1 on the farm), so fstab gets the hard
  disk's options (`defaults,noatime,autodefrag`, /boot `defaults`, no /tmp
  line; systemd's tmp.mount makes /tmp a tmpfs anyway). The guest mode's
  checks follow the flag.
- The kubuntu boot is the disk alone, the passphrase typed. The setup
  script then runs in adopt's place: root and `tester` get one password
  (`/root/tester-password` goes), multi-user.target becomes the default, and
  `console=tty0 console=ttyS0,115200n8 plymouth.enable=0` goes after the
  installer's `GRUB_CMDLINE_LINUX_DEFAULT` words, so cryptroot asks for the
  passphrase on the serial console. No drive or nodrive boot; the run
  prints `INSTALLED`.
- A check boot then boots the guest as `vm-run-options` says, with
  `--snapshot`, types the passphrase through console-boot.py and checks it
  over SSH (`check-boot.txt`). Then the qcow2 snapshot `fresh-install` is
  taken.

The guest dir holds `kubuntu2604.qcow2`, `console-passphrase`,
`root-password`, `id_ed25519` (root's key), `uefi-vars.fd` and
`vm-run-options`:
`--uefi --no-secure-boot --guest-vars uefi-vars.fd --disk-serials BKOKUBTEST --memory 4096`.
The disk keeps its install serial because the installer recorded the ESP
in debconf's `grub-efi/install_devices` as
`/dev/disk/by-id/virtio-BKOKUBTEST-part1`, and every grub-efi-amd64-signed
or shim-signed upgrade mounts that path.

Test2 has it as a held guest (`testvm/test2/holds.json`): a GuestTest2
guest and HoltTest2's family U source, `established` false. To release it:
publish it from chopin's build dir (vm-store), add its corpus dump
(`holt/tests/corpus/README.md`, Adding a source), then delete its
holds.json line.

## Real run (the A100)

First put the files on mybig512 (the backup drive):

- `kubuntu-bootstrap.sh` and the ISO in `backshot1/kubuntu/`.
- `keys/disk-passphrase` beside the other keys.

Boot the A100 from the rescue stick. Then run, as root:

```
mkdir -p /mnt/bs1-backup && mount LABEL=mybig512 /mnt/bs1-backup   # thinkpad.conf's BACKUP_LABEL
bash /mnt/bs1-backup/backshot1/kubuntu/kubuntu-bootstrap.sh S7XMNF0Y787118 \
    /mnt/bs1-backup/backshot1/kubuntu/kubuntu-26.04.1-desktop-amd64.iso \
    /mnt/bs1-backup/backshot1/keys thinkpad
```

It ends with `BKO-KUBUNTU-INSTALL-OK`. The first boot asks for the passphrase
at the screen. Then run `backshot1 stage` and BackShot1's adopt step
(family D, bs1-luks: the keyscript in crypttab reads the passphrase from the
drive), reboot once with the drive and nothing typed, and run the cycle, as
for the other Ubuntu-family runs (testvm/realworld/backshot1/README.md). The
rehearsal's kubuntu, kubuntu-drive and kubuntu-nodrive boots cover these
steps.

### Result (2026-12-10)

Installed on the A100 from mybig512's rescue system (the 117 GB stick
unplugged: never boot with two BackOtter disks in) in 12 min, log
`backshot1/kubuntu/install-20261210-050625-exit0.log` on the drive.  The
first boot was typed; adopt chose family D and the next boot opened from
the drive (UNLOCK=drive).  Phase 1 run ubuntu-26.04-20261210-052804
(229,566 files, 11.3 GiB, 4.5 GiB added), then `backshot1 cycle ... 1
--erase-serial S7XMNF0Y787118`: PASS in 6 min, 248,544 files compared, 0
unexpected, LUKS UUID kept, restored boot UNLOCK=drive, 40 NVRAM entries
steady.  No fixes were needed.  bs1-all.md row 39.
