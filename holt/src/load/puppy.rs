//! `load` for Puppy Linux (docs/design/puppy.md).  The partition stage
//! makes the GPT as the dump has it (types, partition GUIDs, starts);
//! format keeps the ext4's UUID (FrugalPup names it in `pdrv=`, SAVESPEC's
//! `SS_ID` and GRUB's `search --fs-uuid`; the ext4 without orphan_file, as
//! the source, whose initrd's e2fsck refuses it) and the ESP's FAT volume
//! id, so `--new-uuids` is refused.  The mount stage mounts the two
//! partitions at the backup's tree: the ext4 at /initrd/mnt/dev_save, the
//! ESP at /run/puppy/esp; there is no `/` and no fstab.
//!
//! The restore leaves the save folder's `work/` empty (its contents are
//! overlayfs's scratch: `puppy_restore_globs`), and restores everything
//! else as the backup has it: the upper's whiteouts (0:0 character
//! devices, made by the archiver's mknod) and `trusted.overlay.*` xattrs
//! (opaque, origin, uuid: set as root, as every xattr is), modes, owners,
//! times and links.  The lower layers are the same sfs files byte for
//! byte, so an origin naming a lower inode names the same one after.
//!
//! The boot stage regenerates nothing (no chroot, no grub-install, no
//! initramfs: `/` is the sfs files under the upper), checks the restored
//! files against the dump (each sfs's size and SHA-256, the kernel, the
//! initrd, the save folder, the ESP's shim and grub.cfg), and makes the
//! NVRAM entry FrugalPup makes, "Puppy Linux - Grub2" for
//! `\EFI\Puppy\bootx64.efi`, deleting the old "Puppy Linux" ones first, as
//! dobootpart does.

use super::commands::{Builder, Cmd, efi_dedupe, log_copy};
use crate::json::Value;
use crate::puppy::{
    ESP_AT, FALLBACK, GRUB_CFG, INITRD, KERNEL, NVRAM_LABEL, NVRAM_LOADER, NVRAM_REPLACES,
    SAVE_AT, SAVESPEC, SHIM, UPPER, WORK,
};

/// Where the boot stage's log goes: the frugal install's partition's root
/// (Puppy's /initrd/mnt/dev_save/bko-holt, beside the install's
/// directory), never in the save folder's upper.
pub const LOG_IN_SAVE: &str = "bko-holt";

/// The layout's boot.puppy, when the source is Puppy.
pub fn of(layout: &Value) -> Option<&Value> {
    layout
        .at(&["boot", "puppy"])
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

/// boot.puppy's partition of ROLE (esp, save).
pub fn part<'a>(p: &'a Value, role: &str) -> Option<&'a Value> {
    p.get("partitions")
        .and_then(Value::as_array)?
        .iter()
        .find(|x| x.get("role").and_then(Value::as_str) == Some(role))
}

/// The roles, their names in messages and where each is in the tree.
const ROLES: [(&str, &str, &str); 2] = [
    ("esp", "the ESP", ESP_AT),
    ("save", "the frugal install's partition", SAVE_AT),
];

/// The install's directory (PSUBDIR) as the dump has it, when it is one
/// load can put in a path: "" (the partition's root) or `/NAME...`.
fn psubdir(p: &Value) -> Option<String> {
    let d = s(p, "psubdir")?;
    (crate::puppy::safe_rel(&d) && (d.is_empty() || d.starts_with('/'))).then_some(d)
}

/// The save folder's path on the partition (no leading slash).
fn save_path(p: &Value) -> Option<String> {
    p.at(&["save", "path"])
        .and_then(Value::as_str)
        .filter(|x| !x.is_empty() && crate::puppy::safe_rel(x))
        .map(|x| x.trim_matches('/').to_string())
}

/// What a restored Puppy tree has once the restore is done: the install's
/// initrd (`crate::other::restored_marker`; its directory is the dump's, so
/// each distinct path is made once and kept for the process).
pub fn marker(layout: &Value) -> &'static str {
    use std::sync::Mutex;
    static MADE: Mutex<Vec<&'static str>> = Mutex::new(Vec::new());
    let dir = of(layout).and_then(psubdir).unwrap_or_default();
    let want = format!("{}{dir}/{INITRD}", SAVE_AT.trim_start_matches('/'));
    let Ok(mut made) = MADE.lock() else {
        return "initrd/mnt/dev_save";
    };
    if let Some(m) = made.iter().find(|m| **m == want) {
        return m;
    }
    let m: &'static str = Box::leak(want.into_boxed_str());
    made.push(m);
    m
}

