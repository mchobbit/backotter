# Parrot OS 7.5 (KDE "home") on the Thinkpad (BackShot1)

2026-12-11. `testvm/realworld/parrot-bootstrap.sh` installs Parrot OS 7.5
"echo" (`Parrot-home-7.5_amd64.iso`, sha256
`f712c4ef0e0a47e4b32d67db74fc71d20e1b116a8a6e9f04fb735988a699da8d`) on the
A100 from the rescue stick. It lays the disk out the way the ISO's own
installer does when a person picks "Erase disk" and "Encrypt system". That
installer is Calamares 3.3.14 with kpmcore 24.12.3 and
`calamares-settings-parrot` 7.5. The result is a stock installer-made system
for BackShot1. `parrot-bootstrap-qemu.sh` rehearses the install and
bs1-adopt in QEMU. Unit tests are in
`testvm/test2/tests/test_parrot_bootstrap.py`.

The script takes the same arguments as kubuntu-bootstrap.sh and
mocaccino-bootstrap.sh: `SERIAL ISO KEYS_DIR HOSTNAME`. It makes the same
safety checks. It picks the target disk by serial, and refuses a USB disk, a
mounted disk, and the disk that holds the stick, the ISO or the keys. Before
the wipe it stops if an md array or an LVM volume on the disk also sits on
another disk. It closes or stops the ones that sit only on this disk (crypt,
LVM, md), children first. Each check stops the run if its own command fails.

Parrot signs `signed-hashes.txt` (key `B7118223 46552E4D 92DA02DF 7A8286AF
0E81EE4A`). That signature and the ISO's hash were checked when the ISO was
fetched to cinqcent's `/bkoscratch/rebuild-inputs/parrot7/`. The script
checks the pinned sha256 again.

## Sources, and what is checked at run time

The replay was written from the ISO's own files, read from its squashfs
(extracted on cinqcent, never run on a host), and from Calamares v3.3.14's
C++ source for the modules that have no Python code (partition, mount
order, luksbootkeyfile, machineid, keyboard, users, initramfs).

At run time the script checks what it relies on against the ISO's live root.
It stops on any difference:

- The sha256 of the 26 files the replay was written from: the four helper
  scripts in `/usr/share/calamares/helpers`, the Python modules (mount,
  unpackfs, fstab, displaymanager, networkcfg, hwclock, localecfg, grubcfg,
  bootloader, initramfscfg and its `encrypt_hook`, services-systemd,
  plymouthcfg), `settings.conf`, and the confs of bootloader,
  displaymanager, fstab, machineid, mount, partition, unpackfs and users.
- The dpkg versions of `calamares` (3.3.14-1) and `libkpmcore12`
  (24.12.3-2), for the C++ modules.
- settings.conf's exec sequence, its branding (`parrot`), and the
  branding's `bootloaderEntryName` (`Parrot`).
- The absence of confs for grubcfg, initramfs, initramfscfg,
  luksbootkeyfile, keyboard, locale, localecfg, networkcfg, hwclock,
  services-systemd and plymouthcfg (their built-in defaults are used).
- users.conf's default groups, as a list.
- In the image: one kernel, no `/etc/default/grub` (grub-efi-amd64's
  postinst makes it), `/etc/default/grub.d/grub.cfg` present, no
  `/etc/sddm.conf`, a `/etc/lightdm/lightdm.conf`, sddm and lightdm and no
  other display manager of the module's list, Plasma's session, no dracut,
  no `/etc/netplan`, Parrot's archive keyring.

Facts the replay rests on (read from the image, 2026-12-11):

- Kernel `7.2.11+parrot7.1-amd64`; initramfs-tools with
  `cryptsetup-initramfs` (`CRYPTSETUP=y`); systemd.
- The image has no `grub-efi-amd64*`, no `efibootmgr` and no
  `openssh-server`. The ISO's pool (`dists/echo`) has grub-efi-amd64 and
  efibootmgr, but no openssh-server.
- `display-manager.service` links to `lightdm.service`. sddm is installed
  too, but nothing enables it. The display manager is **lightdm** (with
  lightdm-gtk-greeter as the `lightdm-greeter` alternative).
- `/etc/default/grub.d/grub.cfg` sets `GRUB_DISTRIBUTOR="Parrot OS 7"`,
  `GRUB_CMDLINE_LINUX="quiet splash noautomount"`,
  `GRUB_DISABLE_OS_PROBER=false` and `GRUB_ENABLE_CRYPTODISK=y`.
