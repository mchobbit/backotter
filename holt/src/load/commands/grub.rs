//! GRUB installed again: whose `grub-install` it is, on which disks, its
//! menu, and the copy at the EFI fallback path.

use super::Builder;
use super::cmd::{Cmd, dq_escape};
use super::scripts::{GRUB_BIOS_NILFS2, GRUB_KEEP_FALLBACK};
use crate::json::Value;
use crate::load::shell_quote;

/// The os-release ids whose GRUB is Debian's (update-grub, and grub-install
/// with Debian's --force-extra-removable).
const DEBIAN_GRUB_IDS: [&str; 11] = [
    "debian",
    "ubuntu",
    "linuxmint",
    "zorin",
    "neon",
    "elementary",
    "anduinos",
    "kali",
    // SparkyLinux 8: Debian 13's grub-efi-amd64 (and shim-signed with
    // grub-efi-amd64-signed when its installer put them in).
    "sparky",
    "peppermint",
    // TUXEDO OS 24.04 (docs/design/tuxedo.md): Ubuntu 24.04's GRUB 2.12.
    "tuxedo",
];

/// Of those, the ones whose GRUB is Ubuntu's, for a dump that has no
/// version of its package (`grub_install_is_ubuntus`).  Not LMDE, whose ID
/// is Mint's too (`Builder::is_lmde`).
const UBUNTU_GRUB_IDS: [&str; 7] = [
    "ubuntu",
    "linuxmint",
    "zorin",
    "neon",
    "elementary",
    "anduinos",
    "tuxedo",
];

/// Mageia's /boot/grub2/install.sh in the target T made to name DISK, where
/// BIOS GRUB was just installed (docs/design/mageia.md, decision 11), by
/// a name the restored machine gives it too; `PCLinuxOS`'s likewise
/// (docs/design/pclinuxos.md), OS saying which and PACKAGE whose %posttrans
/// runs it.  `DrakX` (mylive-install's drakx) writes it as the one
/// line `grub2-install /dev/X`, and grub2-common's (grub2's) %posttrans runs
/// it again after each GRUB update, when detectloader finds GRUB in X's MBR:
/// restored as it was, it names the source's disk, so on renamed hardware
/// the update leaves the MBR's GRUB old (or puts GRUB on whichever disk has
/// that name now).  DISK itself is the rescue system's name, which the
/// restored machine can give another disk (the stick or the backup drive
/// took an earlier letter here), so what's written is DISK's
/// `/dev/disk/by-id/` link, read when this runs: a model-and-serial one
/// (`ata-`, `scsi-`, `virtio-`, `nvme-`) first, then `wwn-`, then `NVMe`'s
/// `nvme-eui.`.  A USB disk (a `usb-` link), or one with no such link, is
/// left alone, as are all but that one-line form (UEFI's plain
/// `grub2-install`, a missing file) and a line naming that link already.
/// detectloader takes the link: `read_grub2_install_sh` takes any
/// `/dev/\S+`, and `typeOfMBR` opens it through `devices::make`, which
/// returns an existing path as it is.
pub(super) fn drakx_install_sh(t: &str, disk: &str, os: &str, package: &str) -> Cmd {
    // autoreviewed: original kept
    let (f, d) = (
        shell_quote(&format!("{t}/boot/grub2/install.sh")),
        shell_quote(disk),
    );
    Cmd::new(&[
        "sh",
        "-c",
        &format!("f={f}; d={d}; [ -f \"$f\" ] && [ \"$(wc -l < \"$f\")\" -le 1 ] && grep -qx 'grub2-install /dev/[^ ]*' \"$f\" || exit 0; \
r=$(readlink -f \"$d\") && [ -n \"$r\" ] || exit 0; b=/dev/disk/by-id; s=; \
for l in \"$b\"/usb-*; do [ -L \"$l\" ] && [ \"$(readlink -f \"$l\")\" = \"$r\" ] || continue; echo \"$d is a USB disk: $f left naming the source's disk\"; exit 0; done; \
for g in 'ata-*' 'scsi-*' 'virtio-*' 'nvme-*' 'wwn-*' 'nvme-eui.*'; do for l in \"$b\"/$g; do [ -L \"$l\" ] && [ \"$(readlink -f \"$l\")\" = \"$r\" ] || continue; \
case $g:${{l##*/}} in nvme-\\*:nvme-eui.*|nvme-\\*:nvme-nvme.*) continue;; esac; case $l in *[!A-Za-z0-9._:+/-]*) continue;; esac; s=$l; break 2; done; done; \
[ -n \"$s\" ] || {{ echo \"$d has no /dev/disk/by-id name: $f left naming the source's disk\"; exit 0; }}; \
grep -qxF \"grub2-install $s\" \"$f\" || sed -i \"1s|^grub2-install /dev/[^ ]*\\$|grub2-install $s|\" \"$f\""),
    ])
    .why(format!("{os}: /boot/grub2/install.sh, which {package}'s updates run, made to name {disk}, where GRUB is now, by its /dev/disk/by-id name, not the source's disk"))
}

