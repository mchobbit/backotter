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

fn s(v: &Value, k: &str) -> Option<String> {
    v.get(k).and_then(Value::as_str).map(str::to_string)
}

fn strs(v: Option<&Value>) -> Vec<String> {
    v.and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_string)
        .collect()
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

/// The ownership and mode options of a vfat mount (`uid=` and the rest):
/// what a vfat shows as its files' owners and modes, so what the backup
/// recorded of them when it read the ESP through that mount.
const FAT_OWNER_OPTIONS: [&str; 5] = ["uid=", "gid=", "fmask=", "dmask=", "umask="];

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
    if arch == Some("i686") {
        GRUB_IA32
    } else {
        SHIM_X64
    }
}

/// boot.tinyhat's arch.cfg architecture.
fn arch_of(th: &Value) -> Option<&str> {
    th.at(&["boot", "arch_cfg", "arch"]).and_then(Value::as_str)
}

/// The check of a restored tree at T, as a shell script: TINYHAT has the
/// kernel, the initramfs, GRUB's configuration and the squashfs, the
/// squashfs of SIZE bytes with SHA (the dump's: empty to skip); the ESP has
/// LOADER (`esp_loader`); THDATA has ROOT's upper (the overlay upper of
/// this squashfs; empty to skip).  Nothing is followed through a link: a
/// link where a file should be is a mismatch.
pub fn check_script(t: &str, size: &str, sha: &str, root: &str, loader: EspLoader) -> String {
    let q = super::shell_quote;
    format!(
        r#"t=$(readlink -f {t}) || exit 1; size={size}; sha={sha}; root={root}; errs=; nbad=0
err() {{ errs="${{errs}}tinyhat: $*
"; nbad=$((nbad + 1)); }}
b=$t{boot}; e=$t{esp}; d=$t{data}
file() {{ [ ! -L "$1" ] && [ -f "$1" ]; }}
for f in {kernel} {initramfs} {grub_cfg}; do file "$b/$f" || err "TINYHAT has no $f"; done
s=$b/{sfs}
if file "$s"; then
  z=$(stat -c %s "$s"); [ -z "$size" ] || [ "$z" = "$size" ] || err "{sfs} is $z bytes, not the dump's $size"
  if [ -n "$sha" ]; then h=$(sha256sum < "$s" | cut -d' ' -f1); [ "$h" = "$sha" ] || err "{sfs}'s SHA-256 is $h, not the dump's $sha"; fi
else
  err "TINYHAT has no {sfs}"
fi
file "$e/{loader}" || err "the ESP has no {loader} ({loader_what})"
[ -z "$root" ] || {{ [ ! -L "$d/$root" ] && [ -d "$d/$root/upper" ]; }} || err "THDATA has no $root/upper, the overlay upper of this squashfs"
[ -z "$errs" ] || {{ printf %s "$errs" >&2; echo "tinyhat: $nbad mismatches in the restored TINYHAT, ESP and THDATA" >&2; exit 1; }}
echo "tinyhat: TINYHAT has the kernel, the initramfs, GRUB's configuration and {sfs}${{size:+ ($size bytes)}}; the ESP has {loader}${{root:+; THDATA has $root}}"
"#,
        t = q(t),
        size = q(size),
        sha = q(sha),
        root = q(root),
        boot = BOOT_AT,
        esp = ESP_AT,
        data = DATA_AT,
        kernel = KERNEL,
        initramfs = INITRAMFS,
        grub_cfg = GRUB_CFG,
        sfs = ROOT_SFS,
        loader = loader.path,
        loader_what = loader.what,
    )
}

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
    Cmd::new(&["xfs_io", "-x", "-c", "resblks 0", dir]).why("Tiny Hat: TINYHAT's mount keeps no reserve of free blocks, which a read-write XFS mount takes for its metadata (32 MiB here): TINYHAT has about 25 MiB free once restored, so with it the squashfs wouldn't fit; the reserve is this mount's only, nothing on the disk changes")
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
        let t = self.opts.target.clone();
        let mut out = Vec::new();
        for (role, what, at) in ROLES {
            let Some(p) = part(th, role) else {
                continue; // tinyhat_problems says so
            };
            let (Some(src), Some(ty)) = (s(p, "device"), s(p, "fstype").filter(|x| !x.is_empty()))
            else {
                self.problems.push(format!(
                    "Tiny Hat: the dump doesn't say which device or filesystem {what} is"
                ));
                continue;
            };
            let Some(node) = self.names.dev(&src) else {
                self.problems
                    .push(format!("Tiny Hat: {what} is {src}, which isn't restored"));
                continue;
            };
            let opts = match ty.as_str() {
                "xfs" => "nouuid".to_string(),
                "vfat" => self.tinyhat_esp_options(),
                _ => "defaults".to_string(),
            };
            out.push((
                at.to_string(),
                Cmd::new(&["mount", "-t", &ty, "-o", &opts, &node, &format!("{t}{at}")])
                    .why(format!("Tiny Hat: {what}, at {at} in the backup's tree")),
            ));
        }
        out
    }

    /// The ESP's mount options: the ownership and mode ones of the source's
    /// mount the backup read it from (`storage.backup_sources`' `from`),
    /// else none.
    fn tinyhat_esp_options(&self) -> String {
        let from = self
            .layout
            .arr(&["storage", "backup_sources"])
            .iter()
            .find(|b| b.get("path").and_then(Value::as_str) == Some(ESP_AT))
            .and_then(|b| s(b, "from"));
        let kept: Vec<String> = from
            .and_then(|f| {
                self.layout
                    .arr(&["storage", "mounts"])
                    .iter()
                    .find(|m| s(m, "target").as_deref() == Some(f.as_str()))
                    .cloned()
            })
            .map(|m| {
                format!(
                    "{},{}",
                    s(&m, "options").unwrap_or_default(),
                    s(&m, "super_options").unwrap_or_default()
                )
                .split(',')
                .filter(|o| FAT_OWNER_OPTIONS.iter().any(|k| o.starts_with(k)))
                .map(str::to_string)
                .fold(Vec::<String>::new(), |mut v, o| {
                    if !v.contains(&o) {
                        v.push(o);
                    }
                    v
                })
            })
            .unwrap_or_default();
        if kept.is_empty() {
            "defaults".into()
        } else {
            kept.join(",")
        }
    }

    /// What load doesn't restore on Tiny Hat (plan problems), and what the
    /// plan should say (notes).
    fn tinyhat_problems(&mut self, th: &Value) {
        for r in strs(th.get("refusals")) {
            self.problems
                .push(format!("the dump refused this system: {r}"));
        }
        if self.opts.new_uuids {
            self.problems.push("Tiny Hat with --new-uuids isn't restored: its initramfs looks for the disk id 0x7417a700, and GRUB and the initramfs find TINYHAT and THDATA by label (TINYHAT's UUID is the same on every Tiny Hat disk)".into());
        }
        // The 32-bit image only from an offline dump (`dump --disk` from the
        // 64-bit rescue image): a dump that doesn't say it was offline is
        // taken for a live one.
        let offline = th.get("live").and_then(Value::as_bool) == Some(false);
        let i686 = arch_of(th) == Some("i686");
        match arch_of(th) {
            Some("x86_64") => {}
            Some("i686") if offline => {}
            Some("i686") => self.problems.push("Tiny Hat i686 (the 32-bit image): this dump says it was made live, on the running system: load restores the 32-bit image only from an offline dump (`bko-holt dump --disk` from BackOtter's 64-bit rescue image), as bko-holt, a 64-bit program, can't run on its 32-bit kernel".into()),
            a => self.problems.push(format!(
                "Tiny Hat: arch.cfg says tinyhat_arch={}: load restores the x86_64 image, and the 32-bit (i686) one dumped offline, only",
                a.unwrap_or("(nothing)")
            )),
        }
        // The image's geometry: p1 and p2 as they were, only THDATA may
        // change size (--fit-largest), and p1 where the gap ends.
        for (role, what, _) in ROLES {
            let Some(p) = part(th, role) else {
                self.problems
                    .push(format!("Tiny Hat: the dump has no {what}"));
                continue;
            };
            if role == "data" {
                continue;
            }
            let dev = s(p, "device").unwrap_or_default();
            let dv = self.layout.device(&dev);
            let now = dv.and_then(|v| v.get("size_bytes")).and_then(Value::as_u64);
            if let Some(was) = p.get("size_bytes").and_then(Value::as_u64) {
                if now != Some(was) {
                    self.problems.push(format!(
                        "Tiny Hat: {what} ({dev}) would be {} bytes instead of the image's {was}: only THDATA (p3) may change size (--fit-largest or --fit)",
                        now.map_or_else(|| "of no size the layout says".into(), |n| n.to_string())
                    ));
                }
            }
            let start = dv
                .and_then(|v| v.get("start_bytes"))
                .and_then(Value::as_u64);
            if let (Some(was), Some(now)) = (p.get("start_bytes").and_then(Value::as_u64), start) {
                if was != now {
                    self.problems.push(format!("Tiny Hat: {what} ({dev}) would start at byte {now} instead of the image's {was}"));
                }
            }
        }
        self.tinyhat_area_problems(th, i686);
        let disk = s(th, "disk").unwrap_or_default();
        if self.names.mapping.bigger.contains(&disk) && self.opts.fit_by(&disk).is_none() {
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
        if i686 {
            if th.get("boot_areas").is_some_and(|a| !a.is_null()) {
                self.notes.push("Tiny Hat i686 (the 32-bit image): boots by BIOS only (its kernel has no EFI): what boots it is the MBR's boot code and GRUB's core.img in the gap, which the boot stage writes back; boot the target machine by BIOS (legacy or CSM)".into());
            }
        } else {
            self.notes.push("Tiny Hat: under Secure Boot a new machine needs the image's certificate (TINY_HAT_SECURE_BOOT.cer on the ESP) enrolled in MokManager first: the enrolment is in the machine's NVRAM, not on the disk".into());
        }
    }

    /// The boot areas' problems: what `bko-holt boot-areas` would refuse,
    /// said at plan time.  I686: the 32-bit image, which boots by them only.
    fn tinyhat_area_problems(&mut self, th: &Value, i686: bool) {
        let Some(a) = th.get("boot_areas").filter(|a| !a.is_null()) else {
            // The dump couldn't read them: load/bootarea.rs says it.
            if th.get("boot_areas_error").is_some() {
                return;
            }
            if i686 {
                self.problems.push("Tiny Hat i686 (the 32-bit image): the dump has neither the MBR's boot code nor GRUB's core.img in the gap after it, and the image boots by BIOS only (its kernel has no EFI): the restored disk wouldn't boot".into());
            } else {
                self.notes.push("Tiny Hat: the dump has neither the MBR's boot code nor GRUB's core.img in the gap after it, so the restored disk boots by UEFI only".into());
            }
            return;
        };
        let disk = s(a, "disk").unwrap_or_default();
        // The first partition on the table the partition stage writes.
        let first = self
            .layout
            .disks
            .iter()
            .find(|d| d.name == disk)
            .and_then(|d| d.parts.iter().map(|p| p.start_lba).min());
        let had = a.get("first_partition_lba").and_then(Value::as_u64);
        let p1 = crate::tinyhat::P1_START;
        if had != Some(p1) || first != Some(p1) {
            self.problems.push(format!(
                "Tiny Hat: the first partition of {disk} started at sector {} and would start at {}, not at {p1} as in Tiny Hat's image: the gap after the MBR, where GRUB's core.img is, isn't written over a partition",
                had.map_or_else(|| "?".into(), |x| x.to_string()),
                first.map_or_else(|| "?".into(), |x| x.to_string())
            ));
            return;
        }
        let mut checks = vec![("mbr_code_b64", "mbr_code_sha256", "the MBR's boot code")];
        if a.get("gap").is_some_and(|g| !g.is_null()) {
            checks.push(("gap", "gap", "the gap's core.img"));
        }
        for (b64, sha, what) in checks {
            let (b, h) = if b64 == "gap" {
                (a.at(&["gap", "image_b64"]), a.at(&["gap", "sha256"]))
            } else {
                (a.get(b64), a.get(sha))
            };
            let Some(text) = b.and_then(Value::as_str) else {
                continue;
            };
            let Some(bytes) = crate::bytes::unbase64(text) else {
                self.problems
                    .push(format!("Tiny Hat: {what} in the dump isn't base64"));
                continue;
            };
            if h.and_then(Value::as_str) != Some(crate::bytes::sha256_hex(&bytes).as_str()) {
                self.problems.push(format!("Tiny Hat: {what} in the dump isn't what its SHA-256 says: the dump was changed or cut short, and the bytes aren't written"));
                continue;
            }
            if b64 == "gap" && 512 + bytes.len() as u64 > p1 * 512 {
                self.problems.push(format!(
                    "Tiny Hat: {what} ({} bytes from sector 1) would reach the first partition at sector {p1}",
                    bytes.len()
                ));
            }
            if b64 == "mbr_code_b64" && bytes.len() > 440 {
                self.problems
                    .push("Tiny Hat: the MBR's boot code in the dump is over 440 bytes".into());
            }
        }
    }

    /// The boot stage on Tiny Hat (docs/design/tinyhat.md, "load").
    pub(crate) fn tinyhat_boot(&mut self, th: &Value) -> Vec<Cmd> {
        self.tinyhat_problems(th);
        let t = self.opts.target.clone();
        let mut out = vec![Cmd::note(format!(
            "refuses to start unless {t}/{MARKER} is there: the restored TINYHAT"
        ))];
        out.push(self.atimes_cmd(&t, "if-missing"));
        let what = "Tiny Hat: the ESP, TINYHAT and THDATA are restored as they were; no grub-install, no grub-mkconfig, no initramfs, no chroot (there is no root to chroot into: / is the squashfs under THDATA's upper), and no UEFI entry (the source has none)";
        self.notes.push(what.into());
        out.push(Cmd::note(what));
        let sq = th.at(&["boot", "squashfs"]);
        let size = sq
            .and_then(|q| q.get("size_bytes"))
            .and_then(Value::as_u64)
            .map(|n| n.to_string())
            .unwrap_or_default();
        let sha = sq.and_then(|q| s(q, "sha256")).unwrap_or_default();
        if size.is_empty() || sha.is_empty() {
            self.notes.push(format!("Tiny Hat: the dump has no size or SHA-256 of {ROOT_SFS}, so the restored one is checked for being there only"));
        }
        let root = th
            .at(&["data", "current_root"])
            .and_then(Value::as_str)
            .unwrap_or_default();
        let loader = esp_loader(arch_of(th));
        out.push(Cmd::new(&["sh", "-c", &check_script(&t, &size, &sha, root, loader)]).why(format!("the restored TINYHAT has the kernel, the initramfs, GRUB's configuration and the squashfs the dump read (its size and SHA-256), the ESP has {} ({}), and THDATA the squashfs's own upper", loader.path, loader.what)).warns());
        // The MBR's code and the gap's core.img, byte for byte.
        if let Some(a) = th.get("boot_areas").filter(|a| !a.is_null()) {
            let disk = s(a, "disk").unwrap_or_default();
            match self.names.mapping.target_of(&disk) {
                Some(tgt) => {
                    let exe = std::env::current_exe()
                        .map_or_else(|_| "bko-holt".into(), |p| p.to_string_lossy().into_owned());
                    let q = super::shell_quote;
                    out.push(
                        Cmd::new(&["sh", "-c", &format!("{} boot-areas {} {} {}", q(&exe), q(&self.opts.layout), q(&disk), q(&format!("/dev/{tgt}")))])
                            .why(format!("{disk} -> /dev/{tgt}: the MBR's boot code (its first 440 bytes: GRUB's boot.img) and the gap after it to the first partition (GRUB's core.img), byte for byte, each checked against its SHA-256; the disk id and the table (bytes 440-511) stay the partition stage's")),
                    );
                }
                None => self.problems.push(format!(
                    "Tiny Hat: {disk}, the disk with Tiny Hat's partitions, isn't mapped to a target"
                )),
            }
        }
        out.push(
            log_copy(&format!("{t}{DATA_AT}"), &format!("{t}{DATA_AT}/{LOG_IN_DATA}"))
                .why("this restore's log, on the restored THDATA (the running system's /var/lib/tinyhat/bko-holt)"),
        );
        out.extend(self.boot_tail(&t));
        out
    }
}

#[cfg(test)]
mod tests {
    use crate::json::Value;
    use crate::load::snapcore::{boot_area_writes, boot_areas_main, mbr_first_start};
    use crate::testutil::Tree;

    /// boot.tinyhat's boot areas as the dump of tinyhat64 has them: the
    /// MBR's 440 bytes, and the gap's sectors 1 to 438 (GRUB's core.img).
    fn layout(code: &[u8], gap: &[u8], first: u64) -> Value {
        crate::json::parse(&format!(
            r#"{{"boot": {{"tinyhat": {{"disk": "vda", "boot_areas": {{"disk": "vda", "first_partition_lba": {first}, "mbr_code_b64": "{}", "mbr_code_sha256": "{}", "gap": {{"first_sector": 1, "sectors": {n}, "last_sector": {n}, "bytes": {b}, "sha256": "{}", "image_b64": "{}"}}}}}}}}}}"#,
            crate::bytes::base64(code),
            crate::bytes::sha256_hex(code),
            crate::bytes::sha256_hex(gap),
            crate::bytes::base64(gap),
            n = gap.len() / 512,
            b = gap.len(),
        ))
        .unwrap()
    }

    /// An MBR whose partitions start at STARTS, with the code and id
    /// bytes 0-445 all 0x77 (what boot-areas must leave as they are past
    /// byte 440).
    fn mbr(starts: &[u32]) -> Vec<u8> {
        let mut m = vec![0x77u8; 512];
        m[446..].fill(0);
        for (i, s) in starts.iter().enumerate() {
            let e = &mut m[446 + 16 * i..446 + 16 * (i + 1)];
            e[4] = if i == 0 { 0xef } else { 0x83 };
            e[8..12].copy_from_slice(&s.to_le_bytes());
            e[12..16].copy_from_slice(&256u32.to_le_bytes());
        }
        m[510] = 0x55;
        m[511] = 0xaa;
        m
    }

    /// The MBR's code at 0, and the gap at sector 1 padded with zeros to the
    /// first partition (sector 2048); bytes 440-511 never.
    #[test]
    fn writes_the_mbr_code_and_the_gap() {
        let code = vec![0xebu8; 440];
        let gap = vec![0x52u8; 438 * 512];
        let v = layout(&code, &gap, 2048);
        let w = boot_area_writes(&v, "vda").unwrap();
        assert_eq!(
            w.iter().map(|(o, b, _)| (*o, b.len())).collect::<Vec<_>>(),
            vec![(0, 440), (512, 2047 * 512)]
        );
        assert!(w[1].1[438 * 512..].iter().all(|&b| b == 0));
        // On a file standing in for the target: its table (p1 at 2048) is
        // left as it is, and an old core.img's tail past the new one is
        // zeroed, as the source's sectors 439-2047 are.
        let t = Tree::new("tinyhat-areas");
        let mut disk = vec![0x99u8; 3 << 20];
        disk[..512].copy_from_slice(&mbr(&[2048, 34816, 35072]));
        t.file("/layout.json", v.compact()).file("/disk", &disk);
        let p = |x: &str| t.p(x).to_string_lossy().into_owned();
        assert_eq!(
            boot_areas_main(&[p("/layout.json"), "vda".into(), p("/disk")]),
            0
        );
        let d = std::fs::read(t.p("/disk")).unwrap();
        assert_eq!(d[..440], code[..]);
        assert_eq!(d[440..512], mbr(&[2048, 34816, 35072])[440..]);
        assert_eq!(d[512..512 + gap.len()], gap[..]);
        assert!(d[512 + gap.len()..2048 * 512].iter().all(|&b| b == 0));
        assert!(d[2048 * 512..].iter().all(|&b| b == 0x99));
    }

    /// p1 not at 2048 (in the dump, or on the target's own table), a gap
    /// that would reach it, or a gap whose bytes aren't its hash's: nothing
    /// is written.
    #[test]
    fn refuses_a_gap_that_isnt_tiny_hats() {
        let code = vec![0xebu8; 440];
        let gap = vec![0x52u8; 438 * 512];
        let e = boot_area_writes(&layout(&code, &gap, 4096), "vda").unwrap_err();
        assert!(e.contains("started at sector 4096, not at 2048"), "{e}");
        let big = vec![0x52u8; 2048 * 512];
        let e = boot_area_writes(&layout(&code, &big, 2048), "vda").unwrap_err();
        assert!(
            e.contains("would reach the first partition at sector 2048"),
            "{e}"
        );
        let bad = crate::json::parse(
            &layout(&code, &gap, 2048)
                .compact()
                .replace(&crate::bytes::sha256_hex(&gap), &"0".repeat(64)),
        )
        .unwrap();
        let e = boot_area_writes(&bad, "vda").unwrap_err();
        assert!(
            e.contains("the gap's core.img: its bytes aren't the dump's"),
            "{e}"
        );
        assert!(
            boot_area_writes(&layout(&code, &gap, 2048), "vdb")
                .unwrap_err()
                .contains("vda's, not vdb's")
        );
        // The target's table says p1 is at 1024: refused before any write.
        let t = Tree::new("tinyhat-areas-p1");
        let mut disk = vec![0x99u8; 2 << 20];
        disk[..512].copy_from_slice(&mbr(&[1024, 34816]));
        t.file("/layout.json", layout(&code, &gap, 2048).compact())
            .file("/disk", &disk);
        let p = |x: &str| t.p(x).to_string_lossy().into_owned();
        assert_eq!(
            boot_areas_main(&[p("/layout.json"), "vda".into(), p("/disk")]),
            1
        );
        assert_eq!(std::fs::read(t.p("/disk")).unwrap(), disk);
        // The reader of the table.
        assert_eq!(mbr_first_start(&mbr(&[34816, 2048])), Ok(2048));
        assert!(
            mbr_first_start(&mbr(&[]))
                .unwrap_err()
                .contains("no partition")
        );
        assert!(mbr_first_start(&[0u8; 512]).unwrap_err().contains("55AA"));
    }

    #[cfg(target_os = "linux")]
    fn run(script: &str) -> (bool, String, String) {
        let o = std::process::Command::new("sh")
            .arg("-c")
            .arg(script)
            .output()
            .unwrap();
        (
            o.status.success(),
            String::from_utf8_lossy(&o.stdout).into_owned(),
            String::from_utf8_lossy(&o.stderr).into_owned(),
        )
    }

    /// A restored tree as tinyhat64's.
    #[cfg(target_os = "linux")]
    fn tree(sfs: &[u8]) -> Tree {
        let t = Tree::new("tinyhat-check");
        t.file("/run/tinyhat/boot/boot/vmlinuz", "k")
            .file("/run/tinyhat/boot/boot/initramfs.img", "i")
            .file("/run/tinyhat/boot/boot/grub/grub.cfg", "g")
            .file("/run/tinyhat/boot/tinyhat/root.sfs", sfs)
            .file("/run/tinyhat/esp/EFI/BOOT/BOOTX64.EFI", "MZ")
            .dir("/persist/root-1795643898/upper");
        t
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn check_passes_and_fails() {
        use super::{SHIM_X64, check_script};
        let sfs = b"hsqs and the rest";
        let sha = crate::bytes::sha256_hex(sfs);
        let n = sfs.len().to_string();
        let t = tree(sfs);
        let root = t.root().to_string_lossy().into_owned();
        let (ok, out, err) = run(&check_script(&root, &n, &sha, "root-1795643898", SHIM_X64));
        assert!(ok && err.is_empty(), "{out}{err}");
        assert!(out.contains("THDATA has root-1795643898"), "{out}");
        // Unchecked figures: the files only.
        assert!(run(&check_script(&root, "", "", "", SHIM_X64)).0);
        // Four things wrong at once.
        t.file("/run/tinyhat/boot/tinyhat/root.sfs", b"hsqs and the resT");
        std::fs::remove_file(t.p("/run/tinyhat/boot/boot/initramfs.img")).unwrap();
        std::fs::remove_file(t.p("/run/tinyhat/esp/EFI/BOOT/BOOTX64.EFI")).unwrap();
        let (ok, _, err) = run(&check_script(&root, &n, &sha, "root-1", SHIM_X64));
        assert!(!ok, "{err}");
        for want in [
            "TINYHAT has no boot/initramfs.img",
            "tinyhat/root.sfs's SHA-256 is",
            "the ESP has no EFI/BOOT/BOOTX64.EFI",
            "THDATA has no root-1/upper",
        ] {
            assert!(err.contains(want), "{want}: {err}");
        }
        assert!(
            err.trim_end()
                .ends_with("tinyhat: 4 mismatches in the restored TINYHAT, ESP and THDATA"),
            "{err}"
        );
        // A link where the kernel should be is no kernel; a wrong size.
        std::fs::remove_file(t.p("/run/tinyhat/boot/boot/vmlinuz")).unwrap();
        t.symlink("/run/tinyhat/boot/boot/vmlinuz", "grub/grub.cfg");
        let (ok, _, err) = run(&check_script(&root, "5", "", "", SHIM_X64));
        assert!(
            !ok && err.contains("TINYHAT has no boot/vmlinuz")
                && err.contains("tinyhat/root.sfs is 17 bytes, not the dump's 5"),
            "{err}"
        );
    }

    /// The 32-bit image's ESP has GRUB's BOOTIA32.EFI and no BOOTX64.EFI:
    /// checked for that, and the check for shim fails on it.
    #[test]
    #[cfg(target_os = "linux")]
    fn check_looks_for_bootia32_on_i686() {
        use super::{GRUB_IA32, SHIM_X64, check_script, esp_loader};
        assert_eq!(esp_loader(Some("i686")), GRUB_IA32);
        assert_eq!(esp_loader(Some("x86_64")), SHIM_X64);
        let t = tree(b"hsqs");
        std::fs::remove_file(t.p("/run/tinyhat/esp/EFI/BOOT/BOOTX64.EFI")).unwrap();
        t.file("/run/tinyhat/esp/EFI/BOOT/BOOTIA32.EFI", "MZ");
        let root = t.root().to_string_lossy().into_owned();
        let (ok, out, err) = run(&check_script(&root, "", "", "root-1795643898", GRUB_IA32));
        assert!(ok && err.is_empty(), "{out}{err}");
        assert!(
            out.contains("the ESP has EFI/BOOT/BOOTIA32.EFI") && !out.contains("BOOTX64"),
            "{out}"
        );
        let (ok, _, err) = run(&check_script(&root, "", "", "", SHIM_X64));
        assert!(
            !ok && err.contains("the ESP has no EFI/BOOT/BOOTX64.EFI"),
            "{err}"
        );
        std::fs::remove_file(t.p("/run/tinyhat/esp/EFI/BOOT/BOOTIA32.EFI")).unwrap();
        let (ok, _, err) = run(&check_script(&root, "", "", "", GRUB_IA32));
        assert!(
            !ok && err.contains(
                "the ESP has no EFI/BOOT/BOOTIA32.EFI (GRUB's 32-bit UEFI loader; the image boots by BIOS)"
            ),
            "{err}"
        );
    }
}
