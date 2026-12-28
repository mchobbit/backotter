//! `load` for Tiny Hat (docs/design/tinyhat.md, "load").  The partition
//! stage makes the image's MBR table as the dump has it (the disk id
//! 0x7417a700, which the initramfs looks for, types, the bootable flag and
//! starts; only THDATA, p3, may change size, under --fit-largest); format
//! keeps every label and UUID (TINYHAT's fixed one among them) and the ESP's
//! FAT volume id, and makes the small XFS file systems with mkfs.xfs's test
//! variables (`commands::mkfs_xfs`).  The mount stage mounts the three
//! partitions at the backup's tree: the ESP at /run/tinyhat/esp, TINYHAT at
//! /run/tinyhat/boot, THDATA at /persist; there is no `/` and no fstab.
//!
//! The boot stage regenerates nothing: there is no root to chroot into, and
//! the kernel, initramfs, GRUB's configuration and the squashfs are
//! restored as files.  It checks them (the squashfs's size and SHA-256
//! against the dump), writes the MBR's boot code and the gap after it
//! (GRUB's core.img, which exists as no file) back byte for byte, and makes
//! no UEFI entry: the source has none, and boots by the removable path.
//!
//! The 32-bit image (arch.cfg i686) is restored the same way, from an
//! offline dump only (`dump --disk` from the 64-bit rescue image; bko-holt
//! can't run on its 32-bit kernel): its ESP is checked for GRUB's
//! BOOTIA32.EFI, and it boots by BIOS only, from the MBR's code and the gap.

use super::commands::{Builder, Cmd, log_copy};
use crate::json::Value;
use crate::tinyhat::{
    BOOT_AT, BOOTIA32, BOOTX64, DATA_AT, ESP_AT, GRUB_CFG, INITRAMFS, KERNEL, ROOT_SFS,
};

/// What a restored Tiny Hat tree has once the restore is done: TINYHAT's
/// squashfs.
pub const MARKER: &str = "run/tinyhat/boot/tinyhat/root.sfs";
/// Where the boot stage's log goes, under THDATA (the running system's
/// /var/lib/tinyhat, `state` bind-mounted there).
pub const LOG_IN_DATA: &str = "state/bko-holt";

/// The layout's boot.tinyhat, when the source is Tiny Hat.
pub fn of(layout: &Value) -> Option<&Value> {
    layout
        .at(&["boot", "tinyhat"])
        .filter(|v| v.as_object().is_some())
}

/// boot.tinyhat's partition of ROLE (esp, boot, data).
pub fn part<'a>(th: &'a Value, role: &str) -> Option<&'a Value> {
    th.get("partitions")
        .and_then(Value::as_array)?
        .iter()
        .find(|p| p.get("role").and_then(Value::as_str) == Some(role))
}

/// The roles, their names in messages and where each is in the tree.
const ROLES: [(&str, &str, &str); 3] = [
    ("esp", "the ESP (p1)", ESP_AT),
    ("boot", "TINYHAT (p2)", BOOT_AT),
    ("data", "THDATA (p3)", DATA_AT),
];

/// The loader the check looks for on the ESP, and what it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EspLoader {
    pub path: &'static str,
    pub what: &'static str,
}

/// The 64-bit image's: shim, which UEFI boots with no NVRAM entry.
pub const SHIM_X64: EspLoader = EspLoader {
    path: BOOTX64,
    what: "shim at the removable path, which UEFI boots",
};
/// The 32-bit image's: its only UEFI loader, though its kernel has no EFI
/// and it boots by BIOS (the MBR's code and the gap).
pub const GRUB_IA32: EspLoader = EspLoader {
    path: BOOTIA32,
    what: "GRUB's 32-bit UEFI loader; the image boots by BIOS",
};

/// The loader the ESP of the image of ARCH (arch.cfg's) has.
pub fn esp_loader(arch: Option<&str>) -> EspLoader {
    match arch {
        Some("i686") => GRUB_IA32,
        _ => SHIM_X64,
    }
}

/// boot.tinyhat's arch.cfg architecture.
fn arch_of(th: &Value) -> Option<&str> {
    th.str_at(&["boot", "arch_cfg", "arch"])
}