/// DEV added to OUT, unless it is there.
fn push_once(out: &mut Vec<String>, dev: String) {
    if !out.contains(&dev) {
        out.push(dev);
    }
}

/// Where grub-btrfs writes its menu instead (`keeps_snapshot_menu`): the restored system
/// has this system's /run while its boot menu is made.
const SNAPSHOT_MENU_ASIDE: &str = "/run/bko-holt/grub-btrfs";

impl Builder<'_> {
    /// grub.cfg remade, with the LANG the source's was made with: it
    /// decides whether grub.cfg loads gettext and sets lang.  Debian and its
    /// derivatives have update-grub; Arch and Fedora run grub-mkconfig.
    fn update_grub(&self, t: &str) -> Vec<Cmd> {
        // autorewritten
        let lang = match self.layout.str_at(&["boot", "grub", "grub_cfg", "lang"]) {
            Some(l) if !l.is_empty() => format!("LANG={l}.UTF-8"),
            _ => "LANG=C".to_string(),
        };
        let mut argv = ["chroot", t, "env", &lang].map(str::to_string).to_vec();
        let aside = self.keeps_snapshot_menu();
        argv.extend(aside.then(|| format!("GRUB_BTRFS_GBTRFS_DIRNAME={SNAPSHOT_MENU_ASIDE}")));
        if self.os_is_one_of(&DEBIAN_GRUB_IDS) {
            argv.push("update-grub".into());
        } else {
            let cfg = format!("{}/grub.cfg", self.grub_dir());
            argv.extend([self.grub_tool("mkconfig"), "-o", &cfg].map(str::to_string));
        }
        let step = Cmd::new(&argv);
        if !aside {
            return vec![step];
        }
        // (grub-btrfs makes no directory itself, and grub.cfg isn't made then.)
        let why = "grub-btrfs writes its menu of the snapshots that are there now elsewhere: the backup's own has those too that are made after this stage";
        vec![
            Cmd::new(&["mkdir", "-p", SNAPSHOT_MENU_ASIDE]),
            step.why(why),
        ]
    }

    /// Whether grub-btrfs, run with the boot menu, would replace the backup's menu of
    /// snapshots by one without those that are still to be made.
    fn keeps_snapshot_menu(&self) -> bool {
        let has = |p: &str| self.layout.str_at(&["boot", "packages", p]).is_some();
        (has("grub-btrfs") || has("grub-btrfs-timeshift")) && self.has_snapshots_stage()
    }

    fn os_is_one_of(&self, ids: &[&str]) -> bool {
        self.layout
            .str_at(&["os", "id"])
            .is_some_and(|id| ids.contains(&id))
    }

    /// grub.cfg remade with os-prober out of the way: in the rescue system
    /// it would find the rescue system's own disks and list them.
    pub(crate) fn remake_grub_cfg(&self, t: &str, out: &mut Vec<Cmd>) {
        let (off, on) = crate::load::qubes::os_prober_off(t, self.is_pclinuxos());
        out.push(
            Cmd::new(&["sh", "-c", &off])
                .why("os-prober off: it would list the rescue system's disks"),
        );
        out.extend(self.update_grub(t));
        out.push(Cmd::new(&["sh", "-c", &on]));
    }

    /// `AnduinOS` with its own GRUB on the ESP, signed with the machine's MOK:
    /// the dump found the MOK beside anduinos-grub (boot.loader.mok), or the
    /// firmware booted shim and anduinos-grub is installed.
    pub(super) fn anduinos_signed_grub(&self, via_shim: bool) -> bool {
        // autorewritten
        let has_mok = || {
            let mok = self.layout.v.at(&["boot", "loader", "mok"]);
            mok.is_some_and(|m| !m.is_null())
        };
        let has_package = || {
            let package = ["boot", "packages", "anduinos-grub"];
            self.layout.str_at(&package).is_some()
        };
        self.os_is_one_of(&["anduinos"]) && (has_mok() || (via_shim && has_package()))
    }

    /// What the restored machine's firmware needs to boot `AnduinOS`'s
    /// MOK-signed GRUB: the same MOK, which only the source's machine has.
    pub(super) fn anduinos_mok_note(&self) -> String {
        // autoreviewed: original kept
        let cert = self
            .layout
            .str_at(&["boot", "loader", "mok", "cert"])
            .unwrap_or(crate::boot::ANDUINOS_MOK);
        let key = match self.layout.str_at(&["boot", "loader", "mok", "sha256"]) {
            Some(fp) => format!("the MOK {cert} (SHA-256 {fp})"),
            None => format!("the MOK {cert} (its fingerprint not in the dump)"),
        };
        let target = self.boot_names().grub_efi_target;
        format!(
            "AnduinOS: shim, MokManager and AnduinOS's GRUB, signed with {key}, are the restored ESP's; grub-install --target={target} isn't run (AnduinOS's is plain GRUB and would write an unsigned image), only grub.cfg is remade.  On the same machine its firmware holds the key; on other hardware with Secure Boot on, enroll it again (`mokutil --import {cert}`, then confirm it at MokManager on the next boot) or turn Secure Boot off"
        )
    }

    /// /boot/grub, or Fedora's /boot/grub2.
    pub(crate) fn grub_dir(&self) -> &str {
        self.layout
            .str_at(&["boot", "grub", "dir"])
            .unwrap_or("/boot/grub")
    }

    /// BIOS GRUB's grub-install onto DISK, in the target T; when the layout
    /// has NILFS2, through `GRUB_BIOS_NILFS2`, which makes it hide a NILFS2
    /// superblock at the disk's end from GRUB's look at the whole disk.
    pub(super) fn grub_bios_install(&self, t: &str, disk: &str) -> Cmd {
        // autorewritten
        let grub_install = self.grub_tool("install");
        let install = ["chroot", t, grub_install, "--target=i386-pc", disk];
        let leaves = self.leaves();
        let mut contents = leaves.iter().map(|(_, content)| content);
        if !contents.any(|c| c.get_str("type") == Some("nilfs2")) {
            return Cmd::new(&install);
        }
        let mut argv = vec!["sh", "-c", GRUB_BIOS_NILFS2, "sh", disk];
        argv.extend(install);
        Cmd::new(&argv).why(format!("{disk}: GRUB would take a NILFS2 partition's secondary superblock, when it's the disk's last 4 KiB, for a filesystem on the whole disk, and refuse to embed core.img; while grub-install runs, that superblock's magic is cleared, then put back"))
    }

    /// grub-install / grub-mkconfig, or Fedora's grub2-*.
    pub(crate) fn grub_tool(&self, what: &str) -> &'static str {
        match (self.grub_dir() == "/boot/grub2", what) {
            (true, "install") => "grub2-install",
            (true, _) => "grub2-mkconfig",
            (false, "install") => "grub-install",
            (false, _) => "grub-mkconfig",
        }
    }

    /// Whether the source's grub-install is Debian's, which has
    /// --force-extra-removable (a Debian patch; upstream GRUB has no such
    /// option): Debian's GRUB comes in grub-common and its UEFI packages
    /// are grub-efi-ARCH(-signed); or the system is one of Debian's family.
    pub(super) fn grub_install_is_debians(&self) -> bool {
        let common = self.layout.str_at(&["boot", "packages", "grub-common"]);
        let package = self.layout.str_at(&["boot", "loader", "package"]);
        common.is_some()
            || package.is_some_and(|p| p.starts_with("grub-efi-"))
            || self.os_is_one_of(&DEBIAN_GRUB_IDS)
    }

    /// The version of the package the source's grub-install comes in:
    /// grub2-common's, else grub-common's (the same source package).
    fn grub_install_version(&self) -> Option<&str> {
        ["grub2-common", "grub-common"]
            .iter()
            .find_map(|p| self.layout.str_at(&["boot", "packages", p]))
    }

    /// Whether the source's grub-install is Ubuntu's, by its package's
    /// version ("2.12-1ubuntu7.3", also on TUXEDO OS, Mint, elementary,
    /// Zorin), or, where the dump has none, by the os-release ID.  Whether
    /// it has --no-extra-removable its --help says, at load time
    /// (`GRUB_KEEP_FALLBACK`).
    pub(super) fn grub_install_is_ubuntus(&self) -> bool {
        match self.grub_install_version() {
            Some(version) => version.contains("ubuntu"),
            None => self.os_is_one_of(&UBUNTU_GRUB_IDS) && !self.is_lmde(),
        }
    }

    /// Whether the source's grub-install writes the fallback path by default
    /// (shim, or GRUB without it; `debian_grub_removable`): Ubuntu's since
    /// 2.12, by `grub_install_version`.  For the plan's messages only: what
    /// is run doesn't depend on it.
    pub(super) fn grub_install_writes_fallback(&self) -> bool {
        self.grub_install_version().is_some_and(|v| {
            v.contains("ubuntu")
                && crate::load::reformat::package_version(v).is_some_and(|n| n >= (2, 12))
        })
    }

    /// Ubuntu's grub-install (`a`, its argv: chroot T grub-install ...
    /// --no-nvram) with the fallback path left alone, its loader being a
    /// copy of OTHER, another system's (`others_fallback`):
    /// `GRUB_KEEP_FALLBACK`.
    pub(super) fn grub_keep_fallback(&self, a: &[String], own: &str, other: &str) -> Cmd {
        let (chroot, install) = a.split_at(2.min(a.len()));
        let through = ["sh", "-c", GRUB_KEEP_FALLBACK, "sh"].map(str::to_string);
        Cmd::new(&[chroot, &through, install].concat()).why(format!(
            "{} is a copy of {other}, not of EFI/{own}'s loader: another system's, so EFI/BOOT is left as restored (--no-extra-removable, when this grub-install's --help has it: Ubuntu's writes the fallback path by default)",
            self.boot_names().fallback
        ))
    }

    /// Whether the source's ESP had its fallback loader (EFI/BOOT/BOOTX64.EFI,
    /// BOOTAA64.EFI) as a byte copy of GRUB's image in EFI/ID, as the
    /// dump's ESP inventory says (its `same_as`, which names the first copy
    /// found: either way round, or both naming a third).
    pub(super) fn fallback_is_grub_copy(&self, id: &str) -> bool {
        let n = self.boot_names();
        self.esp_files_same(n.fallback, &format!("EFI/{id}/{}", n.grub))
    }

    /// --removable for upstream GRUB, whose grub-install has no
    /// --force-extra-removable: the image it just wrote to EFI/ID copied to
    /// the fallback path; through shim, shim there with GRUB beside it, as
    /// Debian's option does (shim loads GRUB from its own directory).
    pub(super) fn grub_removable_copy(&self, t: &str, esp: &str, id: &str, via_shim: bool) -> Cmd {
        let what = if via_shim { "shim and GRUB" } else { "GRUB" };
        let os = self.layout.str_at(&["os", "id"]).unwrap_or("this system");
        let script = self.grub_removable_copy_script(t, esp, id, via_shim);
        Cmd::new(&["sh", "-c", &script]).why(format!("--removable: {what} at the fallback path too ({os}'s grub-install has no --force-extra-removable, Debian's option)"))
    }

    /// `grub_removable_copy()`'s shell command.
    fn grub_removable_copy_script(&self, t: &str, esp: &str, id: &str, via_shim: bool) -> String {
        // autorewritten
        let names = self.boot_names();
        let from = shell_quote(&format!("{t}{esp}/EFI/{id}"));
        let dir = shell_quote(&format!("{t}{esp}/EFI/BOOT"));
        let (fallback, shim, grub) = (names.fallback_file, names.shim, names.grub);
        if via_shim {
            format!(
                "mkdir -p {dir} && cp {from}/{shim} {dir}/{fallback} && cp {from}/{grub} {dir}/{grub}"
            )
        } else {
            format!("mkdir -p {dir} && cp {from}/{grub} {dir}/{fallback}")
        }
    }

    /// --removable for the grub-install of Debian's family (`a`, its argv:
    /// chroot T grub-install ... --no-nvram), by what the restored system's
    /// own grub-install lists in its --help, at load time:
    /// --force-extra-removable (Debian's patch):
    /// given; --no-extra-removable (Ubuntu's 2.12, noble's, which elementary
    /// 8 has, 2.12-1ubuntu7.3; Debian's option refused): nothing, since it
    /// writes the fallback path by default
    /// (shim, fbx64.efi and mmx64.efi there, or GRUB without shim: chopin,
    /// 2026-11-25, elementary8-luks's grub-install with EFI/BOOT removed);
    /// neither: upstream's way, GRUB's image (or shim with it) copied there
    /// after it (`grub_removable_copy`).  Then, whichever it was, the fallback
    /// loader must be a byte copy of EFI/ID's shim or GRUB, or load fails
    /// there: the request is never dropped unseen.
    pub(super) fn debian_grub_removable(
        &self,
        a: &[String],
        t: &str,
        esp: &str,
        id: &str,
        via_shim: bool,
    ) -> Cmd {
        // autorewritten
        let names = self.boot_names();
        let install: Vec<String> = a.iter().map(|word| shell_quote(word)).collect();
        let install = install.join(" ");
        let copy = self.grub_removable_copy_script(t, esp, id, via_shim);
        let on_esp = |file: &str| shell_quote(&format!("{t}{esp}/{file}"));
        let fallback = on_esp(names.fallback);
        let shim = on_esp(&format!("EFI/{id}/{}", names.shim));
        let grub = on_esp(&format!("EFI/{id}/{}", names.grub));
        let script = format!(
            "h=$(chroot {} grub-install --help 2>&1); case \"$h\" in *--force-extra-removable*) {install} --force-extra-removable ;; *--no-extra-removable*) {install} ;; *) {install} && {copy} ;; esac && {{ cmp -s {fallback} {shim} || cmp -s {fallback} {grub} || {{ echo \"--removable: {} is not a copy of EFI/{}/{} or {} after grub-install\" >&2; exit 1; }}; }}",
            shell_quote(t),
            names.fallback,
            dq_escape(id),
            names.shim,
            names.grub
        );
        Cmd::new(&["sh", "-c", &script]).why(format!(
            "--removable: GRUB at the fallback path too, {}, as this grub-install does it (its --help: --force-extra-removable, Debian's; --no-extra-removable, Ubuntu's 2.12, which writes it by default; else its image copied there), then checked",
            names.fallback
        ))
    }

    /// The target disks whose source has GRUB's BIOS core in its BIOS boot
    /// partition, as the dump's `boot_code` found it (a UEFI install that is
    /// a BIOS install too).  A disk with a BIOS boot partition and no core
    /// recorded gets a note: it boots by UEFI only.
    pub(crate) fn grub_core_partition_devices(&mut self) -> Vec<String> {
        // autoreviewed: original kept
        let mut out = Vec::new();
        for (src, t, _, core) in self.bios_boot_disks() {
            if core {
                out.push(format!("/dev/{t}"));
            } else {
                self.notes.push(format!("{src} has a BIOS boot partition, but the dump records no GRUB core in it: no BIOS boot code is written, and /dev/{t} boots by UEFI only"));
            }
        }
        out
    }

    /// The source disks GRUB reads /boot from (else /): those under its
    /// device (md members, device-mapper slaves, a multi-device btrfs's
    /// devices), or a ZFS mount's pool's.  Empty when the dump doesn't say.
    fn grub_boot_set_disks(&self) -> Vec<String> {
        // autorewritten
        let mounts = self.layout.arr(&["storage", "mounts"]);
        let mount_at = |dir| mounts.iter().find(|m| m.get_str("target") == Some(dir));
        let Some(mount) = mount_at("/boot").or_else(|| mount_at("/")) else {
            return Vec::new();
        };
        let mut disks = Vec::new();
        if let Some(dev) = mount.get_str("device") {
            disks = self.disks_under(dev);
            if let Some(fs) = self.btrfs_fs_on(dev) {
                let members = fs.arr_at(&["devices"]).iter().filter_map(Value::as_str);
                disks.extend(members.flat_map(|member| self.disks_under(member)));
            }
        } else if mount.get_str("fstype") == Some("zfs")
            && let Some(dataset) = mount.get_str("source")
        {
            disks = self.pool_disks(dataset.split('/').next().unwrap_or_default());
        }
        let mut out = Vec::new();
        for disk in disks {
            push_once(&mut out, disk);
        }
        out
    }

    /// debconf's answer to where GRUB goes, where the source has one.
    fn debconf_install_devices(&self) -> Option<&str> {
        self.layout
            .str_at(&["boot", "grub", "debconf", "grub-pc/install_devices"])
    }

    /// A note for each disk whose MBR held GRUB on the source but which
    /// isn't among DEVS, the disks BIOS GRUB goes on, because debconf's
    /// grub-pc/install_devices leaves it out (grub-install run on it by
    /// hand: a mirror's second disk).  Its MBR is written anew without boot
    /// code (audit cmds2-6).
    pub(super) fn grub_mbr_left_out(&mut self, devs: &[String]) {
        // autorewritten
        if self.debconf_install_devices().is_none() {
            return;
        }
        let layout = self.layout;
        for disk in &layout.disks {
            let device = layout.device(&disk.name);
            if device.and_then(|d| d.str_at(&["boot_code", "kind"])) != Some("grub2") {
                continue;
            }
            let Some(target) = self.names.mapping.target_of(&disk.name) else {
                continue;
            };
            let dev = format!("/dev/{target}");
            if !devs.contains(&dev) {
                self.notes.push(format!("BIOS GRUB: {}'s MBR held GRUB's boot code on the source, but debconf's grub-pc/install_devices doesn't name it, so {dev} gets none; `grub-install {dev}` on the restored system gives it boot code again", disk.name));
            }
        }
    }

    /// The target disks BIOS GRUB goes on: those debconf's
    /// grub-pc/install_devices names.  When it names none, each disk whose
    /// MBR held GRUB 2's boot code.  When it names some, but also a device
    /// the layout doesn't have (its answer is stale), each disk GRUB reads
    /// /boot from whose MBR held GRUB 2 with its core too; a disk outside
    /// that boot set that debconf leaves out stays as it was.  A stick
    /// backup of a degraded ubuntu26-zfsmirror (stick-stacks Q41 drop1)
    /// sees the guest's /dev/vda as nvme0n1, and the heal names the disk it
    /// adds for the missing one after the ZFS leaf's /dev/vdb: debconf's
    /// "/dev/vda, /dev/vdb" found only vdb, and the disk that was in the
    /// backup got no boot code.
    pub(crate) fn grub_bios_devices(&self) -> Vec<String> {
        // autorewritten
        let (mut out, stale) = self.debconf_grub_disks();
        if !out.is_empty() && !stale {
            return out;
        }
        let boot_set = (!out.is_empty()).then(|| self.grub_boot_set_disks());
        for disk in &self.layout.disks {
            let device = self.layout.device(&disk.name);
            let Some(code) = device.and_then(|d| d.get("boot_code")) else {
                continue;
            };
            let had_grub = code.get_str("kind") == Some("grub2")
                && boot_set.as_ref().is_none_or(|set| {
                    code.get_bool("grub_core_present") == Some(true) && set.contains(&disk.name)
                });
            if had_grub && let Some(target) = self.names.mapping.target_of(&disk.name) {
                push_once(&mut out, format!("/dev/{target}"));
            }
        }
        out
    }

    /// The target disks that debconf's answer names, and whether it is stale:
    /// it names a device that the layout doesn't have.
    fn debconf_grub_disks(&self) -> (Vec<String>, bool) {
        // autorewritten
        let (mut out, mut stale) = (Vec::new(), false);
        let answer = self.debconf_install_devices().unwrap_or_default();
        let paths = answer.split([',', ' ']).map(str::trim);
        for path in paths.filter(|p| !p.is_empty()) {
            let Some(src) = self.names.src_of_path(path) else {
                stale = true;
                continue;
            };
            if let Some(dev) = self.names.dev(&src) {
                push_once(&mut out, dev);
            }
        }
        (out, stale)
    }
}
