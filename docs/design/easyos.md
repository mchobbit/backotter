# EasyOS on the Thinkpad (bootstrap + BackShot1)

Status 2026-12-11: image downloaded and inspected on Bigfoot (`og1/20261208`);
it can be bootstrapped with nothing typed (below). Scripts not written yet.

Download, 2026-12-11: easyos.org answers scripted requests (curl) with a
JavaScript "request is being verified" page, not the file, so the vendor's
7.5.7 cannot be fetched unattended. The mirrors lag: distro.ibiblio.org and
ftp.nluug.nl (`easyos/amd64/releases/excalibur/2026/`) stop at 7.5.3. At the
user's word the image used is the mirror's 7.5.3:
`https://distro.ibiblio.org/easyos/amd64/releases/excalibur/2026/7.5.3/easy-7.5.3-amd64.img`,
1234173952 bytes, MD5 `4fb7b41543dae1f317dad404c17c38a2` (the mirror's
md5sum.txt, checked), SHA-256
`08b06fc3b289923a82bdf3e0bdbe9cef0ef611b520ddecc62d9b85440bc373b4`.
Kept on Bigfoot in `~/backotter-work/easyos-dl/`. Moving to 7.5.7 later means
a new pin and a new look at the skeleton numbers below.

## The image (7.5.3, inspected 2026-12-11)
- MBR (label-id 0x122b88eb). p1 sectors 2048+96256 (47 MiB), type ef, boot
  flag, FAT16 label `EASYOS1` UUID 7F0F-41C8: `limine.conf`,
  `limine-bios.sys`, `EFI/BOOT/BOOTX64.EFI` and `BOOTIA32.EFI` (Limine).
  p2 sectors 98304+2310144 (1128 MiB), type 83, ext4 label `easyos2`, UUID
  0be90b8b-f199-4087-a35e-8c30e52b6bf4, features include `encrypt` and
  `metadata_csum` (no orphan_file). p2 holds only `easyos/{vmlinuz,initrd,easy.sfs}`.
- limine.conf: `timeout: 0`, one entry, `kernel_path: boot(2):/easyos/vmlinuz`,
  cmdline `rw intel_iommu=igfx_off wkg_uuid=<p2 UUID> wkg_dir=easyos/`.
  No NVRAM entry is needed: the removable path boots.
- initrd: plain cpio, BusyBox `/init` plus `inc/*`. Kernel 7.2.12.
  - First boot (no `easyos/.session`): `inc/03first-boot-kb-pw` makes
    `containers releases files sfs .session .tempwork data`, asks keyboard
    and password (`read -t 300` each), copies `/skeleton/{containers,releases,files,sfs}`,
    writes `sfs/settings/initrd/CONFIG` (`KEYMAP=`, `ALLOW_ASK_PW=`,
    `KB_HW_PROFILE=`) and `keymap.<profile>`, makes `.session/session1/root`
    (700) and `.session/tempwork`. With a password it sets fscrypt policies.
  - Language: asked unless `easyos/.qlang` exists (`inc/02read-wkg`).
  - Later boots (`inc/04next-boot-kb-pw`): asks keyboard only if
    `keymap.<NEW_KB_HW_PROFILE>` is missing; asks a password only if
    `releases` has an fscrypt policy; else a menu that boots on its own after
    15 s.
  - `inc/05first-boot-extra`: if `.session/session1/etc/shadow` has no root
    line, asks a root password (`read -t 300`); also makes a GnuPG key pair
    in `/root/.gnupg` (no prompt).
  - Grows p2 to the disk's end on boot only while p2 is still the skeleton
    (start 98304, 1128 MiB): `inc/01resize-wkg`, fdisk + resize2fs.
  - Root: overlay, lower `easy.sfs`, upper `easyos/.session/session1`,
    work `.session/tempwork` (redirect_dir, metacopy, index off). With
    `EOS_TOP_LEVEL_ZRAM=1` (the build default) the upper is zram and
    shutdown asks whether to save; `easyos/.zramtl.flg` containing `0`
    overrides it: changes go straight to `.session/session1`, nothing asked.
- easy.sfs (zstd squashfs, 1.07 GiB): `/etc/os-release` says **Devuan 6
  (excalibur)**, `ID=devuan`; EasyOS is known by `/etc/DISTRO_SPECS`
  (`DISTRO_NAME_NORMAL='EasyOS'`, `DISTRO_VERSION=7.5.3`). Present: OpenSSH
  `sshd` with `/etc/init.d/sshd` (mode 644: off by default, as are
  dropbear and dbus; `rc.services` runs executable init.d scripts), bash,
  python3, rsync, efibootmgr, sfdisk, ssh-keygen, `xfs.ko`, `/usr/sbin/init`.