- `/etc/vconsole.conf` links to `default/keyboard`; `/etc/default/locale`
  links to `../locale.conf`; `/etc/resolv.conf` is an empty file; there is
  no `hwclock` (util-linux-extra isn't installed).

## How the script replays the installer

The live root is the ISO's `live/filesystem.squashfs` under a tmpfs overlay,
chrooted into, with the ISO bound at `/run/live/medium` as live-boot has it.
The tools the installer runs on the live system (sfdisk, mkfs, cryptsetup,
rsync, btrfs, chattr, systemd-machine-id-setup) are the live root's own.
The exec sequence, in order:

1. **partition** (kpmcore): GPT; the ESP at 2 MiB, 300 MiB, GPT name `EFI`,
   FAT32 by `mkfs.fat -F32 -I`, no file system label; the root from the
   next sector to sector total-67 (3.3.14 aligns no end), no GPT name,
   LUKS1 (`cryptsetup -s 512 --batch-mode --force-password --type luks1
   luksFormat --key-file=-`), opened as `luks-<UUID>`, btrfs by
   `mkfs.btrfs --force`. No swap (`initialSwapChoice: none`).
2. **mount**: subvolumes `@` and `@home`; `subvol=/@,defaults` and
   `subvol=/@home,defaults`; the ESP at `/boot/efi`; mount.conf's extra
   mounts.
3. **unpackfs**: `rsync -aHAXSr --filter=-x trusted.overlay.*` with the
   extra mounts excluded; rc 0 or 23.
4. **luksbootkeyfile**: `/crypto_keyfile.bin` (2048 random bytes, 600) in a
   second key slot.
5. **dpkg-unsafe-io**, **sources-media**: `force-unsafe-io`; the ISO's pool
   as the only apt source (`deb [trusted=yes] file:/run/live/medium echo
   main`), sources.list moved aside, `apt update`.
6. **machineid**: entropy files, `systemd-machine-id-setup --root`, the dbus
   link.
7. **fstab**: the lines as the module's Python formats them; `/tmp` a tmpfs
   on an SSD. crypttab: `luks-<UUID> UUID=<UUID> /crypto_keyfile.bin
   luks,discard,keyscript=/bin/cat`.
8. **locale**, **keyboard**, **localecfg**: Europe/Paris, `KEYMAP=us`
   written through the vconsole.conf link, the X11 file, then
   `/etc/default/keyboard` over it; locale.gen's Calamares block,
   locale-gen, locale.conf and `/etc/default/locale` (through its link).
9. **users**: `tester` in users.conf's groups, a random password in
   `/root/tester-password` (600), `%sudo ALL=(ALL) ALL`, no root password,
   the host name and `/etc/hosts`.
10. **displaymanager**: sddm's `[Autologin] Session=plasma` in a new
    `/etc/sddm.conf`; lightdm's seds (no match) and its `set_autologin`,
    which prepends a second `[Seat:*]` line (its check compares lines with
    their newlines, so it never finds the existing one). No DM is enabled
    or disabled: lightdm stays.
11. **networkcfg** (the live session's connections: none; its resolv.conf),
    **hwclock** (both calls fail; the module goes on), **services-systemd**
    (nothing).
12. **bootloader-config** (helper): `UMASK=0077` for the initramfs, `apt-get
    -y install cryptsetup-initramfs cryptsetup keyutils`, `apt -y install
    grub-efi-amd64` (pulls efibootmgr as a Recommends), the os-prober sed
    (no match), `update-grub`.
13. **grubcfg**: `GRUB_CMDLINE_LINUX_DEFAULT='quiet cryptdevice=UUID=<UUID>:luks-<UUID>
    root=/dev/mapper/luks-<UUID> splash'`, `GRUB_DISTRIBUTOR='Parrot'`,
    `GRUB_ENABLE_CRYPTODISK=y`.
14. **bootloader**: `grub-install --target=x86_64-efi
    --efi-directory=/boot/efi --bootloader-id=Parrot --force`, no fallback
    copy, `grub-mkconfig -o /boot/grub/grub.cfg`.
15. **plymouthcfg** (nothing), **initramfscfg** (`encrypt_hook` puts the key
    file and crypttab in the initramfs), **initramfs** (`update-initramfs -k
    all -c -t`, mode 600).
16. **dpkg-unsafe-io-undo**, **sources-media-unmount**: the files moved
    back. The helper's unmount fails (the medium shows twice in `mount`), so
    the bind stays until the end, as in the installer.
17. **sources-final** (helper): ssh disabled; `/boot` given no compression,
    `chattr +C +m` and its kernels and initramfs rewritten (NOCOW); host name
    `parrot` and its `/etc/hosts`; sources.list replaced by a comment-only
    file; the live session's own lightdm.conf rewritten (replayed onto the
    overlay, which the target never sees); `apt -y purge live-boot
    live-config live-config-doc live-config-systemd live-tools
    calamares-settings-parrot`, `apt -y autopurge`.
18. **umount**.

## Where this is not the installer (deviations)

- **os-prober off while building**: a drop-in
  `/etc/default/grub.d/zz-bko-build-no-os-prober.cfg` (sorted after the
  image's `grub.cfg`, which turns os-prober on), removed at the end. The
  installed system keeps Parrot's `GRUB_DISABLE_OS_PROBER=false`.
- **policy-rc.d** while building, so the chroot's package scripts start no
  service; removed at the end.
- **Stand-ins for the live session**: the systemd random seed (fresh random
  bytes, mode 600), `/etc/resolv.conf` (the image's empty file, which
  NetworkManager overwrites at the first boot), NetworkManager connections
  (the image has none).
- **BackShot1's host name**: sources-final writes `parrot` over the users
  module's host name. The script then writes HOSTNAME into `/etc/hostname`
  and `/etc/hosts`, in sources-final's format.
- **sshd for BackShot1**: Parrot ships without openssh-server, and the
  ISO's pool doesn't have it. The installed system has Parrot's
  repositories (see below), but no network yet. The script installs it from
  `deb.parrotsec.io` (`echo` and `echo-backports`, `main`, signed by the
  image's `parrot-archive-keyring.gpg`) through apt directories in the
  target's `/run` tmpfs, so the installed system's apt lists, cache and
  sources stay as the installer left them. The image's openssh-client is
  echo-backports' build (`1:10.3p1-1~bpo13+1`: the image's
  `preferences.d/parrot-pinning` puts echo-backports at 599, above an
  installed version), and openssh-server and openssh-sftp-server depend on
  exactly their own openssh-client version. echo's openssh-server
  (`1:10.0p1-7+deb13u4`) would need a downgrade, which apt never does at
  that pin, and the pin keeps echo's version the candidate. So
  openssh-server, openssh-sftp-server and openssh-client are all named
  `/echo-backports`; openssh-client moves up to echo-backports' current
  build (a plain `apt install openssh-server` on the installed system hits
  the same conflict). The script checks that the three end up one version. The stick's resolv.conf is bound
  over the target's while apt runs. **This needs a wired network and DNS on
  the stick.** Then root's `authorized_keys`, `PermitRootLogin
  prohibit-password` in `sshd_config.d/10-backshot1.conf`, the fixed host
  key, `ssh-keygen -A`, and ssh and avahi-daemon enabled. (Parrot itself
  disables ssh: sources-final runs `systemctl disable ssh`.)

## BackShot1: attended (family A)

GRUB asks for the passphrase at every boot: `/boot` is in `@` on the LUKS1
volume and `GRUB_ENABLE_CRYPTODISK=y`. The initramfs then opens the root
with `/crypto_keyfile.bin` (keyscript `/bin/cat`), so nobody types twice.
BackShot1 can't make this hands-free (commit c4917fc).

bs1-luks classifies it as attended, with no code change. The crypttab line
names `/crypto_keyfile.bin` and keyscript `/bin/cat`, neither of them
BackShot1's, so the volume opens on its own ("own"); `lk_grub_luks` (GRUB's
`grub.cfg` on `luks-<UUID>[/@]`, `GRUB_ENABLE_CRYPTODISK=y`) then makes it
family A with generator initramfs-tools, leaves crypttab and the initramfs
alone, and `unlock_mode` answers `attended`. It is never family D (D is for
volumes with no key, which BackShot1's keyscript would unlock).
`test_parrot_bootstrap.py`'s `Bs1LuksOnParrot` pins this (it needs bash 4:
it ran on cinqcent, and is skipped on the Mac's bash 3.2):

- the install as made: family A, initramfs-tools, GRUB's reason; nothing
  changed on a second run;
- the hint found in `grub.d/grub.cfg` alone;
- without GRUB reading `/boot` from LUKS: own, not D;
- `unlock_mode`: `attended`, the root `typed`.

bs1-adopt's `install_tools`: sshd is there (installed above), and python3
and util-linux are in the image. efibootmgr comes only as grub-efi-amd64-bin's
Recommends; bs1-adopt has no Parrot case for it (and the system's
repositories would need the network up when it runs), so the bootstrap
stops if it is missing after the purge. The rehearsal checks it too.

## Stock oddities kept as they are

- sources-final's `/etc/apt/sources.list` is comments only. The
  repositories are the image's `/etc/apt/sources.list.d/parrot.sources`
  (deb822: `echo` and `echo-backports` on `deb.parrot.sh`, `echo-security`
  on `mirror.parrot.sh`, all enabled), which sources-media moves aside and
  sources-media-unmount puts back, as the script's replay does. Its apt
  lists stay empty (the script's apt runs use their own directories).
- `/etc/lightdm/lightdm.conf` starts with two `[Seat:*]` lines.
- `/boot` is NOCOW (`chattr +C +m`) with an empty btrfs `compression`
  property. This is restore-fidelity work for bko-holt: the attributes and
  the property must come back as they were.
- `calamares` itself stays installed (only its settings are purged).
- hwclock fails silently (no hwclock binary).
- `cpupower-gui.service` ("Apply cpupower-gui config at boot") is a stock
  unit and stays as installed. It fails under QEMU, whose CPU has no cpufreq
  driver (rehearsal run 2, cinqcent: the only failed unit). The rehearsal
  excuses it only there, when the guest has no
  `/sys/devices/system/cpu/cpu0/cpufreq` (with a note and the unit's journal
  in `NAME-cpupower.txt`); any other failed unit, or this one failing with
  cpufreq present, still fails the check. On the Thinkpad it should run.

## Unverified until the rehearsal

These only a real run could show. The script checks most and stops loudly.
The rehearsal's third run (2026-12-12) answered them:

- 1: no. "Setting up grub-efi-amd64" printed no "Installing for"; the only
  grub-install was the script's own.
- 2: yes, efibootmgr 18-2 was installed with it and kept.
- 3: yes, `cryptomount -u <UUID>` is in `EFI/Parrot/grubx64.efi`.
- 4: yes. GRUB asked once on the console, nothing was typed after it, and
  root's SSH came up 51 s after power-on.
- 5: `-F32 -I` made a FAT32 ESP that boots. That shows the arguments work,
  not that they are kpmcore's exact ones.
- 6: yes, and openssh-server, openssh-sftp-server and openssh-client came
  from echo-backports, in one version.
- 7: yes, after the purge the initramfs still held the key file, mode 600.

The original list:

1. grub-efi-amd64's postinst in the chroot: whether it runs grub-install or
   update-grub itself (harmless either way; os-prober is off).
2. efibootmgr being pulled in as a Recommends and kept by autopurge
   (checked; the script stops if not).
3. GRUB's image carrying `cryptomount -u <UUID>` (printed; the rehearsal
   checks it).
4. The initramfs opening the root from the key file, so that only GRUB asks
   (the rehearsal types only at GRUB; a second prompt means no SSH).
5. kpmcore 24.12's exact `mkfs.fat` arguments (`-F32 -I` assumed, from its
   strings).
6. `deb.parrotsec.io` reachable from the stick (the rehearsal checks DNS
   first).
7. The purge's initramfs trigger keeping the key file (checked again after
   the purge).

## Rehearsal

**PASS, 2026-12-12, on cinqcent** (the third run; ISO sha256 checked, rescue
image `backotter-live-linux-dev.20261212.cf9c247` (test), `cmp-run.sh
--reserve 8 12`, port 2977, logs in `cinqcent:/bkoscratch/parrot-wt/run{1..3}`).
All three boots passed. The install took 519 s, of which the squashfs copy
took 388 s. bs1-adopt recorded family A (initramfs-tools, GRUB's reason
first), left crypttab unchanged, and a second run changed nothing.
`bs1-verify --unlock` said `UNLOCK=attended`. The stock cpupower-gui.service
failed in both installed boots (no cpufreq in QEMU) and was excused, as
"Stock oddities" says.

What the earlier runs found, each fixed and committed:

- Run 1: the grub.cfg check put the kernel version (`7.2.11+parrot7.1-amd64`)
  into an ERE unescaped, so `+` never matched (7531d87f).
- Run 2: `sshd -T` prints `PermitRootLogin`, mixed case (5409e782, the same
  hunk as 32282433). cpupower-gui.service failed without cpufreq (bc3d012b).

The setup, as planned: on a KVM host from
`testvm/pick-host --reserve 8 12 --guest …`, in `/mnt/bko-ram`, under
`cmp-run.sh --reserve 8 12` with `WEAR_TAG=parrot:rehearse` and `DISK_DIR`
on `/bkoscratch` (estimates, as mocaccino's: QEMU's 8 GiB guest; on the RAM
disk the stick's copy and the fake mybig512 with the 3.3 GiB ISO; the 40G
qcow2 on `DISK_DIR`). testvm/ goes to `~/backotter-work/parrot-wt`
on that host; the ISO is on cinqcent in `/bkoscratch/rebuild-inputs/parrot7/`.

```
cd /mnt/bko-ram && WEAR_TAG=parrot:rehearse DISK_DIR=/bkoscratch/parrot-wt \
  ~/backotter-work/cmp-run.sh --reserve 8 12 ~/backotter-work/parrot-wt/testvm/realworld/parrot-bootstrap-qemu.sh \
  <rescue test img> /bkoscratch/rebuild-inputs/parrot7/Parrot-home-7.5_amd64.iso /mnt/bko-ram/parrot-wt
```

TEST_IMG is a `make-img.sh --test` rescue image. QEMU's user network must
reach the internet (openssh-server). Port 2977 is used by no other bootstrap
rehearsal. Three boots:

- **rescue**: the stick installs; nothing left mounted or open; an NVRAM
  entry for `\EFI\Parrot\grubx64.efi`.
- **parrot**: from NVRAM, the passphrase typed at GRUB only (console-boot.py
  on the serial console). Then the layout, fstab, crypttab, GRUB, lightdm,
  ssh and avahi, efibootmgr, the purge, the user, no passphrase leak; then
  BackShot1's scripts staged and bs1-adopt twice: family A, initramfs-tools,
  crypttab unchanged.
- **parrot-nodrive**: the disk alone, typed at GRUB; `bs1-verify --unlock`
  says `UNLOCK=attended`.

## Real run (the Thinkpad)

**PASS on the A100 (the Thinkpad), 2026-12-27**, after a run on g3 the same
day whose restore was right but whose greeter hung (both below). The install's
commands; the stick needs a wired network:

```
mkdir -p /mnt/bs1-backup && mount -t ext4 LABEL=bs1-a100 /mnt/bs1-backup
bash /mnt/bs1-backup/backshot1/parrot/parrot-bootstrap.sh S7XMNF0Y787118 \
    /mnt/bs1-backup/backshot1/parrot/Parrot-home-7.5_amd64.iso \
    /mnt/bs1-backup/backshot1/keys a100
```

Then the Thinkpad boots it, with the passphrase typed at GRUB. bs1-adopt is
run, and the backup and restore are done by hand (attended), as with
Manjaro's GRUB cryptodisk run.

### The A100, 2027-01-01: the LUKS mapping stayed busy

The install was complete, but `cryptsetup close` failed for its 5 s ("Device
or resource busy"), so the script exited 5 and the mapping stayed open. Less
than a minute later its open count was 0. What held it wasn't recorded. The
likely cause is a service that systemd started during the install in a mount
namespace of its own: it has a copy of the target's mounts, which `umount`
doesn't reach, until it ends. The script was the same as on 2026-12-27.

Since then the script unmounts such copies, tries the close for up to two
minutes, names what it sees using the mapping, and says when `umount -R`
failed and it unmounted lazily. Tested with real mount namespaces, not yet
on a PC.

### The A100, 2026-12-27: PASS

Run `parrot-7.5-20261227-165640`, the second of the day, from `main` at
f4bd64017 (with g3's rule, below): the same ISO, bko-holt 0.2.6 and rustic
0.12.0+backotter.13, driven from Bigfoot, the backup on its REST server. Four
boots, the passphrase typed at GRUB each time:

| Boot | System | Greeter |
|---|---|---|
| 1, 2 | fresh, neither adopted nor restored | up both times |
| 3, 4 | restored | up both times |

- Install, `bs1-adopt`, the preflight, phase 1 (`check --read-data` clean),
  the plan and phase 2 passed. The strict comparison before the first boot
  and the layout comparison found no differences.
- `bs1-verify`: **PASS** at boots 3 and 4, 0 unexpected of 334,790 files.
  g3's rule wasn't used: `var/lib/lightdm-data/lightdm` was there.
- The A100's kernel saw its built-in screen (eDP) at every boot and logged no
  EDID error. g3's saw no monitor. That fits g3's HDMI display being what sets
  off the hang there, but the machines differ in more than that: not proven.
- Parrot asked for another DHCP address than the systems before it did
  (192.168.68.54, then .20): find it by `a100.local` or its MAC.

### g3, 2026-12-27

Run `parrot-7.5-20261227-112214`: the 7.5 home ISO, `BS1_ATTENDED=yes`,
driven from Bigfoot, the backup on Bigfoot's REST server, bko-holt 0.2.6 and
rustic 0.12.0+backotter.13.

- Install, `bs1-adopt`, the preflight, phase 1 (`check --read-data` clean),
  the plan and phase 2 passed.
- The strict comparison before the first boot and the layout comparison
  found no differences. LUKS1 came back with its UUID, cipher, hash and both
  key slots, at the same iteration counts.
- The restored system booted (typed at GRUB). `bs1-verify` said **FAIL, 1
  check**, at both of the two boots: `var/lib/lightdm-data/lightdm` missing,
  1 unexpected path of 334,773 files. Every other check passed.

**Why it was missing.** LightDM removes that directory as it starts and makes
it when a greeter session runs, and no greeter had started. Xorg waited for VT 7
(`vt_waitactive`) while tty1 stayed the active VT. `chvt 7`, or
`systemctl restart lightdm`, freed it.

**It isn't the restore's doing.** The same day g3 was erased and Parrot
installed again, neither adopted nor restored. The greeter came up at its
first boot and hung in the same way at its second, `var/lib/lightdm-data`
empty. The source of the run had booted only once, its first boot.

**The rule.** `bs1-manifest` now expects that one directory gone, on Parrot
only, if it was empty, 0770 and its lightdm user's (`parrot_greeter_ok`; user,
2026-12-27). The run's saved manifests, compared again with it, have 0
unexpected paths. `bs1-verify` itself wasn't run again with the rule. The
comparison doesn't notice a hung greeter: look at the login screen.

**Not known:**

- Only one second boot of a never-restored Parrot was tried on g3. (The
  A100's one was good.)
- g3's kernel saw no monitor on any boot looked at. On the fresh install it
  logged `EDID block 0 is all zeroes`, at the good boot too. Whether a
  detected monitor stops the hang on g3 itself is untested.

## bko-holt support

Made on `os/parrot` (2026-12-12). Unit tests only so far; no HoltTest, no
fsmeta/judge comparison, no adversarial review and no A100 run yet.

**What was added.** Only the `SUPPORTED` row; load has no Parrot case.

- `holt/src/osrel.rs`: `("parrot", "7", "Parrot OS 7")`, after Kali, with
  its comment and a sentence in `SUPPORTED`'s doc comment. os-release says
  `ID=parrot`, `ID_LIKE=debian`, `VERSION_ID="7.5"`,
  `VERSION_CODENAME=echo`. The row takes `VERSION_ID`'s major, so every 7.x
  point release (all echo, all on Debian 13 trixie) is taken. 6.x
  (lorikeet, Debian 12) and an 8 (a new Debian base) are refused until
  tested. `ID_LIKE` never counts. Tests: `osrel::tests::parrot` (run 3's
  os-release, the 7.x range, the refusals, a look-alike ID), and
  `refuses_other_systems` checks the whole list without naming it (the
  same hunk as `os/mocaccino`'s, so the two merge cleanly). Kali's test
  no longer names Kali's neighbour in the list.
- `holt/src/scenarios/parrot.rs`: the install in small (GPT; the ESP
  "EFI" at 2 MiB; a LUKS1 container, slot 0 the passphrase and slot 1
  `/crypto_keyfile.bin`; btrfs `@` at / and `@home` at /home; Calamares's
  fstab, crypttab with `keyscript=/bin/cat`, `/etc/default/grub` and
  Parrot's `grub.d/grub.cfg`; `encrypt_hook` and `UMASK=0077`; GRUB in
  EFI/Parrot only; NVRAM's Parrot entry booted), dumped and planned.
  `parrot_guest` checks the dump and the plan word for word where it
  matters (below), with and without `--key-file`.
  `parrot_other_releases_refused` checks that load refuses the same dump
  as Parrot 6.4 or 8.0, or under another ID.
- `holt/README.md`: the supported list.

**Already generic, and what the plan does with it** (`parrot_guest`):

- The LUKS1 container is made again as LUKS1, with its UUID, cipher
  (aes-xts-plain64), hash (sha256), key size (512), payload offset and the
  first keyslot's iteration count. GRUB 2.14's cryptodisk reads /boot
  through it, so it must stay LUKS1 with PBKDF2.
- The key file's keyslot. crypttab names `/crypto_keyfile.bin`
  (`keyscript=/bin/cat` just cats that path, so it is a file in the
  restored tree). GRUB reads /boot through the container
  (`GRUB_ENABLE_CRYPTODISK=y`, read from `/etc/default/grub` and
  `grub.d/*.cfg`). That takes load's cryptodisk path, made for Manjaro's
  Calamares (OG4 C-LOAD): the container is made with a temporary key, and
  assemble asks for a new passphrase (a keyslot at the source's first
  keyslot's cost) for GRUB's prompt. The boot stage then adds the
  restored key file's keyslot and removes the temporary key. With
  `--key-file NAME=FILE` (BackShot1's typed passphrase), that keyslot is
  GRUB's, nothing is asked, and the key file joins it. Either way the
  result is what the source had: a passphrase keyslot and the key file's.
- @ and @home are made again in the btrfs top level and mounted with
  fstab's `subvol=` options.
- The initramfs: `update-initramfs -u -k all` in the chroot (no swap, so
  no resume device to keep), after the key file's keyslot. The restored
  `/usr/share/initramfs-tools/hooks/encrypt_hook` copies
  `/crypto_keyfile.bin` and crypttab into the image, and the restored
  `UMASK=0077` keeps the image at mode 600.
- GRUB: `grub-install --target=x86_64-efi --efi-directory=/boot/efi
  --bootloader-id=Parrot --no-nvram`. The ID is spelled as the source
  spells it, from NVRAM's entry (else the ESP's directory). grub-install's
  own default would be `parrot`, from `GRUB_DISTRIBUTOR`. Then grub.cfg is
  remade with os-prober off, and NVRAM's Parrot entry is made again.
  grub.cfg comes from `grub-mkconfig -o /boot/grub/grub.cfg`, which is
  exactly what Debian's `update-grub` runs. Parrot isn't added to
  `DEBIAN_GRUB_IDS` (Kali's way): that would only change the command's
  name, and the array is shared (`os/peppermint` changes it too). The
  source had no fallback copy (no EFI/BOOT), so none is written; with
  `--removable` it is, by the restored grub-install's
  `--force-extra-removable`, and checked.
- Nothing in the plan writes crypttab, fstab or `/etc/default/grub`. The
  `cryptdevice=` and `root=/dev/mapper/...` words in
  `GRUB_CMDLINE_LINUX_DEFAULT` stay as Calamares wrote them. The LUKS UUID
  is kept, so they still name the container.

**Restore output of other systems:** unchanged. No load code changed, and
the row matches `ID=parrot` only.

**What HoltTest needs.** The farm had no Parrot guest, and an OS branch
normally adds none. The user chose to have one built anyway (2026-12-12):
"The parrot7 guest" below. What was asked for:

1. A `parrot7` guest (UEFI, Secure Boot off, the Calamares encrypted
   layout above), made from `parrot-bootstrap-qemu.sh`'s install, in
   HoltTest1Obscure beside `kali`, with its RAM row in
   `testvm/holttest1d/ram-sizes.tsv` (done, est.), and later its Test2
   registration and corpus entry (not done: the main machine's). GRUB asks
   for the passphrase at every boot, so the guest's boots need typing on
   the console (console-boot.py, as in the rehearsal). The restore takes
   `--key-file luks-<UUID>=FILE`.
2. What HoltTest and the fsmeta/judge comparison must show:
   - the container is LUKS1, with its UUID, cipher, hash, key size and
     offset;
   - two keyslots: the passphrase and `/crypto_keyfile.bin`, with no
     temporary key left;
   - GRUB asks once, the initramfs opens / from the key file, and SSH comes
     up;
   - the new initrd is mode 600 and holds `crypto_keyfile.bin` and
     `etc/crypttab`;
   - `/crypto_keyfile.bin` has the same bytes, mode 600;
   - `/boot`'s `C` and `m` attributes and its empty btrfs `compression`
     property are back (see "Stock oddities");
   - `EFI/Parrot/grubx64.efi` embeds `cryptomount -u <UUID>`;
   - NVRAM's Parrot entry is back;
   - fstab, crypttab, `/etc/default/grub` and `grub.d/grub.cfg` are
     unchanged;
   - lightdm.conf's two `[Seat:*]` lines are still there.
3. Then the A100 run (BackShot1, attended, as Manjaro's cryptodisk run),
   only when the user says so.

## The parrot7 guest

**Built and HoltTest1 PASS, 2026-12-12, on cinqcent** (run `p7a`; unpublished
guest in `cinqcent:/bkoscratch/parrot-wt/vms/parrot7`, built by make-parrot.sh
in 634 s; bko-holt 0.2.6 built from os/parrot at ff750f2b into
`/bkoscratch/parrot-wt/holt`; log `/bkoscratch/parrot-wt/ht1-p7a.log`; Test2
ledger row `cinqcent-20261212T145012Z-221fe67e`). Every load stage passed;
fsmeta found 0 differences (311 from the boot stage); the dumps agree (0 of
621 fields, 14 ignored); the restored disk booted alone through the source's
NVRAM `Parrot` entry, GRUB asking once and the initramfs nothing; the key
file and the passphrase both open the volume. `judge.py parrot`: LUKS1 with
the source's UUID, key slots as the source's (passphrase 0, key file 1: with
`--key-file`, as BackShot1 restores, the slot numbering the review feared
does not happen), the passphrase's slot at the source's 5468452 iterations,
the initrd 600 with the key file and crypttab, /boot's `C` and `m` flags,
compression unset as on the source. One KNOWN difference, for the user's
judge review: the key file's slot has 5817342 PBKDF2 iterations restored
against 5504334 on the source (load's `luksAddKey` benchmarks its own cost).
The user accepted that difference on 2026-12-12; load stays as it is.

The original plan: The user
chose to have it built although an OS branch adds no farm guests; it is
HoltTest1's only, unpublished and not registered in Test2.

**The builder.** `testvm/make-parrot.sh NAME ISO TEST_IMG WORK_DIR` (NAME
is `parrot7`; WORK_DIR's own name must be too). It runs the rehearsal in its
guest mode, `PARROT_GUEST=NAME` with `PARROT_GUEST_SETUP=FILE` (the farm's
setup script):

- The stick installs onto a 32 GiB virtio disk (vda, serial BKOPARTEST),
  with OVMF without Secure Boot, the host name NAME. The rescue boot's checks
  are the rehearsal's with vda1 and vda2 for nvme0n1p1 and p2. The fstab
  module's SSD rule reads vda's rotational flag; the /tmp checks follow what
  bootstrap.log's `fstab module: vda ssd=...` line says (no SSD: no /tmp
  line).
- The parrot boot is the disk alone, the passphrase typed at GRUB. After the
  rehearsal's checks, the setup script runs in adopt's place: root and
  `tester` get one password (`/root/tester-password` goes), multi-user.target
  becomes the default (lightdm stays installed and enabled), and
  `console=tty0 console=ttyS0,115200n8 plymouth.enable=0` goes after the
  installer's `GRUB_CMDLINE_LINUX_DEFAULT` words, so that an initramfs prompt
  (there should be none) would show on the serial console. The guest must
  power itself off. No drive or nodrive boot, no bs1-adopt; the run prints
  `INSTALLED`.
- A check boot then boots the guest alone as `vm-run-options` says, with
  `--snapshot`. console-boot.py types the passphrase. The serial log must
  show GRUB's prompt once and no `Please unlock disk`. Then the checks over
  SSH (`check-boot.txt`): the boot finished, with only cpupower-gui.service
  excused and only without cpufreq; hostname; default target; the command
  line; @ and @home on the mapping; LUKS1 with two slots and the key file
  opening it; crypttab; `\EFI\Parrot\grubx64.efi` booted; /boot's C and
  m; sshd; the passwords. After that, a leak check and the qcow2 snapshot
  `fresh-install`.

The guest dir holds `parrot7.qcow2`, `console-passphrase`, `root-password`,
`id_ed25519` (root's key), `uefi-vars.fd` (grub-install's Parrot entry; no
EFI/BOOT fallback, as the installer leaves it), `vm-run-options`
(`--uefi --no-secure-boot --guest-vars uefi-vars.fd --disk-serials BKOPARTEST --memory 4096`)
and the install's logs. `rebuild-one.sh parrot7` has the recipe
(`--reserve 8 12`; ISO in `/bkoscratch/rebuild-inputs/parrot7`, the rescue
image in `/bkoscratch/rebuild-inputs/parrot7-rescue/rescue-test.img`).

**Where it lives.** On the host that built it, in
`/bkoscratch/parrot-wt/vms/parrot7` (janitor: parked, 30 days, archived
then deleted). Not in vm-store and not in any host's
`~/backotter-work/vms`. `ht1.sh` reads it with
`HT_GUEST_DIR=/bkoscratch/parrot-wt/vms/parrot7` (an absolute path to a
folder named after the guest, holding `GUEST.qcow2`; the report's `note:`
line names it). Without `HT_GUEST_DIR`, ht1.sh reads `vms/GUEST` as before.

**Building it**, as m, on a KVM host from `testvm/pick-host --reserve 8 12`
(cinqcent has the ISO). testvm/ is in `~/backotter-work/parrot-wt`:

```
mkdir -p /mnt/bko-ram/parrot-guest /bkoscratch/parrot-wt/vms && cd /mnt/bko-ram &&
  WEAR_TAG=parrot:guest TMPDIR=/mnt/bko-ram/parrot-guest ~/backotter-work/cmp-run.sh --reserve 8 12 \
    ~/backotter-work/parrot-wt/testvm/make-parrot.sh parrot7 \
    /bkoscratch/rebuild-inputs/parrot7/Parrot-home-7.5_amd64.iso <rescue test img> \
    /bkoscratch/parrot-wt/vms/parrot7
```

`ADD_SSH_KEY` names `stick/add-ssh-key.sh` when neither
`~/backotter-work/parrot-wt/stick/` nor `~/backotter-work/stick/` has it.

**Running HoltTest1.** The promoted bko-holt (main's) has no Parrot row, so
the run takes os/parrot's build (`build-holt.sh linux` with
`HOLT_SRC=~/backotter-work/parrot-wt/holt` and
`HOLT_OUT=/bkoscratch/parrot-wt/holt`, `TMPDIR` in the RAM disk). Then, as
for any guest ("Running it today: ht1.sh" in testvm/holttest1d/README.md),
with the figures of `ram-size.sh parrot7` (16 5, est.):

```
cd ~/backotter-work && WEAR_TAG=ht1:p7a:parrot7 HT_PORT=2691 \
  HT_GUEST_DIR=/bkoscratch/parrot-wt/vms/parrot7 HT_HOLT=/bkoscratch/parrot-wt/holt/bko-holt \
  setsid -f ./cmp-run.sh --reserve 16 5 sudo -E ~/backotter-work/parrot-wt/testvm/holttest1d/ht1.sh parrot7 p7a \
  >/bkoscratch/parrot-wt/ht1-p7a.log 2>&1 </dev/null
```

A second run with `HT_NVRAM=1` lets load write the rescuer's own (throwaway)
NVRAM, and checks that it made the Parrot entry for `\EFI\Parrot\grubx64.efi`.

The source's and the restored disk's boots both have the passphrase typed at
GRUB (console-passphrase). The restore gets
`--key-file luks-<UUID>=FILE` with the same passphrase, as ht1.sh gives any
guest with a `console-passphrase`. That is BackShot1's real flow (the typed
passphrase handed to load, "bko-holt support" above): nothing is asked,
GRUB's keyslot is the passphrase the user knows, and the key file joins it.

**What it checks, and where.** The list under "What HoltTest needs":

| Item | Where |
|------|-------|
| LUKS1, UUID, cipher, hash, key size, offset, slot count, first slot's iterations | the dump compare (generic) and `judge.py parrot` (LUKS1, UUID, exactly two slots) |
| two keyslots, the passphrase's and the key file's, no temporary key | `judge.py parrot`: each key opens a slot of its own, and those are the only two enabled |
| GRUB asks once, the initramfs never, SSH comes up | KEYFILES (generic: the key file and the passphrase open the volume, the initramfs asks nothing) and `judge.py parrot` (the serial console's prompt counts) |
| the initrd 600, holding the key file and crypttab | fsmeta (generic: the mode) and `judge.py parrot` (`lsinitramfs`: `crypto_keyfile.bin` and `etc/crypttab`) |
| `/crypto_keyfile.bin` byte-identical, mode 600 | fsmeta's judge (generic) |
| /boot's C and m, its compression property | fsmeta (C; its judge excuses a btrfs `m`) and `judge.py parrot` (`lsattr -d /boot` whole, and the `btrfs.compression` xattr read directly) |
| `EFI/Parrot/grubx64.efi` embeds `cryptomount -u <UUID>` | `judge.py parrot` (load's grub-install writes the image again, so the generic ESP compare can't hold its bytes) |
| the ESP's EFI/ directories | `judge.py parrot` (the generic compare excuses an extra EFI/BOOT) |
| NVRAM's Parrot entry | `judge.py parrot`: both boots came through the same `Parrot` entry, an `HD()` path to `\EFI\Parrot\grubx64.efi` (the restored disk boots from a copy of the source's store; ht1.sh checks only the source's boot generically). With `HT_NVRAM=1`, load's own entry in the rescuer's NVRAM too |
| fstab, crypttab, `/etc/default/grub`, `grub.d/grub.cfg`, lightdm.conf's two `[Seat:*]` lines | fsmeta's judge (generic: the files' content) |

`testvm/holttest1d/parrot-boot.sh` records the lines on each side (sent as
ht1.sh's `PARROT_BOOT`, the passphrase on stdin). `logs/judge-parrot.txt`
holds the verdict: a `DIFF` fails the run.

**The known difference, pending the user's decision.** Load makes the
container with a temporary key in slot 0. It adds the passphrase in slot 1,
at the source's first slot's iterations, and the key file in slot 2, at
luksAddKey's own benchmark. Then it removes the temporary key. The source
had the passphrase in 0 and the key file in 1. Nothing reads the numbers
(GRUB and cryptsetup try every slot), but this is restore output that is
not the source's. `judge.py parrot` prints it as `KNOWN` lines: the slot
numbers, and the key file slot's iterations, both figures. ht1.sh puts each
in report.txt as a `note: parrot7: ... (KNOWN: ... approved pending ...)`
line. The run still passes. Load isn't changed here: the user decides at
the fsmeta/judge review.

**Left for the main machine.**

- `vm-store publish` from the build dir, or a rebuild there.
- Test2 registration: `testvm/test2/guest/spec.json` and `classes.json`
  (1Obscure beside `kali`; spec.json's per-guest files for
  `holttest1d/parrot-boot.sh`), a stic manifest, a corpus dump
  (`holt/tests/corpus/README.md`).
- Moving the guest into `~/backotter-work/vms`.
- Replacing the RAM row's estimate with the first runs' peaks.
- Deciding on the key slots' KNOWN difference.

## Not done here

- The `bs-parrot` row of `testvm/realworld/backshot1/bs1-all/rows.json` (lane
  a100, I and R, filled in 2026-12-27) has not been run by bs1-all yet, nor
  its extra check `luks-uuid`.
- No Test2 cell for Parrot, and the parrot7 guest is not published (see
  "The parrot7 guest").
- bs1-adopt, bs1-common and bs1-luks need no Parrot branch: the rehearsal
  ran them unchanged (family A, initramfs-tools, apt, efibootmgr kept).