/// What the boot stage's check wants of the restored tree.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Want {
    /// The install's directory ("" or `/NAME`).
    pub psubdir: String,
    /// Each sfs: name, size (empty: unchecked), SHA-256 (empty: unchecked).
    pub sfs: Vec<(String, String, String)>,
    pub savespec: bool,
    /// The save folder's path on the partition.
    pub save: String,
    /// The ESP's files the dump saw.
    pub shim: bool,
    pub grub_cfg: bool,
    pub fallback: bool,
    /// The upper's whiteouts as the dump counted them (empty: unknown).
    pub whiteouts: String,
}

/// The check of a restored tree at T, as a shell script: the install's
/// directory has the kernel, the initrd and each sfs of the dump's size and
/// SHA-256 (and SAVESPEC, where the source had it); the save folder has
/// upper/ and an empty work/; the ESP has what the dump saw of shim,
/// grub.cfg and the removable path.  Nothing is followed through a link.
/// The upper's whiteouts are counted and said (the live system wrote on
/// after the dump, so a different count is no mismatch).
pub fn check_script(t: &str, w: &Want) -> String {
    let q = super::shell_quote;
    let sfs: String = w
        .sfs
        .iter()
        .map(|(n, z, h)| format!("sfs {} {} {}\n", q(n), q(z), q(h)))
        .collect();
    format!(
        r#"t=$(readlink -f {t}) || exit 1; errs=; nbad=0
err() {{ errs="${{errs}}puppy: $*
"; nbad=$((nbad + 1)); }}
p=$t{save_at}; e=$t{esp_at}; d=$p{psub}; sv=$p/{save}
file() {{ [ ! -L "$1" ] && [ -f "$1" ]; }}
dir() {{ [ ! -L "$1" ] && [ -d "$1" ]; }}
for f in {kernel} {initrd}; do file "$d/$f" || err "the install's directory ({psub_say}) has no $f"; done
sfs() {{
  if file "$d/$1"; then
    z=$(stat -c %s "$d/$1"); [ -z "$2" ] || [ "$z" = "$2" ] || err "$1 is $z bytes, not the dump's $2"
    if [ -n "$3" ]; then h=$(sha256sum < "$d/$1" | cut -d' ' -f1); [ "$h" = "$3" ] || err "$1's SHA-256 is $h, not the dump's $3"; fi
  else
    err "the install's directory has no $1"
  fi
}}
{sfs}[ {savespec} = 0 ] || file "$d/{savespec_name}" || err "the install's directory has no {savespec_name}"
dir "$sv/{upper}" || err "the save folder {save} has no {upper}/"
if dir "$sv/{work}"; then [ -z "$(ls -A "$sv/{work}")" ] || err "the save folder's {work}/ isn't empty (overlayfs wants it empty at mount)"; else err "the save folder {save} has no {work}/"; fi
[ {shim} = 0 ] || file "$e/{shim_path}" || err "the ESP has no {shim_path} (shim, which the NVRAM entry boots)"
[ {grub_cfg} = 0 ] || file "$e/{grub_cfg_path}" || err "the ESP has no /{grub_cfg_path} (FrugalPup's GRUB configuration)"
[ {fallback} = 0 ] || file "$e/{fallback_path}" || err "the ESP has no {fallback_path} (the removable path)"
[ -z "$errs" ] || {{ printf %s "$errs" >&2; echo "puppy: $nbad mismatches in the restored frugal install and ESP" >&2; exit 1; }}
n=$(find "$sv/{upper}" -type c -exec stat -c '%t:%T' {{}} + 2>/dev/null | grep -c '^0:0$')
echo "puppy: the install's directory ({psub_say}) has the kernel, the initrd and {nsfs} sfs files as the dump read them; the save folder has {upper}/ ($n whiteouts; the dump counted {wo}) and an empty {work}/; the ESP has what the dump saw"
"#,
        t = q(t),
        save_at = SAVE_AT,
        esp_at = ESP_AT,
        psub = q(&w.psubdir),
        psub_say = if w.psubdir.is_empty() { "/" } else { &w.psubdir },
        save = q(&w.save),
        kernel = KERNEL,
        initrd = INITRD,
        savespec = u8::from(w.savespec),
        savespec_name = SAVESPEC,
        upper = UPPER,
        work = WORK,
        shim = u8::from(w.shim),
        shim_path = SHIM,
        grub_cfg = u8::from(w.grub_cfg),
        grub_cfg_path = GRUB_CFG,
        fallback = u8::from(w.fallback),
        fallback_path = FALLBACK,
        nsfs = w.sfs.len(),
        wo = if w.whiteouts.is_empty() { "?" } else { &w.whiteouts },
    )
}

/// boot.puppy's check wants (`check_script`).
pub fn want(p: &Value) -> Want {
    let num = |v: Option<&Value>| v.and_then(Value::as_u64).map(|n| n.to_string()).unwrap_or_default();
    let yes = |path: &[&str]| p.at(path) == Some(&Value::Bool(true));
    Want {
        psubdir: psubdir(p).unwrap_or_default(),
        sfs: p
            .at(&["frugal", "sfs"])
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|x| {
                let n = s(x, "name").filter(|n| crate::puppy::safe_rel(n) && !n.contains('/'))?;
                Some((n, num(x.get("size_bytes")), s(x, "sha256").unwrap_or_default()))
            })
            .collect(),
        savespec: yes(&["frugal", "savespec", "present"]),
        save: save_path(p).unwrap_or_default(),
        shim: yes(&["esp", "shim"]),
        grub_cfg: yes(&["esp", "grub_cfg"]),
        fallback: yes(&["esp", "fallback"]),
        whiteouts: num(p.at(&["save", "whiteouts"])),
    }
}

/// `bko-holt efi-dedupe DEV PART LOADER --label LABEL`: NVRAM's entries
/// for this partition and loader, and those labelled as FrugalPup's
/// (`Puppy Linux`, `Puppy Linux ...`), deleted before the new one is made.
fn efi_dedupe_labelled(dev: &str, part: u32) -> Cmd {
    let mut c = efi_dedupe(dev, part, NVRAM_LOADER);
    c.argv.extend(["--label".to_string(), NVRAM_REPLACES.to_string()]);
    c.why("NVRAM's entries for this partition and loader, and those labelled \"Puppy Linux\" (FrugalPup's dobootpart deletes them before it makes its own), deleted")
}

impl Builder<'_> {
    /// The two partitions at the backup's tree, which no fstab line
    /// mounts: the ext4 plainly, the ESP with the ownership and mode
    /// options the backup read it with (`puppy_esp_options`).
    pub(crate) fn puppy_mounts(&mut self, p: &Value) -> Vec<(String, Cmd)> {
        let t = self.opts.target.clone();
        let mut out = Vec::new();
        for (role, what, at) in ROLES {
            let Some(x) = part(p, role) else {
                continue; // puppy_problems says so
            };
            let (Some(src), Some(ty)) = (s(x, "device"), s(x, "fstype").filter(|y| !y.is_empty()))
            else {
                self.problems.push(format!(
                    "Puppy: the dump doesn't say which device or filesystem {what} is"
                ));
                continue;
            };
            let Some(node) = self.names.dev(&src) else {
                self.problems
                    .push(format!("Puppy: {what} is {src}, which isn't restored"));
                continue;
            };
            let opts = if ty == "vfat" {
                self.puppy_esp_options()
            } else {
                "defaults".to_string()
            };
            out.push((
                at.to_string(),
                Cmd::new(&["mount", "-t", &ty, "-o", &opts, &node, &format!("{t}{at}")])
                    .why(format!("Puppy: {what}, at {at} in the backup's tree")),
            ));
        }
        out
    }

    /// The ESP's mount options for the restore: those of ownership and
    /// mode the source mounted it with, where it was mounted (FAT keeps
    /// neither, so the restored files take them from the mount), else
    /// "defaults" (Puppy mounts it nowhere: the backup's own read-only
    /// mount had none).
    fn puppy_esp_options(&self) -> String {
        const OWNER: [&str; 5] = ["uid=", "gid=", "fmask=", "dmask=", "umask="];
        let from = self
            .layout
            .arr(&["storage", "backup_sources"])
            .iter()
            .find(|b| b.get("path").and_then(Value::as_str) == Some(ESP_AT))
            .and_then(|b| s(b, "from"));
        let mut kept: Vec<String> = Vec::new();
        if let Some(m) = from.and_then(|f| {
            self.layout
                .arr(&["storage", "mounts"])
                .iter()
                .find(|m| s(m, "target").as_deref() == Some(f.as_str()))
        }) {
            let all = format!(
                "{},{}",
                s(m, "options").unwrap_or_default(),
                s(m, "super_options").unwrap_or_default()
            );
            for o in all.split(',').filter(|o| OWNER.iter().any(|k| o.starts_with(k))) {
                if !kept.iter().any(|k| k == o) {
                    kept.push(o.to_string());
                }
            }
        }
        if kept.is_empty() {
            "defaults".into()
        } else {
            kept.join(",")
        }
    }

    /// The restore's globs on Puppy: the save folder's `work/` restored
    /// empty (its own metadata kept): what overlayfs left there is its
    /// scratch, which it wants empty at mount.
    pub(crate) fn puppy_restore_globs(&self) -> Vec<String> {
        let Some(p) = of(&self.layout.v) else {
            return Vec::new();
        };
        save_path(p)
            .map(|sv| vec![format!("!{SAVE_AT}/{sv}/{WORK}/**")])
            .unwrap_or_default()
    }

    /// What load doesn't restore on Puppy (plan problems), and what the
    /// plan should say (notes).
    fn puppy_problems(&mut self, p: &Value) {
        for r in strs(p.get("refusals")) {
            self.problems
                .push(format!("the dump refused this system: {r}"));
        }
        if self.opts.new_uuids {
            self.problems.push("Puppy with --new-uuids isn't restored: FrugalPup names the frugal install's partition by its file system UUID in GRUB's configuration on the ESP (pdrv=, search --fs-uuid) and in SAVESPEC (SS_ID), which a restore keeps as they were, so a new UUID boots nothing".into());
        }
        for (role, what, _) in ROLES {
            if part(p, role).is_none() {
                self.problems
                    .push(format!("Puppy: the dump has no {what}"));
            }
        }
        if let Some(x) = part(p, "save") {
            if s(x, "fstype").as_deref() != Some("ext4") {
                self.problems.push(format!(
                    "Puppy: the frugal install's partition is {}, not ext4",
                    s(x, "fstype").unwrap_or_default()
                ));
            }
        }
        if psubdir(p).is_none() {
            self.problems.push(format!(
                "Puppy: the dump's install directory {:?} isn't one load puts in a path",
                s(p, "psubdir").unwrap_or_default()
            ));
        }
        if save_path(p).is_none() {
            self.problems.push("Puppy: the dump has no save folder load can name (its path), so its work/ can't be restored empty".into());
        }
        // Dump refuses it (no_shim); a dump without that refusal (an older
        // bko-holt's, which only warned) is refused here all the same.
        if part(p, "esp").is_some() && p.at(&["esp", "shim"]) != Some(&Value::Bool(true)) {
            self.problems.push(format!("Puppy: the dump says the source's ESP had no {SHIM} (FrugalPup's shim, which the NVRAM entry \"{NVRAM_LABEL}\" boots): restored, it would get no NVRAM entry and boot nothing"));
        }
        if self.opts.no_nvram || self.opts.removable {
            self.notes.push(format!("Puppy: no NVRAM entry is made (--no-nvram or --removable): the restored disk boots by {FALLBACK} only where the source's ESP had it"));
        }
        self.notes.push("Puppy: boot the restored disk with the source's disk detached: both have the same file system UUIDs, which GRUB (search --fs-uuid) and Puppy's initrd (pdrv=) look for".into());
        self.puppy_bios_note(p);
    }

    /// The source disk and the target holding Puppy's ESP, and the ESP's
    /// partition number.
    fn puppy_esp_target(&self, p: &Value) -> Option<(String, String, u32)> {
        let dev = part(p, "esp").and_then(|x| s(x, "device"))?;
        let (disk, num) = self.layout.disks.iter().find_map(|d| {
            d.parts
                .iter()
                .find(|x| x.name == dev)
                .map(|x| (d.name.clone(), x.number))
        })?;
        let tgt = self.names.mapping.target_of(&disk)?;
        Some((disk, format!("/dev/{tgt}"), num))
    }

    /// audit niche-2: a Puppy the dump says booted by BIOS (a loader in the
    /// MBR, syslinux's gptmbr.bin say).  Load restores Puppy's UEFI boot
    /// only, writes no BIOS boot code and makes no NVRAM entry
    /// (`puppy_nvram`): a WARNING, and how to boot it after.
    fn puppy_bios_note(&mut self, p: &Value) {
        if self.layout.uefi() {
            return;
        }
        let esp = self.puppy_esp_target(p);
        let mbr = esp
            .as_ref()
            .and_then(|(disk, _, _)| {
                self.layout
                    .device(disk)
                    .and_then(|v| v.at(&["boot_code", "kind"]))
                    .and_then(Value::as_str)
                    .filter(|k| *k != "none")
                    .map(|k| format!(" (the dump found {} in {disk}'s MBR)", super::biosboot::mbr_code_words(k)))
            })
            .unwrap_or_default();
        let entry = match &esp {
            Some((_, dev, n)) => format!("`efibootmgr --create --disk {dev} --part {n} --label \"{NVRAM_LABEL}\" --loader '{NVRAM_LOADER}'`"),
            None => format!("efibootmgr, for {NVRAM_LOADER} on the ESP"),
        };
        self.notes.push(format!("WARNING: Puppy: the dump says the source booted by BIOS{mbr}, but bko-holt load restores only Puppy's UEFI boot (FrugalPup's shim and GRUB on the ESP): it writes no BIOS boot code and makes no NVRAM entry, so the restored disk won't start by BIOS; after the restore, boot it by UEFI with an NVRAM entry made by hand from the rescue ({entry}), or install the source's BIOS boot loader again by hand"));
    }

    /// The boot stage on Puppy (docs/design/puppy.md).
    pub(crate) fn puppy_boot(&mut self, p: &Value) -> Vec<Cmd> {
        self.puppy_problems(p);
        let t = self.opts.target.clone();
        let mut out = vec![Cmd::note(format!(
            "refuses to start unless {t}/{} is there: the restored frugal install",
            marker(&self.layout.v)
        ))];
        out.push(Cmd::new(&["sh", "-c", &self.atimes(&t, "if-missing")]).why("the restored atimes (the restore stage lists them), to put back after this stage's reads"));
        let what = "Puppy: the ESP and the frugal install's partition are restored as they were (the sfs files, the kernel, the initrd, SAVESPEC, the save folder with its overlay upper, work/ empty); no grub-install, no initramfs, no chroot (there is no root to chroot into: / is the sfs files under the save folder's upper)";
        self.notes.push(what.into());
        out.push(Cmd::note(what));
        let w = want(p);
        if w.sfs.iter().any(|(_, z, h)| z.is_empty() || h.is_empty()) {
            self.notes.push("Puppy: the dump has no size or SHA-256 of some sfs files, so the restored ones are checked for being there only".into());
        }
        out.push(
            Cmd::new(&["sh", "-c", &check_script(&t, &w)])
                .why("the restored install's directory has the kernel, the initrd and the sfs files the dump read (their sizes and SHA-256s), the save folder its upper/ and an empty work/, and the ESP shim and grub.cfg")
                .warns(),
        );
        out.extend(self.puppy_nvram(p, &w));
        out.push(
            log_copy(&format!("{t}{SAVE_AT}"), &format!("{t}{SAVE_AT}/{LOG_IN_SAVE}"))
                .why("this restore's log, on the restored frugal install's partition (Puppy's /initrd/mnt/dev_save/bko-holt), outside the save folder"),
        );
        out.extend(self.boot_tail(&t));
        out
    }

    /// FrugalPup's NVRAM entry, made again on the target's ESP.
    fn puppy_nvram(&mut self, p: &Value, w: &Want) -> Vec<Cmd> {
        if self.opts.no_nvram || self.opts.removable {
            return Vec::new();
        }
        if !self.layout.uefi() {
            return Vec::new(); // puppy_bios_note says so, as a WARNING
        }
        if !w.shim {
            return Vec::new(); // puppy_problems refuses it
        }
        let Some(dev) = part(p, "esp").and_then(|x| s(x, "device")) else {
            return Vec::new();
        };
        let Some((disk, num)) = self.layout.disks.iter().find_map(|d| {
            d.parts
                .iter()
                .find(|x| x.name == dev)
                .map(|x| (d.name.clone(), x.number))
        }) else {
            self.problems.push(format!(
                "Puppy: the ESP {dev} isn't on the layout's disks, so no NVRAM entry can be made"
            ));
            return Vec::new();
        };
        let Some(tgt) = self.names.mapping.target_of(&disk) else {
            return Vec::new();
        };
        let tdev = format!("/dev/{tgt}");
        vec![
            efi_dedupe_labelled(&tdev, num),
            Cmd::new(&[
                "efibootmgr", "--quiet", "--create", "--disk", &tdev, "--part", &num.to_string(),
                "--label", NVRAM_LABEL, "--loader", NVRAM_LOADER,
            ])
            .why("Puppy: the NVRAM entry FrugalPup's dobootpart makes for shim on the ESP"),
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A restored tree as FrugalPup's install, with SFS's bytes as the one
    /// sfs.
    #[cfg(target_os = "linux")]
    fn tree(sfs: &[u8]) -> crate::testutil::Tree {
        let t = crate::testutil::Tree::new("puppy-check");
        let d = "/initrd/mnt/dev_save/trixiepup64w";
        t.file(&format!("{d}/vmlinuz"), "k")
            .file(&format!("{d}/initrd.gz"), "i")
            .file(&format!("{d}/puppy_dpupt64w_2606.sfs"), sfs)
            .file(&format!("{d}/SAVESPEC"), "SS_ID='x'\n")
            .file(&format!("{d}/dpupt64wsave/upper/etc/hostname"), "thinkpad\n")
            .dir(&format!("{d}/dpupt64wsave/work"))
            .file("/run/puppy/esp/EFI/Puppy/bootx64.efi", "MZ")
            .file("/run/puppy/esp/grub.cfg", "source /x\n");
        t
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

    #[test]
    #[cfg(target_os = "linux")]
    fn check_passes_and_fails() {
        let sfs = b"hsqs puppy";
        let w = Want {
            psubdir: "/trixiepup64w".into(),
            sfs: vec![(
                "puppy_dpupt64w_2606.sfs".into(),
                sfs.len().to_string(),
                crate::bytes::sha256_hex(sfs),
            )],
            savespec: true,
            save: "trixiepup64w/dpupt64wsave".into(),
            shim: true,
            grub_cfg: true,
            fallback: false,
            whiteouts: "0".into(),
        };
        let t = tree(sfs);
        let root = t.root().to_string_lossy().into_owned();
        let (ok, out, err) = run(&check_script(&root, &w));
        assert!(ok && err.is_empty(), "{out}{err}");
        assert!(out.contains("1 sfs files") && out.contains("0 whiteouts"), "{out}");
        // Five things wrong: the sfs's bytes, work/ not empty, no initrd,
        // no shim, and the removable path asked for.
        t.file("/initrd/mnt/dev_save/trixiepup64w/puppy_dpupt64w_2606.sfs", b"hsqs puppY")
            .file("/initrd/mnt/dev_save/trixiepup64w/dpupt64wsave/work/work/x", "");
        std::fs::remove_file(t.p("/initrd/mnt/dev_save/trixiepup64w/initrd.gz")).unwrap();
        std::fs::remove_file(t.p("/run/puppy/esp/EFI/Puppy/bootx64.efi")).unwrap();
        let (ok, _, err) = run(&check_script(&root, &Want { fallback: true, ..w.clone() }));
        assert!(!ok, "{err}");
        for want in [
            "has no initrd.gz",
            "puppy_dpupt64w_2606.sfs's SHA-256 is",
            "work/ isn't empty",
            "the ESP has no EFI/Puppy/bootx64.efi",
            "the ESP has no EFI/BOOT/BOOTX64.EFI",
        ] {
            assert!(err.contains(want), "{want}: {err}");
        }
        assert!(err.trim_end().ends_with("puppy: 5 mismatches in the restored frugal install and ESP"), "{err}");
    }

    #[test]
    fn marker_names_the_install() {
        let v = crate::json::parse(r#"{"boot": {"puppy": {"psubdir": "/trixiepup64w"}}}"#).unwrap();
        assert_eq!(marker(&v), "initrd/mnt/dev_save/trixiepup64w/initrd.gz");
        assert!(std::ptr::eq(marker(&v), marker(&v)));
        let root = crate::json::parse(r#"{"boot": {"puppy": {"psubdir": ""}}}"#).unwrap();
        assert_eq!(marker(&root), "initrd/mnt/dev_save/initrd.gz");
        assert_eq!(crate::other::restored_marker(&v), "initrd/mnt/dev_save/trixiepup64w/initrd.gz");
    }
}