## Verdict
- **Install by bootstrap: possible, nothing typed.** `dd` the image, then
  write offline what the first boot would: `.qlang`, the working folders
  and skeleton copies, CONFIG and `keymap.<profile>`, root in
  `.session/session1/etc/shadow`, `.zramtl.flg` = 0. No fscrypt policy, so
  no password prompt; the boot menu times out by itself. sshd is in the
  image; it only needs enabling, a key and a config in the session layer.
- **BackShot1: not today.** The BackShot1 scripts and bko-holt both refuse this
  layout. It needs new code in `holt/src`, which changes restore output and so
  needs the user's approval and an fsmeta/judge comparison.

## Vendor facts
| Fact | Source |
|---|---|
| Current release 7.5.7, 2026-12-02, Excalibur series (Devuan packages) | bkhome.org/news/tag_easy.html |
| `easy-7.5.7-amd64.img`, about 1.14 GiB | easyos.org/releases/7.5.7/ |
| MD5 `8188978cbe14ae327f69d70617ec2cfd`; no SHA-256 or signature published | easyos.org/releases/7.5.7/md5sum.txt |
| Install: `dd` to the whole drive; the first boot grows the ext4 partition | easyos.org/install/how-to-install-easyos-on-a-new-ssd.html |
| Limine on a small FAT partition; kernel cmdline `wkg_uuid=... wkg_dir=easyos` | easyos.org/install/how-to-install-easyos-on-your-hard-drive.html |
| Root is overlayfs over `easy.sfs`; by default changes live in RAM and are saved to `easyos/.session` on "save" or at shutdown | bkhome.org/news/202510/redesign-of-init-script-in-initrd.html, easyos.org/tech/how-easy-works.html |
| First boot asks keyboard layout and a password (ENTER or timeout: `woofwoof`); answers go to `easyos/sfs/settings/initrd/CONFIG`, format unseen | the same init post; bkhome.org/news/202602/default-password-for-root-is-woofwoof.html |
| Folder encryption (ext4 fscrypt) is optional; with a password set, every boot asks for it | easyos.org/tech/how-easy-works-part-2.html (2023) |
| BusyBox init; users root and zeus | bkhome.org/news/202601/sysvinit-core-and-initscripts-incompatible-with-easyos.html |

Still open: wired DHCP and firewall defaults; the keyboard hardware profile
string on the A100 (an unknown one means a keyboard prompt, `read -t 300`,
which times out); `ask-language`'s behaviour without `.qlang`.

## What it needs

### Bootstrap (`testvm/realworld/easyos-bootstrap.sh`)
1. Target disk by serial only, with kubuntu-bootstrap.sh's safety checks.
2. Pin the image by a SHA-256 recorded at first download (MD5 is all the vendor
   gives), then `dd` it.
3. Answer the first boot in advance (CONFIG file, `.session`), or find that it
   needs the console once. No folder encryption.
4. Seed into the persistent layer: SSH server, its start hook, root's
   `authorized_keys`, the fixed host key, hostname, wired DHCP.
5. Check: Limine at `EFI/BOOT/BOOTX64.EFI`, `wkg_uuid=` matches the ext4
   partition.

### SSH
Root, key only, replacing the `woofwoof` default. OpenSSH if the image or its
package manager has it, otherwise seeded offline. Saving at shutdown must work
unprompted, or BackShot1's reboots lose state or hang.

### BackShot1 scripts
- bs1-backup preflight refuses `/` that is not on a device (overlay here;
  `bs1-common` `root_source`/`on_disk`).
- bs1-adopt: no EasyOS init or package-manager branch; its sysv fallback would
  enable nothing, silently.
- bs1-common: coverage of an unmounted FAT partition, `system_settled`,
  package list.
- bs1-manifest: map the `.session` upper layer to real paths (as for SteamOS);
  EasyOS churn list.
- bs1-verify: accept this root.

### bko-holt
- New `holt/src/easyos.rs` and `load/easyos.rs`, modelled on Tiny Hat (also a
  small FAT loader partition plus a squashfs on ext4): detect offline, an
  osrel row (today `dump` refuses the OS), the two partitions as sources.
- Restore: only the ext4 partition may change size; keep UUIDs (`wkg_uuid=`);
  no fstab, initramfs or loader install.
- Refuse fscrypt folders: they cannot be restored exactly.
- A scenarios module and an offline test cell.

## To settle by inspecting the image
Partition table; os-release; CONFIG format and prompts; where the RW layer is
saved and whether shutdown asks; SSH server, tools and XFS in the kernel (for
the BackShot1 drive).
