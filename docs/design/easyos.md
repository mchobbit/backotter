# EasyOS on the Thinkpad (bootstrap + BackShot1)

Status 2026-12-11: research only. Nothing downloaded, built or rehearsed;
waiting for the user's OK. No script and no holt change exists yet.

## Verdict
- **Install by bootstrap: looks possible.** The vendor's install is a `dd` of
  the image to the whole drive. Not known yet: whether the first boot's
  prompts can be answered in advance.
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

Not found: an SSH server in the image, wired DHCP and firewall defaults,
whether shutdown prompts before saving, bash/python3/efibootmgr, MBR or GPT for
7.5.7 (docs/design/rescue-base-eval.md says MBR).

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
