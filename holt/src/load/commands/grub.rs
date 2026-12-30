//! GRUB installed again: whose `grub-install` it is, on which disks, its
//! menu, and the copy at the EFI fallback path.

use super::Builder;
use super::cmd::{Cmd, dq_escape};
use super::names::s;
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
/// (`ata-`, `scsi-`, `virtio-`, `nvme-`) first, then `wwn-`, then NVMe's
/// `nvme-eui.`.  A USB disk (a `usb-` link), or one with no such link, is
/// left alone, as are all but that one-line form (UEFI's plain
/// `grub2-install`, a missing file) and a line naming that link already.
/// detectloader takes the link: `read_grub2_install_sh` takes any
/// `/dev/\S+`, and `typeOfMBR` opens it through `devices::make`, which
/// returns an existing path as it is.
pub(super) fn drakx_install_sh(t: &str, disk: &str, os: &str, package: &str) -> Cmd {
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

impl Builder<'_> {
    /// grub.cfg remade, with the LANG the source's was made with: it
    /// decides whether grub.cfg loads gettext and sets lang.  Debian and its
    /// derivatives have update-grub; Arch and Fedora run grub-mkconfig.
    fn update_grub(&self, t: &str) -> Cmd {
        let lang = match self.layout.str_at(&["boot", "grub", "grub_cfg", "lang"]) {
            Some(l) if !l.is_empty() => format!("LANG={l}.UTF-8"),
            _ => "LANG=C".to_string(),
        };
        if matches!(self.layout.str_at(&["os", "id"]), Some(id) if DEBIAN_GRUB_IDS.contains(&id)) {
            return Cmd::new(&["chroot", t, "env", &lang, "update-grub"]);
        }
        let cfg = format!("{}/grub.cfg", self.grub_dir());
        Cmd::new(&[
            "chroot",
            t,
            "env",
            &lang,
            self.grub_tool("mkconfig"),
            "-o",
            &cfg,
        ])
    }

    /// grub.cfg remade with os-prober out of the way: in the rescue system
    /// it would find the rescue system's own disks and list them.
    pub(crate) fn remake_grub_cfg(&self, t: &str, out: &mut Vec<Cmd>) {
        let (off, on) = crate::load::qubes::os_prober_off(t, self.is_pclinuxos());
        out.push(
            Cmd::new(&["sh", "-c", &off])
                .why("os-prober off: it would list the rescue system's disks"),
        );
        out.push(self.update_grub(t));
        out.push(Cmd::new(&["sh", "-c", &on]));
    }

    pub(super) fn anduinos_signed_grub(&self, via_shim: bool) -> bool {
        self.layout.str_at(&["os", "id"]) == Some("anduinos")
            && (self
                .layout
                .v
                .at(&["boot", "loader", "mok"])
                .is_some_and(|m| !m.is_null())
                || (via_shim
                    && self
                        .layout
                        .str_at(&["boot", "packages", "anduinos-grub"])
                        .is_some()))
    }

    /// What the restored machine's firmware needs to boot `AnduinOS`'s
    /// MOK-signed GRUB: the same MOK, which only the source's machine has.
    pub(super) fn anduinos_mok_note(&self) -> String {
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
        let install = [
            "chroot",
            t,
            self.grub_tool("install"),
            "--target=i386-pc",
            disk,
        ];
        if !self
            .leaves()
            .iter()
            .any(|(_, c)| s(c, "type").as_deref() == Some("nilfs2"))
        {
            return Cmd::new(&install);
        }
        let mut a = vec!["sh", "-c", GRUB_BIOS_NILFS2, "sh", disk];
        a.extend(install);
        Cmd::new(&a).why(format!("{disk}: GRUB would take a NILFS2 partition's secondary superblock, when it's the disk's last 4 KiB, for a filesystem on the whole disk, and refuse to embed core.img; while grub-install runs, that superblock's magic is cleared, then put back"))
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
        self.layout
            .str_at(&["boot", "packages", "grub-common"])
            .is_some()
            || self
                .layout
                .str_at(&["boot", "loader", "package"])
                .is_some_and(|p| p.starts_with("grub-efi-"))
            || matches!(self.layout.str_at(&["os", "id"]), Some(id) if DEBIAN_GRUB_IDS.contains(&id))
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
            Some(v) => v.contains("ubuntu"),
            None => {
                matches!(self.layout.str_at(&["os", "id"]), Some(id) if UBUNTU_GRUB_IDS.contains(&id))
                    && !self.is_lmde()
            }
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
        let mut argv: Vec<&str> = chroot.iter().map(String::as_str).collect();
        argv.extend(["sh", "-c", GRUB_KEEP_FALLBACK, "sh"]);
        argv.extend(install.iter().map(String::as_str));
        Cmd::new(&argv).why(format!(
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
        Cmd::new(&["sh", "-c", &self.grub_removable_copy_script(t, esp, id, via_shim)]).why(format!("--removable: {what} at the fallback path too ({}'s grub-install has no --force-extra-removable, Debian's option)", self.layout.str_at(&["os", "id"]).unwrap_or("this system")))
    }

    /// `grub_removable_copy()`'s shell command.
    fn grub_removable_copy_script(&self, t: &str, esp: &str, id: &str, via_shim: bool) -> String {
        let n = self.boot_names();
        let (from, dir) = (
            shell_quote(&format!("{t}{esp}/EFI/{id}")),
            shell_quote(&format!("{t}{esp}/EFI/BOOT")),
        );
        let (f, g) = (n.fallback_file, n.grub);
        if via_shim {
            let sh = n.shim;
            return format!(
                "mkdir -p {dir} && cp {from}/{sh} {dir}/{f} && cp {from}/{g} {dir}/{g}"
            );
        }
        format!("mkdir -p {dir} && cp {from}/{g} {dir}/{f}")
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
        let n = self.boot_names();
        let install = a
            .iter()
            .map(|x| shell_quote(x))
            .collect::<Vec<_>>()
            .join(" ");
        let copy = self.grub_removable_copy_script(t, esp, id, via_shim);
        let dir = format!("{t}{esp}/EFI/{id}");
        let (fb, sh, g) = (
            shell_quote(&format!("{t}{esp}/{}", n.fallback)),
            shell_quote(&format!("{dir}/{}", n.shim)),
            shell_quote(&format!("{dir}/{}", n.grub)),
        );
        let script = format!(
            "h=$(chroot {} grub-install --help 2>&1); case \"$h\" in *--force-extra-removable*) {install} --force-extra-removable ;; *--no-extra-removable*) {install} ;; *) {install} && {copy} ;; esac && {{ cmp -s {fb} {sh} || cmp -s {fb} {g} || {{ echo \"--removable: {} is not a copy of EFI/{}/{} or {} after grub-install\" >&2; exit 1; }}; }}",
            shell_quote(t),
            n.fallback,
            dq_escape(id),
            n.shim,
            n.grub
        );
        Cmd::new(&["sh", "-c", &script]).why(format!(
            "--removable: GRUB at the fallback path too, {}, as this grub-install does it (its --help: --force-extra-removable, Debian's; --no-extra-removable, Ubuntu's 2.12, which writes it by default; else its image copied there), then checked",
            n.fallback
        ))
    }

    /// The target disks whose source has GRUB's BIOS core in its BIOS boot
    /// partition, as the dump's `boot_code` found it (a UEFI install that is
    /// a BIOS install too).  A disk with a BIOS boot partition and no core
    /// recorded gets a note: it boots by UEFI only.
    pub(crate) fn grub_core_partition_devices(&mut self) -> Vec<String> {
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
        let mounts = self.layout.arr(&["storage", "mounts"]);
        let Some(m) = ["/boot", "/"].iter().find_map(|t| {
            mounts
                .iter()
                .find(|m| s(m, "target").as_deref() == Some(*t))
        }) else {
            return Vec::new();
        };
        let mut out: Vec<String> = Vec::new();
        let mut add = |ds: Vec<String>| {
            for d in ds {
                if !out.contains(&d) {
                    out.push(d);
                }
            }
        };
        if let Some(dev) = s(m, "device") {
            add(self.disks_under(&dev));
            if let Some(fs) = self.btrfs_fs_on(&dev) {
                for d in fs
                    .get("devices")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                {
                    add(self.disks_under(d));
                }
            }
        } else if s(m, "fstype").as_deref() == Some("zfs") {
            if let Some(src) = s(m, "source") {
                add(self.pool_disks(src.split('/').next().unwrap_or_default()));
            }
        }
        out
    }

    /// A note for each disk whose MBR held GRUB on the source but which
    /// isn't among DEVS, the disks BIOS GRUB goes on, because debconf's
    /// grub-pc/install_devices leaves it out (grub-install run on it by
    /// hand: a mirror's second disk).  Its MBR is written anew without boot
    /// code (audit cmds2-6).
    pub(super) fn grub_mbr_left_out(&mut self, devs: &[String]) {
        if self
            .layout
            .str_at(&["boot", "grub", "debconf", "grub-pc/install_devices"])
            .is_none()
        {
            return;
        }
        for d in &self.layout.disks {
            let grub = self
                .layout
                .device(&d.name)
                .and_then(|v| v.at(&["boot_code", "kind"]))
                .and_then(Value::as_str)
                == Some("grub2");
            let Some(tg) = self.names.mapping.target_of(&d.name).filter(|_| grub) else {
                continue;
            };
            let dev = format!("/dev/{tg}");
            if !devs.contains(&dev) {
                self.notes.push(format!("BIOS GRUB: {}'s MBR held GRUB's boot code on the source, but debconf's grub-pc/install_devices doesn't name it, so {dev} gets none; `grub-install {dev}` on the restored system gives it boot code again", d.name));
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
        let mut out: Vec<String> = Vec::new();
        let mut stale = false;
        if let Some(list) =
            self.layout
                .str_at(&["boot", "grub", "debconf", "grub-pc/install_devices"])
        {
            for p in list
                .split([',', ' '])
                .map(str::trim)
                .filter(|p| !p.is_empty())
            {
                match self.names.src_of_path(p) {
                    Some(src) => {
                        if let Some(d) = self.names.dev(&src) {
                            if !out.contains(&d) {
                                out.push(d);
                            }
                        }
                    }
                    None => stale = true,
                }
            }
        }
        let none = out.is_empty();
        if none || stale {
            let boot_set = if none {
                Vec::new()
            } else {
                self.grub_boot_set_disks()
            };
            for d in &self.layout.disks {
                let code = self.layout.device(&d.name).and_then(|v| v.get("boot_code"));
                let at = |k: &str| code.and_then(|c| c.get(k));
                let mut grub = at("kind").and_then(Value::as_str) == Some("grub2");
                if !none {
                    grub = grub
                        && at("grub_core_present").and_then(Value::as_bool) == Some(true)
                        && boot_set.contains(&d.name);
                }
                if let (true, Some(t)) = (grub, self.names.mapping.target_of(&d.name)) {
                    let dev = format!("/dev/{t}");
                    if !out.contains(&dev) {
                        out.push(dev);
                    }
                }
            }
        }
        out
    }
}