/// The check of a restored tree at T, as a shell script: TINYHAT has the
/// kernel, the initramfs, GRUB's configuration and the squashfs, the
/// squashfs of SIZE bytes with SHA (the dump's: empty to skip); the ESP has
/// LOADER (`esp_loader`); THDATA has ROOT's upper (the overlay upper of
/// this squashfs; empty to skip).  Nothing is followed through a link: a
/// link where a file should be is a mismatch.  It says every mismatch, not
/// only the first.
pub fn check_script(t: &str, size: &str, sha: &str, root: &str, loader: EspLoader) -> String {
    // autorewritten
    let q = super::shell_quote;
    let (t, size, sha, root) = (q(t), q(size), q(sha), q(root));
    let EspLoader { path, what } = loader;
    format!(
        r#"t=$(readlink -f {t}) || exit 1; size={size}; sha={sha}; root={root}; errs=; nbad=0
err() {{ errs="${{errs}}tinyhat: $*
"; nbad=$((nbad + 1)); }}
b=$t{BOOT_AT}; e=$t{ESP_AT}; d=$t{DATA_AT}
file() {{ [ ! -L "$1" ] && [ -f "$1" ]; }}
for f in {KERNEL} {INITRAMFS} {GRUB_CFG}; do file "$b/$f" || err "TINYHAT has no $f"; done
s=$b/{ROOT_SFS}
if file "$s"; then
  z=$(stat -c %s "$s"); [ -z "$size" ] || [ "$z" = "$size" ] || err "{ROOT_SFS} is $z bytes, not the dump's $size"
  if [ -n "$sha" ]; then h=$(sha256sum < "$s" | cut -d' ' -f1); [ "$h" = "$sha" ] || err "{ROOT_SFS}'s SHA-256 is $h, not the dump's $sha"; fi
else
  err "TINYHAT has no {ROOT_SFS}"
fi
file "$e/{path}" || err "the ESP has no {path} ({what})"
[ -z "$root" ] || {{ [ ! -L "$d/$root" ] && [ -d "$d/$root/upper" ]; }} || err "THDATA has no $root/upper, the overlay upper of this squashfs"
[ -z "$errs" ] || {{ printf %s "$errs" >&2; echo "tinyhat: $nbad mismatches in the restored TINYHAT, ESP and THDATA" >&2; exit 1; }}
echo "tinyhat: TINYHAT has the kernel, the initramfs, GRUB's configuration and {ROOT_SFS}${{size:+ ($size bytes)}}; the ESP has {path}${{root:+; THDATA has $root}}"
"#
    )
}

/// The ownership and mode options of a vfat mount (`uid=` and the rest):
/// what a vfat shows as its files' owners and modes, so what the backup
/// recorded of them when it read the ESP through that mount.
const FAT_OWNER_OPTIONS: [&str; 5] = ["uid=", "gid=", "fmask=", "dmask=", "umask="];

/// `xfs_io -x -c "resblks 0" DIR`, right after TINYHAT is mounted at DIR
/// for the restore: a read-write XFS mount keeps a reserve of free blocks
/// (8192 of them, 32 MiB, on TINYHAT's size) for its own metadata, and
/// TINYHAT, written as Tiny Hat's image makes it, has about 25 MiB free
/// once its files are on it (one of them the 682 MB squashfs): with the
/// reserve the restore runs out of space (ENOSPC, the squashfs cut short;
/// docs/design/tinyhat.md, "The small image's free space", found in TH4).
/// The reserve is the mount's, in memory: the filesystem on the disk is
/// unchanged by it, and the next mount (the restored system's, read-only)
/// has its own.
pub fn no_reserve(dir: &str) -> Cmd {
    let why = "Tiny Hat: TINYHAT's mount keeps no reserve of free blocks, which a read-write XFS mount takes for its metadata (32 MiB here): TINYHAT has about 25 MiB free once restored, so with it the squashfs wouldn't fit; the reserve is this mount's only, nothing on the disk changes";
    Cmd::new(&["xfs_io", "-x", "-c", "resblks 0", dir]).why(why)
}

impl Builder<'_> {
    /// The three partitions at the backup's tree, which no fstab line
    /// mounts.  The XFS ones with nouuid: every Tiny Hat disk's TINYHAT has
    /// the same UUID, so a rescue system with the source's disk attached
    /// too would refuse the second.  The ESP with the ownership and mode
    /// options of the mount the dump read it through (Tiny Hat's udev rule
    /// automounts it at /media/NAME with uid=1000), so that the owners and
    /// modes the backup recorded are what the restore sets.
    pub(crate) fn tinyhat_mounts(&mut self, th: &Value) -> Vec<(String, Cmd)> {
        // autorewritten
        let mut out = Vec::new();
        for (role, what, at) in ROLES {
            let Some(p) = part(th, role) else {
                continue; // tinyhat_problems says so
            };
            let fstype = p.get_str("fstype").filter(|ty| !ty.is_empty());
            let (Some(src), Some(ty)) = (p.get_str("device"), fstype) else {
                self.problems.push(format!(
                    "Tiny Hat: the dump doesn't say which device or filesystem {what} is"
                ));
                continue;
            };
            let Some(node) = self.names.dev(src) else {
                self.problems
                    .push(format!("Tiny Hat: {what} is {src}, which isn't restored"));
                continue;
            };
            let opts = match ty {
                "xfs" => "nouuid".to_string(),
                "vfat" => self.tinyhat_esp_options(),
                _ => "defaults".to_string(),
            };
            let dir = format!("{}{at}", self.opts.target);
            let mount = Cmd::new(&["mount", "-t", ty, "-o", &opts, &node, &dir])
                .why(format!("Tiny Hat: {what}, at {at} in the backup's tree"));
            out.push((at.to_string(), mount));
        }
        out
    }

    /// The ESP's mount options: the ownership and mode ones of the source's
    /// mount the backup read it from (`storage.backup_sources`' `from`),
    /// each once, else `defaults`.
    fn tinyhat_esp_options(&self) -> String {
        // autorewritten
        let source = self
            .layout
            .arr(&["storage", "backup_sources"])
            .iter()
            .find(|b| b.get_str("path") == Some(ESP_AT));
        let mount = source.and_then(|b| b.get_str("from")).and_then(|from| {
            self.layout
                .arr(&["storage", "mounts"])
                .iter()
                .find(|m| m.get_str("target") == Some(from))
        });
        let mut kept = Vec::new();
        for key in ["options", "super_options"] {
            let options = mount.and_then(|m| m.get_str(key)).unwrap_or_default();
            for o in options.split(',') {
                if FAT_OWNER_OPTIONS.iter().any(|k| o.starts_with(k)) && !kept.contains(&o) {
                    kept.push(o);
                }
            }
        }
        if kept.is_empty() {
            "defaults".into()
        } else {
            kept.join(",")
        }
    }

    /// What load doesn't restore on Tiny Hat (plan problems), and what the
    /// plan should say (notes).
    fn tinyhat_problems(&mut self, th: &Value) {
        // autorewritten
        for refusal in th.arr_at(&["refusals"]).iter().filter_map(Value::as_str) {
            self.problems
                .push(format!("the dump refused this system: {refusal}"));
        }
        if self.opts.new_uuids {
            self.problems.push("Tiny Hat with --new-uuids isn't restored: its initramfs looks for the disk id 0x7417a700, and GRUB and the initramfs find TINYHAT and THDATA by label (TINYHAT's UUID is the same on every Tiny Hat disk)".into());
        }
        self.tinyhat_arch_problems(th);
        self.tinyhat_geometry_problems(th);
        let i686 = arch_of(th) == Some("i686");
        self.tinyhat_area_problems(th, i686);
        self.tinyhat_notes(th, i686);
    }

    /// The 64-bit image is restored from any dump, the 32-bit one only from
    /// an offline dump (`dump --disk` from the 64-bit rescue image): a dump
    /// that doesn't say it was offline is taken for a live one.
    fn tinyhat_arch_problems(&mut self, th: &Value) {
        // autorewritten
        let offline = th.get_bool("live") == Some(false);
        let problem = match arch_of(th) {
            Some("x86_64") => return,
            Some("i686") if offline => return,
            Some("i686") => "Tiny Hat i686 (the 32-bit image): this dump says it was made live, on the running system: load restores the 32-bit image only from an offline dump (`bko-holt dump --disk` from BackOtter's 64-bit rescue image), as bko-holt, a 64-bit program, can't run on its 32-bit kernel".into(),
            other => format!(
                "Tiny Hat: arch.cfg says tinyhat_arch={}: load restores the x86_64 image, and the 32-bit (i686) one dumped offline, only",
                other.unwrap_or("(nothing)")
            ),
        };
        self.problems.push(problem);
    }

    /// The image's geometry: p1 and p2 as they were, only THDATA may change
    /// size (--fit-largest), and p1 where the gap ends.
    fn tinyhat_geometry_problems(&mut self, th: &Value) {
        // autorewritten
        for (role, what, _) in ROLES {
            let Some(p) = part(th, role) else {
                self.problems
                    .push(format!("Tiny Hat: the dump has no {what}"));
                continue;
            };
            if role == "data" {
                continue;
            }
            let dev = p.get_str("device").unwrap_or_default();
            let planned = self.layout.device(dev);
            let size = planned.and_then(|d| d.get_u64("size_bytes"));
            let start = planned.and_then(|d| d.get_u64("start_bytes"));
            if let Some(was) = p.get_u64("size_bytes").filter(|&was| size != Some(was)) {
                self.problems.push(format!(
                    "Tiny Hat: {what} ({dev}) would be {} bytes instead of the image's {was}: only THDATA (p3) may change size (--fit-largest or --fit)",
                    size.map_or_else(|| "of no size the layout says".into(), |n| n.to_string())
                ));
            }
            if let (Some(was), Some(now)) = (p.get_u64("start_bytes"), start) {
                if was != now {
                    self.problems.push(format!("Tiny Hat: {what} ({dev}) would start at byte {now} instead of the image's {was}"));
                }
            }
        }
    }

    /// The boot areas' problems: what `bko-holt boot-areas` would refuse,
    /// said at plan time.  I686: the 32-bit image, which boots by them only.
    fn tinyhat_area_problems(&mut self, th: &Value, i686: bool) {
        // autorewritten
        let Some(areas) = th.get("boot_areas").filter(|a| !a.is_null()) else {
            if th.get("boot_areas_error").is_some() {
                // The dump couldn't read them: load/bootarea.rs says it.
            } else if i686 {
                self.problems.push("Tiny Hat i686 (the 32-bit image): the dump has neither the MBR's boot code nor GRUB's core.img in the gap after it, and the image boots by BIOS only (its kernel has no EFI): the restored disk wouldn't boot".into());
            } else {
                self.notes.push("Tiny Hat: the dump has neither the MBR's boot code nor GRUB's core.img in the gap after it, so the restored disk boots by UEFI only".into());
            }
            return;
        };

        let disk = areas.get_str("disk").unwrap_or_default();
        let p1 = crate::tinyhat::P1_START;
        let had = areas.get_u64("first_partition_lba");
        // The first partition on the table the partition stage writes.
        let first = self
            .layout
            .disks
            .iter()
            .find(|d| d.name == disk)
            .and_then(|d| d.parts.iter().map(|p| p.start_lba).min());
        if had != Some(p1) || first != Some(p1) {
            let sector = |lba: Option<u64>| lba.map_or_else(|| "?".into(), |n| n.to_string());
            self.problems.push(format!(
                "Tiny Hat: the first partition of {disk} started at sector {} and would start at {}, not at {p1} as in Tiny Hat's image: the gap after the MBR, where GRUB's core.img is, isn't written over a partition",
                sector(had),
                sector(first)
            ));
            return;
        }

        let code = (
            "the MBR's boot code",
            areas.get_str("mbr_code_b64"),
            areas.get_str("mbr_code_sha256"),
            None,
        );
        let gap = (
            "the gap's core.img",
            areas.str_at(&["gap", "image_b64"]),
            areas.str_at(&["gap", "sha256"]),
            areas.get("gap"),
        );
        for (what, b64, sha, gap) in [code, gap] {
            let Some(b64) = b64 else {
                continue; // the dump doesn't have it
            };
            let fault = match crate::bytes::unbase64(b64) {
                None => Some(format!("{what} in the dump isn't base64")),
                Some(bytes) if sha != Some(crate::bytes::sha256_hex(&bytes).as_str()) => {
                    Some(format!(
                        "{what} in the dump isn't what its SHA-256 says: the dump was changed or cut short, and the bytes aren't written"
                    ))
                }
                Some(bytes) => super::snapcore::area_fault(what, &bytes, gap),
            };
            if let Some(fault) = fault {
                self.problems.push(format!("Tiny Hat: {fault}"));
            }
        }
    }

    /// What the user should know of the restored disk.
    fn tinyhat_notes(&mut self, th: &Value, i686: bool) {
        // autorewritten
        let disk = th.get_str("disk").unwrap_or_default();
        let bigger = self.names.mapping.bigger.iter().any(|d| d == disk);
        if bigger && self.opts.fit_by(disk).is_none() {
            self.notes.push(format!("Tiny Hat: the target is bigger than {disk}; Tiny Hat itself grows THDATA (p3) over the free space at its first boot when 64 MiB or more follows it (tinyhat-persist's grow: sfdisk, then xfs_growfs at the next mount)"));
        }
        if self.opts.no_nvram || self.opts.removable {
            self.notes.push(if i686 {
                format!("Tiny Hat: --no-nvram and --removable change nothing: load makes no UEFI entry (the source has none: the 32-bit image boots by BIOS, from the MBR's boot code and the gap; the ESP's {BOOTIA32} is restored as a file)")
            } else {
                format!("Tiny Hat: --no-nvram and --removable change nothing: load makes no UEFI entry (the source has none: the ESP's {BOOTX64} is the removable path UEFI boots)")
            });
        }
        self.notes.push("Tiny Hat: boot the restored disk with the source's disk detached: every Tiny Hat disk has the same disk id, TINYHAT label and UUID, and THDATA label, and GRUB and the initramfs take the first they find".into());
        if !i686 {
            self.notes.push("Tiny Hat: under Secure Boot a new machine needs the image's certificate (TINY_HAT_SECURE_BOOT.cer on the ESP) enrolled in MokManager first: the enrolment is in the machine's NVRAM, not on the disk".into());
        } else if th.get("boot_areas").is_some_and(|a| !a.is_null()) {
            self.notes.push("Tiny Hat i686 (the 32-bit image): boots by BIOS only (its kernel has no EFI): what boots it is the MBR's boot code and GRUB's core.img in the gap, which the boot stage writes back; boot the target machine by BIOS (legacy or CSM)".into());
        }
    }

    /// The boot stage on Tiny Hat (docs/design/tinyhat.md, "load").
    pub(crate) fn tinyhat_boot(&mut self, th: &Value) -> Vec<Cmd> {
        // autorewritten
        self.tinyhat_problems(th);
        let t = &self.opts.target;
        let restored = "Tiny Hat: the ESP, TINYHAT and THDATA are restored as they were; no grub-install, no grub-mkconfig, no initramfs, no chroot (there is no root to chroot into: / is the squashfs under THDATA's upper), and no UEFI entry (the source has none)";
        self.notes.push(restored.into());
        let mut out = vec![
            Cmd::note(format!(
                "refuses to start unless {t}/{MARKER} is there: the restored TINYHAT"
            )),
            self.atimes_cmd(t, "if-missing"),
            Cmd::note(restored),
            self.tinyhat_check(th),
        ];
        out.extend(self.tinyhat_boot_areas(th));
        let data = format!("{t}{DATA_AT}");
        out.push(
            log_copy(&data, &format!("{data}/{LOG_IN_DATA}"))
                .why("this restore's log, on the restored THDATA (the running system's /var/lib/tinyhat/bko-holt)"),
        );
        out.extend(self.boot_tail(t));
        out
    }

    /// The check of the restored files against what the dump read
    /// (`check_script`).
    fn tinyhat_check(&mut self, th: &Value) -> Cmd {
        // autorewritten
        let size = th
            .u64_at(&["boot", "squashfs", "size_bytes"])
            .map(|n| n.to_string())
            .unwrap_or_default();
        let sha = th
            .str_at(&["boot", "squashfs", "sha256"])
            .unwrap_or_default();
        if size.is_empty() || sha.is_empty() {
            self.notes.push(format!("Tiny Hat: the dump has no size or SHA-256 of {ROOT_SFS}, so the restored one is checked for being there only"));
        }
        let root = th.str_at(&["data", "current_root"]).unwrap_or_default();
        let loader = esp_loader(arch_of(th));
        let why = format!(
            "the restored TINYHAT has the kernel, the initramfs, GRUB's configuration and the squashfs the dump read (its size and SHA-256), the ESP has {} ({}), and THDATA the squashfs's own upper",
            loader.path, loader.what
        );
        let script = check_script(&self.opts.target, &size, sha, root, loader);
        Cmd::new(&["sh", "-c", &script]).why(why).warns()
    }

    /// The MBR's code and the gap's core.img written back, byte for byte,
    /// where the dump has them.
    fn tinyhat_boot_areas(&mut self, th: &Value) -> Option<Cmd> {
        // autorewritten
        let areas = th.get("boot_areas").filter(|a| !a.is_null())?;
        let disk = areas.get_str("disk").unwrap_or_default();
        let Some(target) = self.names.mapping.target_of(disk) else {
            self.problems.push(format!(
                "Tiny Hat: {disk}, the disk with Tiny Hat's partitions, isn't mapped to a target"
            ));
            return None;
        };
        let target = format!("/dev/{target}");
        let exe = std::env::current_exe()
            .map_or_else(|_| "bko-holt".into(), |p| p.to_string_lossy().into_owned());
        let why = format!(
            "{disk} -> {target}: the MBR's boot code (its first 440 bytes: GRUB's boot.img) and the gap after it to the first partition (GRUB's core.img), byte for byte, each checked against its SHA-256; the disk id and the table (bytes 440-511) stay the partition stage's"
        );
        let [exe, layout, disk, target] =
            [&exe, &self.opts.layout, disk, &target].map(super::shell_quote);
        let script = format!("{exe} boot-areas {layout} {disk} {target}");
        Some(Cmd::new(&["sh", "-c", &script]).why(why))
    }
}

#[cfg(test)]
mod tests {
    use super::{GRUB_IA32, LOG_IN_DATA, MARKER, SHIM_X64, esp_loader, no_reserve, of, part};
    use crate::bytes::{base64, sha256_hex};
    use crate::json::Value;
    use crate::load::commands::{Built, Cmd, build};
    use crate::load::layout::Layout;
    use crate::load::snapcore::{boot_area_writes, boot_areas_main, mbr_first_start};
    use crate::load::target::Mapping;
    use crate::load::{Parsed, Stage, parse_args};
    use crate::testutil::Tree;

    fn json(text: &str) -> Value {
        crate::json::parse(text).unwrap()
    }

    #[test]
    fn reads_the_dump() {
        // autorewritten
        assert!(of(&json(r#"{"boot": {"tinyhat": {}}}"#)).is_some());
        for other in ["{}", "null", r#"{"boot": {}}"#] {
            assert_eq!(of(&json(other)), None, "{other}");
        }
        for value in ["null", "[]", "true", r#""tinyhat""#] {
            let v = json(&format!(r#"{{"boot": {{"tinyhat": {value}}}}}"#));
            assert_eq!(of(&v), None, "{value}");
        }
        // The first partition of a role, whatever a later one has.
        let th = json(
            r#"{"partitions": [7, {"role": "esp"}, {"role": "boot", "n": 1}, {"role": "boot", "n": 2}]}"#,
        );
        assert_eq!(part(&th, "boot").and_then(|p| p.get_u64("n")), Some(1));
        assert_eq!(part(&th, "data"), None);
        assert_eq!(part(&json(r#"{"partitions": {}}"#), "esp"), None);
    }

    #[test]
    fn only_i686_has_grubs_32_bit_loader() {
        assert_eq!(esp_loader(Some("i686")), GRUB_IA32);
        for arch in [None, Some("x86_64"), Some(""), Some("I686"), Some("i686 ")] {
            assert_eq!(esp_loader(arch), SHIM_X64, "{arch:?}");
        }
    }

    // ---- the plan, of tinyhat64's dump (tests/corpus/tinyhat64)

    /// The dump with CHANGES made: (a path under boot.tinyhat, or from
    /// `storage` on; the JSON to put there).  The MBR's code and the gap are
    /// short ones that fit their hashes: the corpus has the code left out,
    /// and its gap takes long to hash in every plan.
    fn dump(changes: &[(&str, &str)]) -> Value {
        // autorewritten
        let mut v = json(include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/corpus/tinyhat64/src.json"
        )));
        let (code, gap) = (area(&[0xeb; 440]), area(&[0x52; 1024]));
        let own = [
            ("boot_areas.mbr_code_b64", code.0.as_str()),
            ("boot_areas.mbr_code_sha256", &code.1),
            ("boot_areas.gap.image_b64", &gap.0),
            ("boot_areas.gap.sha256", &gap.1),
        ];
        for (path, value) in own.iter().chain(changes) {
            let mut steps: Vec<&str> = path.split('.').collect();
            if steps[0] != "storage" {
                steps.splice(0..0, ["boot", "tinyhat"]);
            }
            let key = steps.pop().unwrap();
            v.at_mut(&steps).expect(path).put(key, json(value));
        }
        v
    }

    /// The JSON strings of BYTES' base64 and SHA-256.
    fn area(bytes: &[u8]) -> (String, String) {
        let quoted = |s: String| format!("\"{s}\"");
        (quoted(base64(bytes)), quoted(sha256_hex(bytes)))
    }

    /// V planned with ARGS, its disks mapped as in MAPPING.
    fn plan_onto(v: Value, args: &[&str], mapping: &Mapping) -> Built {
        let args: Vec<String> = args.iter().map(ToString::to_string).collect();
        let Ok(Parsed::Run(opts)) = parse_args(&args) else {
            panic!("{args:?}");
        };
        build(&Layout::from_json(v).unwrap(), &opts, mapping)
    }

    /// V planned onto vdb.
    fn plan(v: Value) -> Built {
        plan_onto(v, &["/l.json"], &onto_vdb())
    }

    fn onto_vdb() -> Mapping {
        Mapping {
            pairs: vec![("vda".into(), "vdb".into())],
            ..Mapping::default()
        }
    }

    /// LINES' Tiny Hat ones are as many as WANT, each with WANT's text in it,
    /// in that order.
    #[track_caller]
    fn says(lines: &[String], want: &[&str]) {
        let ours: Vec<&String> = lines
            .iter()
            .filter(|l| l.starts_with("Tiny Hat") || l.starts_with("the dump refused"))
            .collect();
        assert!(
            ours.len() == want.len() && ours.iter().zip(want).all(|(l, w)| l.contains(w)),
            "want {want:#?}\ngot {ours:#?}"
        );
    }

    /// The mount commands of the three partitions, in a line each.
    fn mounts(b: &Built) -> Vec<String> {
        // autorewritten
        b.stage(Stage::Mount)
            .iter()
            .filter(|c| {
                c.why
                    .as_deref()
                    .is_some_and(|w| w.contains("in the backup's tree"))
            })
            .map(|c| c.argv.join(" "))
            .collect()
    }

    /// The boot stage's step whose why has TEXT in it, and its place.
    fn boot_step<'a>(b: &'a Built, text: &str) -> Option<(usize, &'a Cmd)> {
        b.stage(Stage::Boot)
            .iter()
            .enumerate()
            .find(|(_, c)| c.why.as_deref().is_some_and(|w| w.contains(text)))
    }

    const DETACH: &str = "with the source's disk detached";
    const SECURE_BOOT: &str = "under Secure Boot a new machine needs";
    const AS_THEY_WERE: &str = "are restored as they were";

    /// The untouched dump: no problem, the notes in their order, and the
    /// boot stage's steps in theirs.
    #[test]
    fn plans_the_64_bit_image() {
        // autorewritten
        let b = plan(dump(&[]));
        says(&b.problems, &[]);
        says(&b.notes, &[DETACH, SECURE_BOOT, AS_THEY_WERE]);
        let steps = [
            MARKER,
            "the restored atimes",
            AS_THEY_WERE,
            "the restored TINYHAT has the kernel",
            "vda -> /dev/vdb: the MBR's boot code",
            "this restore's log",
        ]
        .map(|why| boot_step(&b, why).expect(why));
        assert!(steps.is_sorted_by(|a, b| a.0 < b.0), "{steps:?}");
        let (_, check) = steps[3];
        assert!(check.warns);
        assert!(check.argv[2].contains("size=682459136; sha=46d84773b73a50c84688c925e226a1f515ced51050b9f3b7a05d133b9eb85e80; root=root-1795643898;"));
        assert!(check.argv[2].contains(SHIM_X64.path));
        let (_, areas) = steps[4];
        assert!(
            areas.argv[2].ends_with(" boot-areas /l.json vda /dev/vdb"),
            "{areas:?}"
        );
        let (_, log) = steps[5];
        let data = "/mnt/bko-target/persist";
        assert!(
            log.argv
                .ends_with(&[data.into(), format!("{data}/{LOG_IN_DATA}")]),
            "{log:?}"
        );
        assert_eq!(
            no_reserve("/a b").argv,
            ["xfs_io", "-x", "-c", "resblks 0", "/a b"]
        );
    }

    /// Everything wrong at once: each problem and note, in the order they
    /// are told.
    #[test]
    fn problems_and_notes_in_their_order() {
        // autorewritten
        let v = dump(&[
            ("refusals", r#"["one", 2, "two"]"#),
            ("boot.arch_cfg.arch", r#""riscv64""#),
            ("partitions.0.size_bytes", "5"),
            ("partitions.0.start_bytes", "6"),
            ("partitions.1.role", r#""gone""#),
            ("boot_areas.mbr_code_b64", r#""!""#),
            ("boot_areas.gap.sha256", "null"),
            ("boot.squashfs.sha256", "null"),
        ]);
        let mapping = Mapping {
            bigger: vec!["vda".into()],
            ..onto_vdb()
        };
        let b = plan_onto(
            v,
            &["/l.json", "--new-uuids", "--removable", "--no-nvram"],
            &mapping,
        );
        says(
            &b.problems,
            &[
                "the dump refused this system: one",
                "the dump refused this system: two",
                "Tiny Hat with --new-uuids isn't restored",
                "tinyhat_arch=riscv64: load restores the x86_64 image",
                "the ESP (p1) (vda1) would be 16777216 bytes instead of the image's 5: only THDATA",
                "the ESP (p1) (vda1) would start at byte 1048576 instead of the image's 6",
                "the dump has no TINYHAT (p2)",
                "the MBR's boot code in the dump isn't base64",
                "the gap's core.img in the dump isn't what its SHA-256 says",
            ],
        );
        says(
            &b.notes,
            &[
                "the target is bigger than vda; Tiny Hat itself grows THDATA (p3)",
                "the ESP's EFI/BOOT/BOOTX64.EFI is the removable path UEFI boots",
                DETACH,
                SECURE_BOOT,
                AS_THEY_WERE,
                "the dump has no size or SHA-256 of tinyhat/root.sfs",
            ],
        );
        // THDATA fitted to the bigger disk: nothing left for Tiny Hat to grow.
        let b = plan_onto(dump(&[]), &["/l.json", "--fit-largest", "10"], &mapping);
        says(&b.notes, &[DETACH, SECURE_BOOT, AS_THEY_WERE]);
    }

    /// The 32-bit image is restored from an offline dump only, and boots by
    /// BIOS only.
    #[test]
    fn the_32_bit_image_only_offline() {
        // autorewritten
        let i686 = ("boot.arch_cfg.arch", r#""i686""#);
        let offline = ("live", "false");
        let b = plan_onto(
            dump(&[i686, offline]),
            &["/l.json", "--no-nvram"],
            &onto_vdb(),
        );
        says(&b.problems, &[]);
        says(
            &b.notes,
            &[
                "the ESP's EFI/BOOT/BOOTIA32.EFI is restored as a file",
                DETACH,
                "boots by BIOS only",
                AS_THEY_WERE,
            ],
        );
        let (_, check) = boot_step(&b, GRUB_IA32.what).unwrap();
        assert!(check.argv[2].contains(GRUB_IA32.path));
        // One that doesn't say it was offline was made live.
        for live in ["true", "null"] {
            let b = plan(dump(&[i686, ("live", live)]));
            says(&b.problems, &["this dump says it was made live"]);
        }
        let b = plan(dump(&[i686, offline, ("boot_areas", "null")]));
        says(&b.problems, &["the restored disk wouldn't boot"]);
        says(&b.notes, &[DETACH, AS_THEY_WERE]);
        for (arch, shown) in [("null", "(nothing):"), (r#""""#, ":")] {
            let b = plan(dump(&[("boot.arch_cfg.arch", arch), offline]));
            says(
                &b.problems,
                &[&format!("arch.cfg says tinyhat_arch={shown}")],
            );
        }
    }

    /// p1 and p2 stay as the image has them; THDATA may differ.
    #[test]
    fn only_thdata_may_change() {
        // autorewritten
        let b = plan(dump(&[
            // What the dump doesn't say isn't compared.
            ("partitions.0.size_bytes", "null"),
            ("partitions.0.start_bytes", "-1"),
            ("partitions.1.size_bytes", "9"),
            ("partitions.2.size_bytes", "9"),
            ("partitions.2.start_bytes", "9"),
        ]));
        says(
            &b.problems,
            &["TINYHAT (p2) (vda2) would be 750780416 bytes instead of the image's 9"],
        );
        // A size the layout lacks is a problem, a start isn't.
        let b = plan(dump(&[("partitions.1.device", r#""vdx9""#)]));
        says(
            &b.problems,
            &[
                "TINYHAT (p2) is vdx9, which isn't restored",
                "TINYHAT (p2) (vdx9) would be of no size the layout says bytes instead of the image's 750780416",
            ],
        );
    }

    /// The boot areas: what `boot-areas` would refuse is a problem of the
    /// plan's, one for each area.
    #[test]
    fn boot_area_problems() {
        // autorewritten
        let (long, long_sha) = area(&[1; 441]);
        let (odd, odd_sha) = area(&[1; 700]);
        let first = "the first partition of vda started at sector";
        for (changes, want) in [
            (
                &[("boot_areas.first_partition_lba", "4096")][..],
                &[&*format!(
                    "{first} 4096 and would start at 2048, not at 2048"
                )][..],
            ),
            (
                &[("boot_areas.first_partition_lba", "null")],
                &[&format!("{first} ? and")],
            ),
            // The lowest partition of the table, not the first listed.
            (
                &[("storage.disks.0.partitions.2.start_lba", "64")],
                &[&format!("{first} 2048 and would start at 64,")],
            ),
            // The table is checked before the areas, and alone.
            (
                &[
                    ("boot_areas.first_partition_lba", "1"),
                    ("boot_areas.gap.image_b64", r#""!""#),
                ],
                &[&format!("{first} 1 and")],
            ),
            (
                &[
                    ("boot_areas.mbr_code_b64", &long),
                    ("boot_areas.mbr_code_sha256", &long_sha),
                ],
                &["the MBR's boot code in the dump is over 440 bytes"],
            ),
            (
                &[
                    ("boot_areas.gap.image_b64", &odd),
                    ("boot_areas.gap.sha256", &odd_sha),
                ],
                &["the gap's core.img in the dump doesn't start at sector 1 in whole sectors"],
            ),
            (
                &[("boot_areas.gap.image_b64", r#""!""#)],
                &["the gap's core.img in the dump isn't base64"],
            ),
            (
                &[("boot_areas.mbr_code_sha256", r#""00""#)],
                &["the MBR's boot code in the dump isn't what its SHA-256 says"],
            ),
            (
                &[
                    ("boot_areas.mbr_code_b64", "null"),
                    ("boot_areas.gap", "null"),
                ],
                &[],
            ),
            (
                &[("boot_areas", "7")],
                &[
                    "the first partition of  started at sector ? and would start at ?, not at 2048",
                    "Tiny Hat: , the disk with Tiny Hat's partitions, isn't mapped",
                ],
            ),
        ] {
            says(&plan(dump(changes)).problems, want);
        }
    }

    /// No boot areas: said in a note, unless load/bootarea.rs tells of the
    /// error; and no step writes them.
    #[test]
    fn without_boot_areas() {
        // autorewritten
        let none = ("boot_areas", "null");
        let b = plan(dump(&[none]));
        says(&b.problems, &[]);
        says(
            &b.notes,
            &[
                "the restored disk boots by UEFI only",
                DETACH,
                SECURE_BOOT,
                AS_THEY_WERE,
            ],
        );
        assert!(boot_step(&b, "the MBR's boot code").is_none());
        let b = plan(dump(&[none, ("boot_areas_error", "null")]));
        says(&b.notes, &[DETACH, SECURE_BOOT, AS_THEY_WERE]);
    }

    /// The disk with the partitions mapped nowhere: no step for its boot
    /// areas, and the ones after it are there.
    #[test]
    fn an_unmapped_disk() {
        // autorewritten
        let b = plan_onto(dump(&[]), &["/l.json"], &Mapping::default());
        says(
            &b.problems,
            &[
                "the ESP (p1) is vda1, which isn't restored",
                "TINYHAT (p2) is vda2, which isn't restored",
                "THDATA (p3) is vda3, which isn't restored",
                "vda, the disk with Tiny Hat's partitions, isn't mapped to a target",
            ],
        );
        assert!(boot_step(&b, "the MBR's boot code").is_none());
        assert!(boot_step(&b, "this restore's log").is_some());
    }

    /// What the dump has of the squashfs is checked, what it lacks is noted;
    /// the names in the scripts are quoted.
    #[test]
    fn checks_what_the_dump_has() {
        // autorewritten
        for (key, value, script, noted) in [
            ("size_bytes", "0", "size=0; sha=46d8", false),
            ("size_bytes", "null", "size=''; sha=46d8", true),
            ("sha256", r#""""#, "size=682459136; sha='';", true),
        ] {
            let b = plan(dump(&[(&format!("boot.squashfs.{key}"), value)]));
            let (_, check) = boot_step(&b, "the restored TINYHAT has").unwrap();
            assert!(check.argv[2].contains(script), "{script}: {check:?}");
            let has_note = b
                .notes
                .iter()
                .any(|n| n.contains("is checked for being there only"));
            assert_eq!(has_note, noted, "{key} {value}");
        }
        let v = dump(&[("data.current_root", "null")]);
        let b = plan_onto(v, &["/a b's.json"], &onto_vdb());
        let (_, check) = boot_step(&b, "the restored TINYHAT has").unwrap();
        assert!(check.argv[2].contains("; root='';"), "{check:?}");
        let (_, areas) = boot_step(&b, "the MBR's boot code").unwrap();
        assert!(
            areas.argv[2].ends_with(r" boot-areas '/a b'\''s.json' vda /dev/vdb"),
            "{areas:?}"
        );
    }

    const ESP: &str = "/dev/vdb1 /mnt/bko-target/run/tinyhat/esp";
    const BOOT: &str = "/dev/vdb2 /mnt/bko-target/run/tinyhat/boot";
    const DATA: &str = "/dev/vdb3 /mnt/bko-target/persist";

    /// The options go by the file system, not by the partition's role; a
    /// partition the dump tells too little of is a problem, and the others
    /// are mounted.
    #[test]
    fn mounts_the_partitions() {
        // autorewritten
        let b = plan(dump(&[
            ("partitions.1.fstype", r#""ext4""#),
            ("partitions.2.fstype", r#""vfat""#),
        ]));
        let owners = "uid=1000,gid=1000,fmask=0022,dmask=0022";
        assert_eq!(
            mounts(&b),
            [
                format!("mount -t vfat -o {owners},tz=UTC {DATA}"),
                format!("mount -t ext4 -o defaults {BOOT}"),
                format!("mount -t vfat -o {owners},tz=UTC {ESP}"),
            ]
        );
        let b = plan(dump(&[
            ("partitions.0.device", "null"),
            ("partitions.1.fstype", r#""""#),
        ]));
        assert_eq!(mounts(&b), [format!("mount -t xfs -o nouuid {DATA}")]);
        says(
            &b.problems,
            &[
                "the dump doesn't say which device or filesystem the ESP (p1) is",
                "the dump doesn't say which device or filesystem TINYHAT (p2) is",
                "the ESP (p1) () would be of no size",
            ],
        );
        // An empty name is a name, of no device.
        let b = plan(dump(&[("partitions.0.device", r#""""#)]));
        says(
            &b.problems,
            &[
                "the ESP (p1) is , which isn't restored",
                "the ESP (p1) () would be of no size",
            ],
        );
    }

    /// The ESP keeps the owner and mode options of the mount the backup read
    /// it through: the first source of that path, the first mount there.
    /// (The plan adds the clock's option, tz=UTC, in the place of `defaults`
    /// or after the others.)
    #[test]
    fn esp_owner_options() {
        // autorewritten
        let source = r#"{"path": "/run/tinyhat/esp", "from": "/media/x"}"#;
        let mount = r#"{"target": "/media/x", "options": "rw,uid=5"}"#;
        let bare = r#"{"target": "/media/x", "options": "rw", "super_options": "ro"}"#;
        // Only exact repeats go; one with a space or a capital isn't taken.
        let many = r#"{"target": "/media/x", "options": "rw,umask=7,uid=0, gid=1",
            "super_options": "GID=2,uid=1000,uid=0,fmask=1,dmask=2,gid=3"}"#;
        let no_from = r#"{"path": "/run/tinyhat/esp", "from": null}"#;
        let elsewhere = r#"{"target": "/media/y", "options": "uid=6"}"#;
        for (sources, all_mounts, want) in [
            (source, &*format!("{elsewhere}, {mount}"), "uid=5,tz=UTC"),
            (
                source,
                many,
                "umask=7,uid=0,uid=1000,fmask=1,dmask=2,gid=3,tz=UTC",
            ),
            (source, bare, "tz=UTC"),
            (source, elsewhere, "tz=UTC"),
            (source, &format!("{bare}, {mount}"), "tz=UTC"),
            (&format!("{no_from}, {source}"), mount, "tz=UTC"),
        ] {
            let b = plan(dump(&[
                ("storage.backup_sources", &format!("[{sources}]")),
                ("storage.mounts", &format!("[{all_mounts}]")),
            ]));
            assert!(
                mounts(&b).contains(&format!("mount -t vfat -o {want} {ESP}")),
                "{want}: {:?}",
                mounts(&b)
            );
        }
    }

    // ---- the boot areas written back (load/snapcore.rs)

    /// boot.tinyhat's boot areas as the dump of tinyhat64 has them: the
    /// MBR's 440 bytes, and the gap's sectors 1 to 438 (GRUB's core.img).
    fn layout(code: &[u8], gap: &[u8], first: u64) -> Value {
        // autorewritten
        let ((code, code_sha), (image, sha)) = (area(code), area(gap));
        json(&format!(
            r#"{{"boot": {{"tinyhat": {{"disk": "vda", "boot_areas": {{
                "disk": "vda", "first_partition_lba": {first},
                "mbr_code_b64": {code}, "mbr_code_sha256": {code_sha},
                "gap": {{"first_sector": 1, "sectors": {n}, "last_sector": {n}, "bytes": {bytes},
                         "sha256": {sha}, "image_b64": {image}}}}}}}}}}}"#,
            n = gap.len() / 512,
            bytes = gap.len(),
        ))
    }

    const CODE: [u8; 440] = [0xeb; 440];
    static GAP: [u8; 438 * 512] = [0x52; 438 * 512];

    /// An MBR whose partitions start at STARTS, with the code and id
    /// bytes 0-445 all 0x77 (what boot-areas must leave as they are past
    /// byte 440).
    fn mbr(starts: &[u32]) -> Vec<u8> {
        // autorewritten
        let mut m = vec![0x77u8; 512];
        m[446..].fill(0);
        for (i, start) in starts.iter().enumerate() {
            let entry = &mut m[446 + 16 * i..][..16];
            entry[4] = if i == 0 { 0xef } else { 0x83 };
            entry[8..12].copy_from_slice(&start.to_le_bytes());
            entry[12..16].copy_from_slice(&256u32.to_le_bytes());
        }
        m[510..].copy_from_slice(&[0x55, 0xaa]);
        m
    }

    /// `boot-areas` of LAYOUT onto a file with DISK's bytes: its exit code,
    /// and the file after it.
    fn boot_areas(layout: &Value, disk: &[u8]) -> (u8, Vec<u8>) {
        let t = Tree::new("tinyhat-areas");
        t.file("/layout.json", layout.compact()).file("/disk", disk);
        let path = |p: &str| t.p(p).to_string_lossy().into_owned();
        let code = boot_areas_main(&[path("/layout.json"), "vda".into(), path("/disk")]);
        (code, std::fs::read(t.p("/disk")).unwrap())
    }

    /// The MBR's code at 0, and the gap at sector 1 padded with zeros to the
    /// first partition (sector 2048); bytes 440-511 never.
    #[test]
    fn writes_the_mbr_code_and_the_gap() {
        // autorewritten
        let v = layout(&CODE, &GAP, 2048);
        let writes = boot_area_writes(&v, "vda").unwrap();
        let places: Vec<_> = writes.iter().map(|(at, b, _)| (*at, b.len())).collect();
        assert_eq!(places, [(0, 440), (512, 2047 * 512)]);
        assert!(writes[1].1[GAP.len()..].iter().all(|&b| b == 0));
        // On a file standing in for the target: its table (p1 at 2048) is
        // left as it is, and an old core.img's tail past the new one is
        // zeroed, as the source's sectors 439-2047 are.
        let table = mbr(&[2048, 34816, 35072]);
        let mut disk = vec![0x99u8; 3 << 20];
        disk[..512].copy_from_slice(&table);
        let (exit, after) = boot_areas(&v, &disk);
        assert_eq!(exit, 0);
        let gap_end = 512 + GAP.len();
        assert_eq!(after[..440], CODE);
        assert_eq!(after[440..512], table[440..]);
        assert_eq!(after[512..gap_end], GAP);
        assert!(after[gap_end..2048 * 512].iter().all(|&b| b == 0));
        assert!(after[2048 * 512..].iter().all(|&b| b == 0x99));
        assert_eq!(after.len(), disk.len());
    }

    /// p1 not at 2048 (in the dump, or on the target's own table), a gap
    /// that would reach it, a gap whose bytes aren't its hash's, or another
    /// disk's: nothing is written.
    #[test]
    fn refuses_a_gap_that_isnt_tiny_hats() {
        // autorewritten
        let good = layout(&CODE, &GAP, 2048);
        let bad_hash = json(&good.compact().replace(&sha256_hex(&GAP), &"0".repeat(64)));
        for (v, disk, want) in [
            (
                &layout(&CODE, &GAP, 4096),
                "vda",
                "started at sector 4096, not at 2048",
            ),
            (
                &layout(&CODE, &vec![0x52; 2048 * 512], 2048),
                "vda",
                "would reach the first partition at sector 2048",
            ),
            (
                &bad_hash,
                "vda",
                "the gap's core.img: its bytes aren't the dump's",
            ),
            (&good, "vdb", "vda's, not vdb's"),
        ] {
            let e = boot_area_writes(v, disk).unwrap_err();
            assert!(e.contains(want), "{want}: {e}");
        }
        // The target's table says p1 is at 1024: refused before any write.
        let mut disk = vec![0x99u8; 2 << 20];
        disk[..512].copy_from_slice(&mbr(&[1024, 34816]));
        assert!(boot_areas(&good, &disk) == (1, disk));
        // The reader of the table.
        assert_eq!(mbr_first_start(&mbr(&[34816, 2048])), Ok(2048));
        for (table, want) in [(mbr(&[]), "no partition"), (vec![0; 512], "55AA")] {
            let e = mbr_first_start(&table).unwrap_err();
            assert!(e.contains(want), "{want}: {e}");
        }
    }

    /// The check script, run on trees like tinyhat64's.
    #[cfg(target_os = "linux")]
    mod check {
        use super::super::{EspLoader, GRUB_IA32, SHIM_X64, check_script};
        use crate::bytes::sha256_hex;
        use crate::testutil::Tree;

        const KERNEL: &str = "/run/tinyhat/boot/boot/vmlinuz";
        const INITRAMFS: &str = "/run/tinyhat/boot/boot/initramfs.img";
        const GRUB_CFG: &str = "/run/tinyhat/boot/boot/grub/grub.cfg";
        const SFS: &str = "/run/tinyhat/boot/tinyhat/root.sfs";
        const SHIM: &str = "/run/tinyhat/esp/EFI/BOOT/BOOTX64.EFI";
        const IA32: &str = "/run/tinyhat/esp/EFI/BOOT/BOOTIA32.EFI";
        const ROOT: &str = "root-1795643898";
        const SFS_BYTES: &[u8] = b"hsqs and the rest";
        /// What the script says of an ESP without shim.
        const NO_SHIM: &str =
            "the ESP has no EFI/BOOT/BOOTX64.EFI (shim at the removable path, which UEFI boots)";

        /// A restored tree, in a directory whose name the script must quote.
        fn tree() -> Tree {
            let t = Tree::new("tinyhat-check it's $HOME");
            t.file(KERNEL, "k")
                .file(INITRAMFS, "i")
                .file(GRUB_CFG, "g")
                .file(SFS, SFS_BYTES)
                .file(SHIM, "MZ")
                .dir(&format!("/persist/{ROOT}/upper"));
            t
        }

        fn remove(t: &Tree, path: &str) {
            std::fs::remove_file(t.p(path)).unwrap();
        }

        /// SCRIPT's stdout where it passes, else its stderr; the other is
        /// empty.
        fn run(script: &str) -> Result<String, String> {
            // autorewritten
            let o = std::process::Command::new("sh")
                .args(["-c", script])
                .output()
                .unwrap();
            let [out, err] = [o.stdout, o.stderr].map(|b| String::from_utf8(b).unwrap());
            let (said, other) = if o.status.success() {
                (Ok(out), err)
            } else {
                (Err(err), out)
            };
            assert_eq!(other, "", "{said:?}");
            said
        }

        fn check(
            t: &Tree,
            size: &str,
            sha: &str,
            root: &str,
            loader: EspLoader,
        ) -> Result<String, String> {
            let target = t.root().to_string_lossy();
            run(&check_script(&target, size, sha, root, loader))
        }

        /// What the script says of MISMATCHES.
        fn fails(mismatches: &[&str]) -> Result<String, String> {
            Err(format!(
                "tinyhat: {}\ntinyhat: {} mismatches in the restored TINYHAT, ESP and THDATA\n",
                mismatches.join("\ntinyhat: "),
                mismatches.len()
            ))
        }

        #[test]
        fn passes_a_restored_tree() {
            // autorewritten
            let (t, sha) = (tree(), sha256_hex(SFS_BYTES));
            let has = "tinyhat: TINYHAT has the kernel, the initramfs, GRUB's configuration and tinyhat/root.sfs";
            assert_eq!(
                check(&t, "17", &sha, ROOT, SHIM_X64),
                Ok(format!(
                    "{has} (17 bytes); the ESP has EFI/BOOT/BOOTX64.EFI; THDATA has {ROOT}\n"
                ))
            );
            // Unchecked figures: the files only.
            assert_eq!(
                check(&t, "", "", "", SHIM_X64),
                Ok(format!("{has}; the ESP has EFI/BOOT/BOOTX64.EFI\n"))
            );
            // The upper itself may be a link to a directory.
            t.dir("/persist/root-2")
                .symlink("/persist/root-2/upper", "../state")
                .dir("/persist/state");
            assert!(check(&t, "", "", "root-2", SHIM_X64).is_ok());
        }

        /// Every mismatch at once, in the script's order; then one by one.
        #[test]
        fn says_every_mismatch() {
            // autorewritten
            let no_upper = "THDATA has no root-1/upper, the overlay upper of this squashfs";
            let sha = sha256_hex(SFS_BYTES);
            let t = tree();
            for f in [KERNEL, INITRAMFS, GRUB_CFG, SHIM] {
                remove(&t, f);
            }
            let changed = format!(
                "tinyhat/root.sfs's SHA-256 is {sha}, not the dump's {}",
                "0".repeat(64)
            );
            assert_eq!(
                check(&t, "5", &"0".repeat(64), "root-1", SHIM_X64),
                fails(&[
                    "TINYHAT has no boot/vmlinuz",
                    "TINYHAT has no boot/initramfs.img",
                    "TINYHAT has no boot/grub/grub.cfg",
                    "tinyhat/root.sfs is 17 bytes, not the dump's 5",
                    &changed,
                    NO_SHIM,
                    no_upper,
                ])
            );
            // The size and the SHA-256, each without the other.
            let t = tree();
            assert_eq!(
                check(&t, "5", "", "", SHIM_X64),
                fails(&["tinyhat/root.sfs is 17 bytes, not the dump's 5"])
            );
            assert_eq!(
                check(&t, "", &"0".repeat(64), "", SHIM_X64),
                fails(&[&changed])
            );
            // The root's directory without its upper.
            t.dir("/persist/root-1");
            assert_eq!(
                check(&t, "17", &sha, "root-1", SHIM_X64),
                fails(&[no_upper])
            );
            remove(&t, SFS);
            assert_eq!(
                check(&t, "17", &sha, ROOT, SHIM_X64),
                fails(&["TINYHAT has no tinyhat/root.sfs"])
            );
            // A squashfs of the right size with one byte changed; a missing
            // initramfs beside a kernel that is there.
            let t = tree();
            let bytes = b"hsqs and the resT";
            t.file(SFS, bytes);
            remove(&t, INITRAMFS);
            let changed = format!(
                "tinyhat/root.sfs's SHA-256 is {}, not the dump's {sha}",
                sha256_hex(bytes)
            );
            assert_eq!(
                check(&t, "17", &sha, "", SHIM_X64),
                fails(&["TINYHAT has no boot/initramfs.img", &changed])
            );
        }

        #[test]
        fn fails_on_no_target() {
            let script = check_script("/no/such/target", "", "", "", SHIM_X64);
            assert_eq!(run(&script), Err(String::new()));
        }

        /// A link where a file or the root's directory should be is a
        /// mismatch, though what it leads to is right.
        #[test]
        fn follows_no_link() {
            // autorewritten
            for (path, want) in [
                (KERNEL, "TINYHAT has no boot/vmlinuz"),
                (SFS, "TINYHAT has no tinyhat/root.sfs"),
                (SHIM, NO_SHIM),
            ] {
                let t = tree();
                let moved = format!("{path}.moved");
                std::fs::rename(t.p(path), t.p(&moved)).unwrap();
                t.symlink(path, moved.rsplit('/').next().unwrap());
                assert_eq!(check(&t, "", "", ROOT, SHIM_X64), fails(&[want]));
            }
            let t = tree();
            t.symlink("/persist/root-1", ROOT);
            assert_eq!(
                check(&t, "", "", "root-1", SHIM_X64),
                fails(&["THDATA has no root-1/upper, the overlay upper of this squashfs"])
            );
        }

        /// The 32-bit image's ESP has GRUB's BOOTIA32.EFI and no BOOTX64.EFI:
        /// checked for that, and the check for shim fails on it.
        #[test]
        fn looks_for_bootia32_on_i686() {
            // autorewritten
            let t = tree();
            remove(&t, SHIM);
            t.file(IA32, "MZ");
            let out = check(&t, "", "", ROOT, GRUB_IA32).unwrap();
            assert!(
                out.contains("the ESP has EFI/BOOT/BOOTIA32.EFI") && !out.contains("BOOTX64"),
                "{out}"
            );
            assert_eq!(check(&t, "", "", "", SHIM_X64), fails(&[NO_SHIM]));
            remove(&t, IA32);
            assert_eq!(
                check(&t, "", "", "", GRUB_IA32),
                fails(&[
                    "the ESP has no EFI/BOOT/BOOTIA32.EFI (GRUB's 32-bit UEFI loader; the image boots by BIOS)"
                ])
            );
        }
    }
}
