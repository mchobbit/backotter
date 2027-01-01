//! `bko-holt load --reformat MOUNT=TYPE` (docs/design/reformat.md): restore
//! onto another filesystem type than the source's.
//!
//! `work_out` reads the source's layout and the `--reformat`s and says what
//! changes: for each filesystem, its new type, features, label and fstab
//! entry, the mounts of it that become directories (a btrfs filesystem's
//! subvolumes), and every reason it can't be done.  `apply` makes the edited
//! layout every stage then works from, so `format` makes the new type and
//! `mount` mounts it once.  The restored system's files that name the old
//! filesystem are rewritten in the boot stage, by `bko-holt rewrite`
//! (rewrite.rs), which works the same change out again from the layout file.
//!
//! A btrfs source's snapshots (snapper's, and any subvolume made as a
//! snapshot of another) are in the backup as full trees, and a mounted
//! subvolume seen again under another mount is there twice (an alias):
//! neither has anywhere to go on another type, so the restore leaves both
//! out (`load_reformat.restore_globs`, which the restore stage adds to its
//! --glob-file), as it leaves out the aliases of a btrfs it remakes.

use super::codes::{Note, NoteCode, Notes, Problem, ProblemCode, Problems};
use super::layout::{Layout, find_device, for_each_device_mut};
use super::{abroot, deepin, easyos, gnomeos, kdelinux, nitrux, ostree, puppy, tinyhat, zimaos};
pub use crate::fsprofiles::kernel_version;
use crate::fsprofiles::{EXT4_BASE, XFS_PROFILES};
use crate::json::{Obj, Value};
use crate::load::shared::{self, Mount};
use crate::mounts::{last_value, mount_point, split_options, unescape};
use std::collections::HashSet;

/// The types --reformat converts between.
pub const TYPES: [&str; 3] = ["ext4", "xfs", "btrfs"];

/// Mount options any filesystem takes; every other one is the old type's.
const GENERIC_OPTIONS: [&str; 20] = [
    "defaults",
    "ro",
    "rw",
    "noatime",
    "relatime",
    "strictatime",
    "lazytime",
    "nolazytime",
    "nodiratime",
    "diratime",
    "nodev",
    "dev",
    "nosuid",
    "suid",
    "noexec",
    "exec",
    "nofail",
    "noauto",
    "auto",
    "sync",
];

/// What --reformat makes of one filesystem.
#[derive(Debug, Clone, PartialEq)]
pub struct Change {
    /// The mount point it was named by, which stays a mount.
    pub mount: String,
    /// Its source device (nvme0n1p2).
    pub src: String,
    /// Its UUID, which the new filesystem keeps.
    pub uuid: String,
    pub from: String,
    pub to: String,
    /// The label, cut to the new type's limit.
    pub label: Option<String>,
    /// The label it had, when `label` is that cut short: what names the
    /// filesystem by it (fstab's `LABEL=`, `/dev/disk/by-label/`,
    /// `root=LABEL=`) finds nothing at boot, so `bko-holt rewrite` names it
    /// by its UUID, which stays (audit rewrite-2).
    pub label_was: Option<String>,
    /// Its other mount points, each now a directory of `mount`.
    pub folded: Vec<String>,
    /// btrfs subvolumes that weren't mounted, nor inside a mounted one
    /// where the backup holds them (`hidden`: those below a mount, but
    /// covered there by another).
    pub unmounted: Vec<String>,
    /// Of `unmounted`, those inside a mounted one whose place there another
    /// mount covers (audit meta-1), for the plan's note.
    pub hidden: Vec<shared::Hidden>,
    /// btrfs subvolumes inside a mounted one: plain directories now.
    pub nested: Vec<String>,
    /// btrfs snapshots the backup holds, each (subvolume, where in the
    /// backup): left out of the restore.
    pub snapshots: Vec<(String, String)>,
    /// Where a mounted subvolume shows up again under another mount: left
    /// out of the restore, as for a btrfs load remakes.
    pub aliases: Vec<String>,
    pub features: Vec<String>,
    /// btrfs's `compat_ro` features (`free_space_tree`), apart as a dump has them.
    pub compat_ro: Vec<String>,
    /// Where the features came from, for the plan.
    pub features_from: String,
    /// The kept fstab entry's type (`fstab_type`), its options, and those
    /// dropped from it.
    pub fstab_type: String,
    pub options: String,
    pub dropped: Vec<String>,
    pub passno: u64,
    /// What fstab's entries name it by (`UUID=...`): how `bko-holt rewrite`
    /// tells one whose type is `auto` from another filesystem's.
    pub specs: Vec<String>,
    /// What the other entries name theirs by, on another device or on none:
    /// how it tells one of the old type for the same place.
    pub other_specs: Vec<String>,
    /// Another filesystem's entries that go with `folded`'s, each as `fields`
    /// has it: what would be mounted there at boot instead.
    pub covering: Vec<[String; 4]>,
}

/// What `work_out` found: the changes, and what the plan says of them.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Reformat {
    /// Those that can be made, in the order they were asked for.
    pub changes: Vec<Change>,
    /// Every mount point the backup read (`shared::backup_mount_points`):
    /// one below an alias is let through again (`restore_globs`).
    pub mount_points: Vec<String>,
    /// Why the others can't be.
    pub problems: Problems,
    pub notes: Notes,
}

/// `reformat_refused` for REASON (`codes::REFORMAT_REASONS`; `other` where
/// the table has none), about MOUNT made as TO, each null when the
/// refusal isn't about one (holt-json.md: a field not known is null).
fn refused(reason: &str, mount: Option<&str>, to: Option<&str>, text: String) -> Problem {
    debug_assert!(
        super::codes::REFORMAT_REASONS.contains(&reason),
        "{reason}: not in codes::REFORMAT_REASONS"
    );
    Problem::new(ProblemCode::ReformatRefused, text)
        .with("mount", mount)
        .with("type", to)
        .with("reason", reason)
}

/// V's string K.
fn s(v: &Value, k: &str) -> Option<String> {
    v.get_str(k).map(str::to_string)
}

/// The array at PATH in V, empty where there is none.
fn arr<'a>(v: &'a Value, path: &[&str]) -> &'a [Value] {
    v.arr_at(path)
}

/// "1:1.47.4-1" -> (1, 47): a package's version, without its epoch.
pub(crate) fn package_version(v: &str) -> Option<(u32, u32)> {
    let without_epoch = v.split_once(':').map_or(v, |(_, rest)| rest);
    kernel_version(without_epoch)
}

/// The oldest kernel the source has: those installed, and the one it ran
/// (`os.kernel_release`), which is all an Arch dump has (vmlinuz-linux names
/// no version).
fn oldest_kernel(v: &Value) -> Option<(u32, u32)> {
    let installed = arr(v, &["boot", "kernels", "installed"]);
    installed
        .iter()
        .filter_map(|k| k.get_str("version"))
        .chain(v.str_at(&["os", "kernel_release"]))
        .filter_map(kernel_version)
        .min()
}

/// Whether PATH is the directory TOP or below it.
fn under(path: &str, top: &str) -> bool {
    top == "/"
        || path
            .strip_prefix(top)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

/// GRUB's environment block that C's btrfs had in its reserved first MiB
/// (probe/btrfs.rs's `grub_env_block`: grubenv's `env_block=512+1`).  The
/// new type has no such area, so mkfs leaves nothing there for GRUB to
/// read: boot's rewrite moves the block's variables into grubenv itself
/// and takes its `env_block=` out (`rewrite::grubenv_unblock`).
pub fn grub_env_block(v: &Value, c: &Change) -> Option<Value> {
    if c.from != "btrfs" {
        return None;
    }
    find_device(v, &c.src)?
        .at(&["content", "grub_env_block"])
        .filter(|block| block.as_object().is_some())
        .cloned()
}

/// The source's fstab mount holding PATH: the longest one above it, and its
/// entry.  A swap line is no mount, whatever its second field.
fn mount_holding<'a>(v: &'a Value, path: &str) -> Option<(&'a str, &'a Value)> {
    arr(v, &["storage", "fstab"])
        .iter()
        .filter(|e| e.get_str("type") != Some("swap"))
        .filter_map(|e| Some((e.get_str("file")?, e)))
        .filter(|(file, _)| file.starts_with('/') && under(path, file))
        .max_by_key(|(file, _)| file.len())
}

/// Whether PATH (in the restored system) is on C's filesystem: the source's
/// fstab mount holding it is C's mount or one it folds.
pub fn holds(v: &Value, c: &Change, path: &str) -> bool {
    mount_holding(v, path)
        .is_some_and(|(file, _)| file == c.mount || c.folded.iter().any(|f| f == file))
}

/// The swap files on C's filesystem (`holds`): those swapped on when the
/// dump was made (`storage.swaps`), then fstab's swap entries that name a
/// file (not a device), each once.
pub fn swap_files(v: &Value, c: &Change) -> Vec<String> {
    // autorewritten
    let swapped_on = arr(v, &["storage", "swaps"])
        .iter()
        .filter(|swap| swap.get_str("type") == Some("file"))
        .filter_map(|swap| swap.get_str("file"));
    let in_fstab = arr(v, &["storage", "fstab"])
        .iter()
        .filter(|e| e.get_str("type") == Some("swap"))
        .filter(|e| e.get("resolves_to").is_none_or(Value::is_null))
        .filter_map(|e| e.get_str("spec"))
        .filter(|spec| spec.starts_with('/') && !spec.starts_with("/dev/"));

    let mut files: Vec<String> = Vec::new();
    for file in swapped_on.chain(in_fstab) {
        if !files.iter().any(|f| f == file) && holds(v, c, file) {
            files.push(file.to_string());
        }
    }
    files
}

/// Whether --reformat's C makes its swap files again (`swap_files`;
/// `rewrite::remake_swapfile`): onto btrfs from another type, as btrfs
/// swaps only on a file without copy-on-write, which a restore doesn't
/// make.
pub fn remakes_swapfiles(c: &Change) -> bool {
    c.to == "btrfs" && c.from != "btrfs"
}

/// Where GRUB's PATH on C's old btrfs is on the new filesystem, from its
/// root; None when it's the same there, or isn't in what the restore
/// brings back.  GRUB names a btrfs path from the top level, subvolume
/// and all (/@root/boot/grub), or with `btrfs_relative_path` (RELATIVE)
/// from the default subvolume.  The fstab mount of it whose subvolume is
/// the deepest above the path holds it, and the new filesystem (C's
/// mount) has it at that mount's place below C's: `AnduinOS`'s ESP stub
/// prefix /@root/boot/grub is /boot/grub on the new ext4.  A path in none
/// of its subvolumes is None, the new filesystem's already: a stub
/// rewritten once, or written fresh, stays as it is.
pub fn grub_path(v: &Value, c: &Change, path: &str, relative: bool) -> Option<String> {
    // autorewritten
    if c.from != "btrfs" || !path.starts_with('/') {
        return None;
    }
    let fs = arr(v, &["storage", "btrfs"])
        .iter()
        .find(|f| f.get_str("uuid") == Some(c.uuid.as_str()))
        .unwrap_or(&Value::Null);
    // Its mounts: where, and which subvolume.
    let mounts: Vec<(&str, String)> = arr(v, &["storage", "fstab"])
        .iter()
        .filter(|e| e.get_str("resolves_to") == Some(c.src.as_str()))
        .filter(|e| e.get_str("type") != Some("swap"))
        .filter_map(|e| {
            let options = e.get_str("options").unwrap_or_default();
            Some((e.get_str("file")?, mounted_subvolume(options, fs)))
        })
        .collect();

    // PATH from the top level, without its outer slashes, as a subvolume's.
    let start = if relative {
        mounted_subvolume("", fs)
    } else {
        String::new()
    };
    let from_top = format!("{start}/{}", path.trim_matches('/'));
    let from_top = from_top.trim_matches('/');

    // Only a path inside one of its subvolumes is the old btrfs's: any
    // other (/boot/grub, /EFI/...) is the new filesystem's already (the
    // stub after the rewrite, or one grub-install wrote fresh), which a
    // mount of the top level (subvolid=5 at /mnt/top, /.btrfsroot) would
    // otherwise take to /mnt/top/boot/grub: GRUB at the grub> prompt.
    let is_in_a_subvolume = arr(fs, &["subvolumes"])
        .iter()
        .filter_map(listed_path)
        .chain(mounts.iter().map(|(_, subvol)| subvol.as_str()))
        .any(|subvol| !subvol.is_empty() && below_subvolume(from_top, subvol).is_some());
    if !is_in_a_subvolume {
        return None;
    }

    let (at, _, rest) = mounts
        .iter()
        .filter_map(|(at, subvol)| Some((*at, subvol, below_subvolume(from_top, subvol)?)))
        .max_by_key(|(_, subvol, _)| subvol.len())?;
    let restored = match (at, rest) {
        (_, "") => at.to_string(),
        ("/", _) => format!("/{rest}"),
        _ => format!("{at}/{rest}"),
    };
    // Another mount of it below that one hides it there: not restored.
    let is_hidden = mounts
        .iter()
        .any(|(other, _)| *other != at && under(other, at) && under(&restored, other));
    if is_hidden || !under(&restored, &c.mount) {
        return None;
    }

    let mut new = if c.mount == "/" {
        restored
    } else {
        restored[c.mount.len()..].to_string()
    };
    // The root itself; and a directory's slash at the end stays.
    let ends_in_slash = path.len() > 1 && path.ends_with('/');
    if new.is_empty() || ends_in_slash && !new.ends_with('/') {
        new.push('/');
    }
    (new != path).then_some(new)
}

/// PATH from SUBVOL's root, where it is in it, both from the btrfs's top
/// level (which is SUBVOL "").
fn below_subvolume<'a>(path: &'a str, subvol: &str) -> Option<&'a str> {
    if subvol.is_empty() {
        return Some(path);
    }
    under(path, subvol).then(|| path[subvol.len()..].trim_start_matches('/'))
}

/// The options of a reformatted filesystem's fstab entry: the generic ones
/// kept, the rest dropped (and returned).  What follows a quote that isn't
/// closed mount doesn't read, but others may (systemd): kept as it is, at the
/// end, if all of it is generic.
pub fn generic_options(o: &str) -> (String, Vec<String>) {
    // autorewritten
    let is_generic =
        |x: &str| GENERIC_OPTIONS.contains(&x) || x.starts_with("x-") || x.starts_with("comment=");
    let (closed, open) = split_options(o);
    let closed = closed.into_iter().map(|x| (x, is_generic(x)));
    let open = open.map(|x| (x, x.split(',').all(is_generic)));

    let mut kept: Vec<&str> = Vec::new();
    let mut dropped: Vec<String> = Vec::new();
    for (option, is_kept) in closed.chain(open) {
        if is_kept {
            kept.push(option);
        } else if !option.is_empty() {
            dropped.push(option.to_string());
        }
    }
    if kept.is_empty() {
        kept.push("defaults");
    }
    (kept.join(","), dropped)
}

/// Whether mount finds a filesystem of type FS by an fstab entry's type TY:
/// FS itself or `auto`, alone or in a list (`ext4,auto`), which it tries in
/// turn.
pub fn finds(ty: &str, fs: &str) -> bool {
    ty.split(',').any(|t| t == fs || t == "auto")
}

/// An fstab entry's type TY, its filesystem being TO now instead of FROM: TO
/// in FROM's place, and only once, so `auto` stays as it is.
pub fn fstab_type(ty: &str, from: &str, to: &str) -> String {
    let mut types: Vec<&str> = Vec::new();
    for t in ty.split(',') {
        let t = if t == from { to } else { t };
        if t != to || !types.contains(&to) {
            types.push(t);
        }
    }
    types.join(",")
}

/// The ID of a btrfs's top level.
const TOP_LEVEL: u64 = 5;

/// A btrfs mount's subvolume path from its options (subvol=/@ -> "@"), or
/// by subvolid= from the filesystem's list, else its default subvolume's;
/// "" for the top level.
fn mounted_subvolume(options: &str, fs: &Value) -> String {
    // autorewritten
    // fstab's \040 decoded, as libmount does (audit records-2).
    let options = unescape(options);
    if let Some(path) = last_value(&options, "subvol=") {
        return path.trim_matches('/').to_string();
    }
    let path_of = |id: u64| {
        if id == TOP_LEVEL {
            return Some("");
        }
        arr(fs, &["subvolumes"])
            .iter()
            .find(|sub| sub.get_u64("id") == Some(id))
            .and_then(listed_path)
    };
    let default = fs.u64_at(&["default_subvolume", "id"]);
    last_value(&options, "subvolid=")
        .and_then(|id| id.parse().ok())
        .and_then(path_of)
        // No option, or an ID that isn't listed.
        .or_else(|| path_of(default.unwrap_or(TOP_LEVEL)))
        .unwrap_or_default()
        .to_string()
}

/// The path of SUB, one of `storage.btrfs[].subvolumes`, from the top level
/// (`<FS_TREE>/@home` -> "@home").
fn listed_path(sub: &Value) -> Option<&str> {
    let path = sub.get_str("path")?;
    Some(path.trim_start_matches("<FS_TREE>/").trim_matches('/'))
}

/// Where the source's boot loader finds the kernels, and on which device:
/// /boot, or / with no /boot of its own (or none on a known device).
fn kernels_mount(v: &Value) -> Option<(&'static str, &str)> {
    let fstab = arr(v, &["storage", "fstab"]);
    ["/boot", "/"].into_iter().find_map(|at| {
        let entry = fstab.iter().find(|e| e.get_str("file") == Some(at))?;
        Some((at, entry.get_str("resolves_to")?))
    })
}

/// Whether the source's boot loader reads the filesystem on SRC: GRUB, with
/// /boot on it (or no /boot of its own, and it holds /).
fn loader_reads(v: &Value, src: &str) -> bool {
    v.str_at(&["boot", "loader", "name"]) == Some("grub")
        && kernels_mount(v).is_some_and(|(_, device)| device == src)
}

/// Whether PATH, a file on an ESP, is a rEFInd EFI driver for the filesystem
/// type TY: `TY_ARCH.efi` (or `TY.efi`) in a `drivers...` directory
/// (`EFI/refind/drivers_x64/ext4_x64.efi`), case aside as FAT has it.
fn is_refind_driver(path: &str, ty: &str) -> bool {
    let path = path.to_ascii_lowercase();
    let Some((dir, file)) = path.rsplit_once('/') else {
        return false;
    };
    crate::boot::is_drivers_dir(dir)
        && file.strip_suffix(".efi").is_some_and(|stem| {
            stem == ty || stem.split_once('_').is_some_and(|(driver, _)| driver == ty)
        })
}

/// What the dump's ESP lists (`boot.esps[].contents`, `esp_inventory`'s) may
/// have left out of rEFInd's drivers, as (what the list does, the way out):
/// files of the `drivers*` directories in `truncated_drivers`, not listed
/// whole; or that isn't known, for a list of `ESP_INVENTORY_CAP` files or
/// more from a dump older than the `truncated` flag, or for one flagged
/// without the directories.  None when every `drivers*` directory is listed
/// whole, as far as the dump says.
fn refind_drivers_unlisted(v: &Value) -> Option<(String, &'static str)> {
    // autorewritten
    let cap = crate::boot::ESP_INVENTORY_CAP;
    let mut cut: Vec<&str> = Vec::new();
    for list in arr(v, &["boot", "esps"])
        .iter()
        .filter_map(|esp| esp.get("contents"))
    {
        let dirs = match list.get_bool("truncated") {
            Some(false) => continue,
            Some(true) => list.get_arr("truncated_drivers"),
            // A dump older than the flag walked EFI/ in name order and stopped
            // at the cap, so a large theme in EFI/BOOT could hide EFI/refind's
            // drivers.
            None if arr(list, &["files"]).len() < cap => continue,
            None => None,
        };
        // Cut short, and where isn't known: whatever the other lists say.
        let Some(dirs) = dirs else {
            return Some((
                format!(
                    "stops at {cap} files, and the bko-holt that made it didn't say what it left out"
                ),
                "dump the source again with this bko-holt, or restore without this --reformat",
            ));
        };
        cut.extend(dirs.iter().filter_map(Value::as_str));
    }
    (!cut.is_empty()).then(|| {
        (
            format!("leaves out files of {}", cut.join(", ")),
            "restore without this --reformat",
        )
    })
}

/// rEFInd and --reformat of the filesystem on SRC (type FROM) to TO, when
/// rEFInd reads the kernels from it (/boot on it, or no /boot of its own and
/// it holds /): it reads them through an EFI driver on the ESP, which the
/// restore brings back as it was, and it has none for XFS at all (audit
/// rewrite-3).  Err with the refusal: the ESPs the dump lists have a FROM
/// driver and no TO one, or no TO one listed and a `drivers*` directory not
/// listed whole (or maybe not, in a dump older than the `truncated` flag),
/// and no kernels on the ESP either way.  Ok with a note: the dump lists
/// no ESP's files, or the ESP has kernels of its own, or no FROM driver
/// either (rEFInd reads it some other way), so whether it reads TO isn't
/// known.
fn refind_reads(
    v: &Value,
    src: &str,
    from: &str,
    to: &str,
    what: &str,
) -> Result<Option<String>, String> {
    // autorewritten
    if v.str_at(&["boot", "loader", "name"]) != Some("refind") {
        return Ok(None);
    }
    let Some((kernels_at, _)) = kernels_mount(v).filter(|(_, device)| *device == src) else {
        return Ok(None);
    };
    let files: Vec<&str> = arr(v, &["boot", "esps"])
        .iter()
        .flat_map(|esp| arr(esp, &["contents", "files"]))
        .filter_map(|f| f.get_str("path"))
        .collect();
    let has_driver = |ty: &str| files.iter().any(|f| is_refind_driver(f, ty));
    if has_driver(to) {
        return Ok(None);
    }
    if files.is_empty() {
        return Ok(Some(format!(
            "{what}: rEFInd reads the kernels from it through an EFI driver on the ESP, which comes back as it was, and the dump doesn't list the ESP's files: unless the ESP has a {to} driver (EFI/refind/drivers_*/; rEFInd has none for XFS), the restored system won't boot"
        )));
    }
    // Kernels on the ESP itself (a hook's copies, unified kernel images):
    // rEFInd may boot those, which no driver reads; said, not refused.
    if files.iter().any(|f| crate::boot::is_esp_kernel(f)) {
        return Ok(Some(format!(
            "{what}: rEFInd may read the kernels from it, and the ESP has no {to} driver (EFI/refind/drivers_*/; rEFInd has none for XFS); the ESP holds kernels of its own, which rEFInd boots without one: if it boots the ones on {kernels_at} instead, the restored system won't boot"
        )));
    }
    let never = if to == "xfs" {
        " (rEFInd has none for XFS)"
    } else {
        ""
    };
    if has_driver(from) {
        return Err(format!(
            "{what}: rEFInd reads the kernels from it with the ESP's {from} driver, and the ESP has no {to} driver{never}, so it wouldn't find them"
        ));
    }
    // A drivers directory the dump didn't list whole: whether it has a
    // FROM driver and no TO one isn't known, and that unknown refuses
    // (audit list A item 13).
    if let Some((why, way_out)) = refind_drivers_unlisted(v) {
        return Err(format!(
            "{what}: rEFInd reads the kernels from it through an EFI driver on the ESP, and the dump's list of the ESP's files {why}, so whether the ESP has a driver for {from} and none for {to} isn't known{never}; {way_out}"
        ));
    }
    Ok(Some(format!(
        "{what}: rEFInd reads the kernels from it, and the ESP has no {from} driver and no {to} driver (EFI/refind/drivers_*/), so how it reads them isn't known: if it is through a driver, the restored system won't boot"
    )))
}

/// What finds a system's own part of a layout: Some on that system.
type Of = fn(&Value) -> Option<&Value>;

/// The systems whose own tools write their fstab and boot configuration, by
/// what tells each, in the order they are asked; the store systems
/// (`store::system`: NixOS, Guix) come after them.  Their boot stages aren't
/// the one that runs `bko-holt rewrite`, and each keeps what names its
/// filesystems elsewhere: ostree's and `ABRoot`'s own configuration, NixOS's
/// and Guix's in the store.
const OWN_TOOLS: [(Of, &str); 11] = [
    (deepin::of, "deepin"),
    (nitrux::of, "Nitrux"),
    (ostree::of, "an ostree system"),
    (abroot::of, "an ABRoot system"),
    (kdelinux::of, "KDE Linux"),
    (gnomeos::of, "GNOME OS"),
    (steamos_id, "SteamOS"),
    (tinyhat::of, "Tiny Hat"),
    (puppy::of, "Puppy Linux"),
    (zimaos::of, "ZimaOS"),
    (easyos::of, "EasyOS"),
];

/// V's os-release ID, when it is `SteamOS`'s.
fn steamos_id(v: &Value) -> Option<&Value> {
    v.at(&["os", "id"])
        .filter(|id| id.as_str() == Some(crate::steamos::OS_ID))
}

/// Why --reformat can't be done on layout V at all: one it edited already,
/// a source that isn't Linux, or one whose own tools write its fstab and
/// boot configuration.
fn layout_refusal(v: &Value) -> Option<Problem> {
    // autorewritten
    if v.get("load_reformat").is_some() {
        let text = "this layout was edited by --reformat already; give the dump itself";
        return Some(refused("edited", None, None, text.into()));
    }
    if crate::other::Family::of_layout(v).is_some() {
        let text = "--reformat is for Linux sources only";
        return Some(refused("not_linux", None, None, text.into()));
    }
    let own = OWN_TOOLS.iter().find(|(of, _)| of(v).is_some());
    let system = own.map(|(_, name)| *name).or_else(|| {
        let store = crate::store::system(v.str_at(&["os", "id"]))?;
        Some(store.name)
    })?;
    let text = format!(
        "--reformat isn't built for {system}: its fstab and boot configuration come from its own tools, which load's boot stage doesn't rewrite"
    );
    Some(refused("own_tools", None, None, text))
}

/// Why / can't be made another type on layout V for what boots it (WHAT,
/// the --reformat): its LILO or ELILO (`append_refusal`), or its Slackware
/// initrd (`initrd_refusal`).
fn root_boot_refusal(v: &Value, what: &str) -> Option<String> {
    append_refusal(v, what).or_else(|| initrd_refusal(v, what))
}

/// A LILO or ELILO append= that gives the kernel the root's type or options
/// (rootfstype=, Slackware's init's rootfs=, rootflags=), which load doesn't
/// rewrite in lilo.conf or elilo.conf.
fn append_refusal(v: &Value, what: &str) -> Option<String> {
    // autorewritten
    let lilo = v.at(&["boot", "lilo"]).map(|c| (c, "lilo.conf"));
    let elilo = arr(v, &["boot", "elilo", "configs"]).iter();
    let elilo = elilo.map(|c| (c, "elilo.conf"));
    lilo.into_iter().chain(elilo).find_map(|(config, name)| {
        // The global ones, then each image's.
        let word = std::iter::once(config)
            .chain(arr(config, &["images"]))
            .flat_map(|x| [x.get_str("append"), x.get_str("addappend")])
            .flatten()
            .flat_map(str::split_whitespace)
            .find(|word| {
                ["rootfstype=", "rootfs=", "rootflags="]
                    .iter()
                    .any(|option| word.starts_with(option))
            })?;
        let conf = config.get_str("conf").unwrap_or(name);
        Some(format!("{what}: {conf}'s append= gives the kernel {word}, for the old type, and bko-holt load doesn't rewrite lilo.conf or elilo.conf; take it out there and back up again"))
    })
}

/// A Slackware initrd that load can't make again for the new type
/// (docs/design/slackware.md).
fn initrd_refusal(v: &Value, what: &str) -> Option<String> {
    // autorewritten
    let initramfs = v.at(&["boot", "initramfs"])?;
    match initramfs.get_str("generator")? {
        "mkinitrd" => mkinitrd_refusal(initramfs).map(|why| {
            format!("{what}: Slackware's initrd has to be made again for the new type, and {why}")
        }),
        "geninitrd" => geninitrd_refusal(initramfs).map(|why| {
            format!("{what}: geninitrd's initrd images have to be made again for the new type, and {why}")
        }),
        _ => None,
    }
}

/// What `mkinitrd -F` and geninitrd's GENERATOR=mkinitrd read.
const MKINITRD_CONF: &str = "/etc/mkinitrd.conf, whose ROOTFS and MODULE_LIST name the old type and which bko-holt load doesn't rewrite";

/// Why load can't run 15.0's mkinitrd again: it is replayed from the
/// source's /boot/initrd-tree/command_line with -f and -m for the new type
/// (commands.rs `mkinitrd_cmd`), and /etc/mkinitrd.conf's ROOTFS and
/// `MODULE_LIST`, which `mkinitrd -F` reads, aren't rewritten.
fn mkinitrd_refusal(initramfs: &Value) -> Option<String> {
    // autorewritten
    let command = initramfs.str_at(&["mkinitrd", "command_line"]);
    let mut words = command.unwrap_or_default().split_whitespace();
    let Some(program) = words.next() else {
        return Some(format!(
            "there's no /boot/initrd-tree/command_line to make it by: mkinitrd -F would read {MKINITRD_CONF}"
        ));
    };
    if program.rsplit('/').next() != Some("mkinitrd") {
        return Some("/boot/initrd-tree/command_line isn't a mkinitrd command".into());
    }
    if words.any(|word| word == "-F") {
        return Some(format!("its command (mkinitrd -F) reads {MKINITRD_CONF}"));
    }
    arr(initramfs, &["mkinitrd", "kernels"])
        .is_empty()
        .then(|| "no kernel has /lib/modules to make it for".into())
}

/// Why load can't run -current's geninitrd again: it is run as its
/// `mkinitrd_command_generator.sh`, which probes the new filesystem itself,
/// and not by mkinitrd.conf or an override script.
fn geninitrd_refusal(initramfs: &Value) -> Option<String> {
    // autorewritten
    let why = match initramfs.str_at(&["geninitrd", "runs"]) {
        Some("mkinitrd_command_generator.sh") => return None,
        Some("mkinitrd") => format!("its GENERATOR=mkinitrd reads {MKINITRD_CONF}"),
        Some("override") => {
            "it runs a GENINITRD_OVERRIDE_SCRIPT, which bko-holt load doesn't run".into()
        }
        other => {
            let generator = other.unwrap_or("unknown");
            format!("its generator ({generator}) isn't one bko-holt load runs")
        }
    };
    Some(why)
}

/// One `--reformat MOUNT=TO`.
#[derive(Debug)]
struct Asked<'a> {
    mount: &'a str,
    to: &'a str,
    /// The option as given: what every text about it starts with.
    what: &'a str,
}

/// The filesystem a --reformat names, as the layout has it.
#[derive(Debug)]
struct Named<'a> {
    /// Its fstab entry.
    entry: &'a Value,
    /// Its source device.
    src: &'a str,
    /// The device's content (the filesystem's probe).
    content: &'a Value,
    from: &'a str,
    uuid: &'a str,
    /// The storage.btrfs entry of its UUID, null without one.
    fs: &'a Value,
}

/// The filesystem ASKED names, or why it can't be reformatted: no fstab
/// entry, no filesystem, a type it doesn't convert or the same one, no UUID,
/// reformatted twice (CHANGES so far), a btrfs on more than one device or
/// whose fsid another btrfs has.
fn validate_entry<'a>(
    v: &'a Value,
    changes: &[Change],
    asked: &Asked<'_>,
) -> Result<Named<'a>, Problem> {
    // autorewritten
    let &Asked { mount, to, what } = asked;
    // By `refused`'s own name, here and below: codes.rs's test
    // every_reason_given_is_listed finds the reasons in this file by its calls.
    let refused = |reason: &str, text: String| refused(reason, Some(mount), Some(to), text);

    let entry = arr(v, &["storage", "fstab"])
        .iter()
        .find(|e| e.get_str("file") == Some(mount) && e.get_str("type") != Some("swap"))
        .ok_or_else(|| refused("other", format!("{what}: no fstab entry mounts {mount}")))?;
    let src = entry.get_str("resolves_to").ok_or_else(|| {
        refused(
            "other",
            format!("{what}: fstab's {mount} isn't on the layout's disks"),
        )
    })?;
    let content = find_device(v, src)
        .and_then(|d| d.get("content"))
        .filter(|c| !c.is_null())
        .ok_or_else(|| {
            refused(
                "other",
                format!("{what}: {src} has no filesystem in the layout"),
            )
        })?;
    let from = content.get_str("type").unwrap_or_default();
    if !TYPES.contains(&from) {
        return Err(refused(
            "not_convertible",
            format!("{what}: {mount} is {from} on {src}; --reformat converts ext4, XFS and btrfs"),
        ));
    }
    if from == to {
        return Err(refused(
            "same_type",
            format!("{what}: {mount} is {from} already"),
        ));
    }
    let uuid = content.get_str("uuid").ok_or_else(|| {
        refused(
            "no_uuid",
            format!("{what}: {src}'s filesystem has no UUID in the layout"),
        )
    })?;
    if changes.iter().any(|c| c.src == src) {
        return Err(refused(
            "twice",
            format!("{what}: {src} is reformatted twice"),
        ));
    }

    let mut of_uuid = arr(v, &["storage", "btrfs"])
        .iter()
        .filter(|f| f.get_str("uuid") == Some(uuid));
    let fs = of_uuid.next().unwrap_or(&Value::Null);
    if from == "btrfs" {
        // Two filesystems of one fsid (a clone) have an entry each: `apply`
        // takes an entry out by its fsid, so a change would drop both, and with
        // them the plan's refusal of the pair.
        if of_uuid.next().is_some() {
            return Err(refused(
                "multi_device",
                format!(
                    "{what}: two separate btrfs filesystems have the fsid {uuid}; --reformat takes a btrfs whose fsid is its own"
                ),
            ));
        }
        // (The seeds it is built on with them.)
        let on = arr(fs, &["devices"]).len() + arr(fs, &["seeds"]).len();
        if on > 1 {
            return Err(refused(
                "multi_device",
                format!("{what}: btrfs {uuid} is on {on} devices; --reformat takes a btrfs on one"),
            ));
        }
    }
    Ok(Named {
        entry,
        src,
        content,
        from,
        uuid,
        fs,
    })
}

/// N's mounts, by fstab's entries of its device.
#[derive(Debug)]
struct Folds {
    /// Its other mount points, each to be a directory of MOUNT.
    folded: Vec<String>,
    /// The subvolumes mounted: MOUNT's, then the folded ones'.
    mounted_subs: Vec<String>,
    /// Every mount of it, MOUNT's included, as shared.rs takes them.
    mounts: Vec<Mount>,
    /// `Change::fstab_type` and `specs`.
    fstab_type: String,
    specs: Vec<String>,
}

/// N's mounts (Folds), or a problem for each that isn't under MOUNT: every
/// other mount of the same filesystem becomes a directory of this one, so
/// each must be under it.  And one for each mount point whose entry the boot
/// stage (`rewrite::fstab`) wouldn't find by its type.
fn fold_mounts(v: &Value, n: &Named<'_>, asked: &Asked<'_>) -> Result<Folds, Problems> {
    // autorewritten
    let &Asked { mount, to, what } = asked;
    let refused = |reason: &str, text: String| refused(reason, Some(mount), Some(to), text);
    let &Named { src, from, .. } = n;
    let subvolume_of =
        |e: &Value| mounted_subvolume(e.get_str("options").unwrap_or_default(), n.fs);

    let mut problems = Problems::new();
    let mut folded: Vec<String> = Vec::new();
    let mut mounted_subs = vec![subvolume_of(n.entry)];
    let mut mounts: Vec<Mount> = Vec::new();
    let mut specs: Vec<String> = Vec::new();
    // Each entry's mount point and type.
    let mut types: Vec<(&str, &str)> = Vec::new();
    for e in arr(v, &["storage", "fstab"])
        .iter()
        .filter(|e| e.get_str("resolves_to") == Some(src) && e.get_str("type") != Some("swap"))
    {
        let file = e.get_str("file").unwrap_or_default();
        let subvol = subvolume_of(e);
        types.push((file, e.get_str("type").unwrap_or(from)));
        specs.push(s(e, "spec").unwrap_or_default());
        mounts.push(Mount {
            target: file.to_string(),
            subvol: subvol.clone(),
        });
        if file == mount {
            continue;
        }
        if under(file, mount) {
            folded.push(file.to_string());
            mounted_subs.push(subvol);
        } else {
            problems.push(refused("mounted_elsewhere", format!("{what}: the same filesystem is mounted at {file} too, which isn't under {mount}; name the mount point that holds the others")));
        }
    }

    // Whether every spec is as fstab has it (not where bytes in it aren't
    // UTF-8): the boot stage goes by them all, where it finds one by `auto`.
    let is_told = !specs.iter().any(|spec| spec.contains('\u{fffd}'));
    // The type FILE's entry is found by: the old one, else one mount finds
    // it by.  MOUNT's may have the new one already, where there is nothing
    // to fold.  Err with the type it has, where it isn't found.
    let found_by = |file: &str| {
        let of_file = || {
            types
                .iter()
                .filter(|(at, _)| *at == file)
                .map(|(_, ty)| *ty)
        };
        of_file()
            .find(|ty| *ty == from)
            .or_else(|| of_file().find(|ty| is_told && finds(ty, from)))
            .or_else(|| of_file().find(|ty| folded.is_empty() && *ty == to))
            .ok_or_else(|| of_file().next().unwrap_or_default())
    };
    for file in std::iter::once(mount).chain(folded.iter().map(String::as_str)) {
        if let Err(ty) = found_by(file) {
            problems.push(refused("other", format!("{what}: fstab mounts {file} as {ty}, but {src} holds {from}; make that {from} on the source and back up again")));
        }
    }
    match found_by(mount) {
        Ok(ty) if problems.is_empty() => Ok(Folds {
            fstab_type: fstab_type(ty, from, to),
            folded,
            mounted_subs,
            mounts,
            specs,
        }),
        _ => Err(problems),
    }
}

/// N's mounts (MOUNTS, by fstab) as the backup was read from them
/// (`unlisted::as_read`).  For each subvolume that an older dump didn't list, a
/// note in R, and where its files are restored instead among R's mount points.
fn mounts_read(
    v: &Value,
    n: &Named<'_>,
    what: &str,
    mounts: &[Mount],
    others: &[String],
    r: &mut Reformat,
) -> Vec<Mount> {
    // autorewritten
    let (mounts, unread) = super::unlisted::as_read(v, &[n.src], mounts, others);
    for u in unread.iter().filter(|u| !u.bare().is_empty()) {
        let Some(from) = &u.from else {
            r.notes.push(format!("{what}: {}", u.lost()));
            continue;
        };
        r.notes.push(format!(
            "{what}: {}: the backup has its files under {from}, and there they are restored; move them to {} afterwards",
            u.text(),
            u.bare().join(" and ")
        ));
        r.mount_points.push(from.clone());
    }
    mounts
}

/// What becomes of the subvolumes in N's storage.btrfs entry: `Change`'s
/// fields of the same names.
#[derive(Debug, Default)]
struct Subvolumes {
    unmounted: Vec<String>,
    hidden: Vec<shared::Hidden>,
    nested: Vec<String>,
    snapshots: Vec<(String, String)>,
    aliases: Vec<String>,
}

/// N's subvolumes: those mounted (`MOUNTED_SUBS`) are gone into directories,
/// those below a mount the backup holds there, and the others it doesn't
/// hold.  A snapshot below a mount is left out of the restore, as is a
/// mounted subvolume seen again below another mount (shared.rs).  MOUNTS:
/// N's; OTHERS: every mount point the backup read, as another filesystem
/// mounted at or above a path covers it: the backup holds that one's files
/// there (audit meta-1).
fn classify_subvolumes(
    n: &Named<'_>,
    mounted_subs: &[String],
    mounts: &[Mount],
    others: &[String],
) -> Subvolumes {
    // autorewritten
    let listed = || {
        arr(n.fs, &["subvolumes"])
            .iter()
            .filter_map(|sub| Some((listed_path(sub)?, sub)))
    };
    let uuids: HashSet<&str> = listed()
        .filter_map(|(_, sub)| sub.get_str("uuid"))
        .collect();
    let mut subs = Subvolumes::default();
    for (path, sub) in listed() {
        if mounted_subs.iter().any(|m| m == path) {
            continue;
        }
        let Some(in_backup) = shared::backup_path(mounts, others, path) else {
            // Though it may lie below a mount: another covers it there (the
            // plan's note says which).
            subs.hidden.extend(shared::hidden(mounts, others, path));
            subs.unmounted.push(path.to_string());
            continue;
        };
        let is_snapshot = shared::snapper_slot(path).is_some()
            || sub
                .get_str("parent_uuid")
                .is_some_and(|p| uuids.contains(p));
        if is_snapshot {
            subs.snapshots.push((path.to_string(), in_backup));
        } else {
            subs.nested.push(path.to_string());
        }
    }
    if n.from == "btrfs" {
        subs.aliases = shared::aliases(mounts, others);
    }
    subs
}

/// The features a new filesystem gets.
#[derive(Debug)]
struct FeatureSet {
    /// `Change`'s fields of the same names.
    features: Vec<String>,
    compat_ro: Vec<String>,
    features_from: String,
}

/// The features a new TO filesystem gets, for the oldest installed kernel
/// KV, the source's `TOOL_VERSION` of TO's tools, and whether GRUB READS it;
/// Err, the refusal's text, for a kernel older than mkfs.xfs's oldest
/// profile.
fn features_for(
    to: &str,
    kv: (u32, u32),
    tool_version: Option<(u32, u32)>,
    reads: bool,
    what: &str,
) -> Result<FeatureSet, String> {
    // autorewritten
    let strings = |names: &[&str]| names.iter().map(ToString::to_string).collect::<Vec<_>>();
    let kernel = format!("{}.{}", kv.0, kv.1);
    let (features, features_from) = match to {
        "xfs" => {
            let newest = XFS_PROFILES.iter().rev().find(|(since, _)| *since <= kv);
            let Some(((a, b), profile)) = newest else {
                return Err(format!(
                    "{what}: the oldest installed kernel, {kernel}, is older than mkfs.xfs's oldest profile (4.19)"
                ));
            };
            let from =
                format!("mkfs.xfs's lts_{a}.{b} profile (the oldest installed kernel is {kernel})");
            (strings(profile), from)
        }
        "ext4" => {
            let mut features = strings(&EXT4_BASE);
            if tool_version.is_some_and(|t| t >= (1, 47)) && kv >= (5, 15) {
                features.push("orphan_file".into());
                // GRUB before 2.12 refuses metadata_csum_seed.
                if !reads {
                    features.push("metadata_csum_seed".into());
                }
            }
            let from = match tool_version {
                Some((a, b)) => {
                    let grub = if reads { ", that GRUB reads" } else { "" };
                    format!("e2fsprogs {a}.{b}'s defaults, for a {kernel} kernel{grub}")
                }
                None => format!(
                    "e2fsprogs 1.43's defaults (its version isn't in the layout), for a {kernel} kernel"
                ),
            };
            (features, from)
        }
        _ => (
            strings(&["extended_iref", "skinny_metadata", "no_holes"]),
            format!("mkfs.btrfs's defaults, for a {kernel} kernel"),
        ),
    };
    // free_space_tree is a compat_ro feature, as the dump records it.
    let compat_ro = if to == "btrfs" && kv >= (4, 5) {
        strings(&["free_space_tree"])
    } else {
        Vec::new()
    };
    Ok(FeatureSet {
        features,
        compat_ro,
        features_from,
    })
}

/// `Change::label` and `label_was`: CONTENT's label, cut to TO's limit
/// between two characters, and, with a note, the old one when that is cut
/// short; None for no label.
fn new_label(
    content: &Value,
    to: &str,
    what: &str,
    notes: &mut Notes,
) -> (Option<String>, Option<String>) {
    // autorewritten
    let Some(label) = s(content, "label").filter(|l| !l.is_empty()) else {
        return (None, None);
    };
    let most_bytes = match to {
        "xfs" => 12,
        "ext4" => 16,
        _ => 255,
    };
    if label.len() <= most_bytes {
        return (Some(label), None);
    }
    let cut = label[..label.floor_char_boundary(most_bytes)].to_string();
    notes.push(format!(
        "{what}: the label {label:?} is cut to {cut:?}, {to}'s limit; what names it by its old label (fstab's LABEL= or /dev/disk/by-label/, root=LABEL=, a mount unit's What=) is made to name it by its UUID"
    ));
    (Some(cut), Some(label))
}

/// The swap files on ASKED's filesystem, on SRC: refused, each, when the
/// system hibernates into one (the file moves, and `resume_offset=` with it),
/// else noted.  Where the device of the mount holding one isn't known (a bind
/// mount), one under ASKED's mount counts as on it.
fn check_swap_files(
    v: &Value,
    asked: &Asked<'_>,
    src: &str,
    notes: &mut Notes,
) -> Result<(), Problems> {
    // autorewritten
    let &Asked { mount, to, what } = asked;
    let hibernates = v
        .at(&["boot", "cmdline", "storage", "resume_offset"])
        .is_some_and(|offset| !offset.is_null());
    let files: Vec<&str> = arr(v, &["storage", "swaps"])
        .iter()
        .filter(|sw| sw.get_str("type") == Some("file"))
        .filter_map(|sw| sw.get_str("file"))
        .filter(|file| {
            mount_holding(v, file).is_some_and(|(_, e)| match e.get_str("resolves_to") {
                Some(device) => device == src,
                None => under(file, mount),
            })
        })
        .collect();
    if hibernates && !files.is_empty() {
        let refusals = files.iter().map(|file| {
            refused("hibernation", Some(mount), Some(to), format!("{what}: the system hibernates into the swap file {file} on it, and resume_offset= would no longer match"))
        });
        return Err(refusals.collect());
    }
    // (Onto btrfs, change_notes says it's made again.)
    if to != "btrfs" {
        notes.extend(
            files
                .iter()
                .map(|file| format!("{what}: the swap file {file} is on it")),
        );
    }
    Ok(())
}

/// The change `--reformat MOUNT=TO` makes, or None, with its problems in
/// R, when it can't be made.  PACKAGES and KERNEL: the source's packages
/// and its oldest kernel.
fn one_change(
    v: &Value,
    r: &mut Reformat,
    packages: Option<&Value>,
    kernel: Option<(u32, u32)>,
    mount: &str,
    to: &str,
) -> Option<Change> {
    // autorewritten
    let what = &format!("--reformat {mount}={to}");
    let asked = Asked { mount, to, what };
    checked_change(v, r, packages, kernel, &asked)
        .map_err(|problems| r.problems.extend(problems))
        .ok()
}

/// `one_change`'s change, or its problems.  Its notes go into R as they come
/// up, so a refusal leaves those from before it there.
fn checked_change(
    v: &Value,
    r: &mut Reformat,
    packages: Option<&Value>,
    kernel: Option<(u32, u32)>,
    asked: &Asked<'_>,
) -> Result<Change, Problems> {
    // autorewritten
    let &Asked { mount, to, what } = asked;
    let refused = |reason: &str, text: String| {
        Problems::from(vec![refused(reason, Some(mount), Some(to), text)])
    };

    let n = validate_entry(v, &r.changes, asked).map_err(|p| Problems::from(vec![p]))?;
    let folds = fold_mounts(v, &n, asked)?;

    let others = shared::backup_mount_points(v);
    let mounts = mounts_read(v, &n, what, &folds.mounts, &others, r);
    let subs = classify_subvolumes(&n, &folds.mounted_subs, &mounts, &others);

    // What boots the system has to read the new type.
    let reads = loader_reads(v, n.src);
    if reads && to != "ext4" {
        return Err(refused(
            "grub_reads",
            format!("{what}: GRUB reads /boot from it; under GRUB, --reformat makes ext4 only"),
        ));
    }
    let note =
        refind_reads(v, n.src, n.from, to, what).map_err(|text| refused("refind_reads", text))?;
    r.notes.extend(note);
    if mount == "/"
        && let Some(text) = root_boot_refusal(v, what)
    {
        return Err(refused("other", text));
    }

    // The new type's tools on the restored system (its fsck, repair).
    let tool = match to {
        "xfs" => "xfsprogs",
        "btrfs" => "btrfs-progs",
        _ => "e2fsprogs",
    };
    match packages {
        None => r.notes.push(format!("{what}: the layout doesn't list the source's packages, so whether it has {tool} isn't known")),
        Some(p) if p.get(tool).is_none_or(Value::is_null) => {
            return Err(refused("no_fsck", format!("{what}: the source doesn't have {tool} installed; install it there and back up again, or the restored system has no fsck or repair for {to}")));
        }
        Some(_) => {}
    }
    let tool_version = packages
        .and_then(|p| p.get_str(tool))
        .and_then(package_version);
    let kernel = kernel.ok_or_else(|| {
        refused("old_kernel", format!("{what}: the layout lists no installed kernel, so the {to} features it can mount aren't known"))
    })?;
    let FeatureSet {
        features,
        compat_ro,
        features_from,
    } = features_for(to, kernel, tool_version, reads, what)
        .map_err(|text| refused("old_kernel", text))?;

    let (options, dropped) = generic_options(n.entry.get_str("options").unwrap_or_default());
    let (label, label_was) = new_label(n.content, to, what, &mut r.notes);
    check_swap_files(v, asked, n.src, &mut r.notes)?;

    Ok(Change {
        mount: mount.to_string(),
        src: n.src.to_string(),
        uuid: n.uuid.to_string(),
        from: n.from.to_string(),
        to: to.to_string(),
        label,
        label_was,
        folded: folds.folded,
        unmounted: subs.unmounted,
        hidden: subs.hidden,
        nested: subs.nested,
        snapshots: subs.snapshots,
        aliases: subs.aliases,
        features,
        compat_ro,
        features_from,
        fstab_type: folds.fstab_type,
        options,
        dropped,
        // Only ext4 has a check at boot, / first.
        passno: match (to, mount) {
            ("ext4", "/") => 1,
            ("ext4", _) => 2,
            _ => 0,
        },
        specs: folds.specs,
        other_specs: arr(v, &["storage", "fstab"])
            .iter()
            .filter(|e| e.get_str("resolves_to") != Some(n.src))
            .filter_map(|e| s(e, "spec"))
            .collect(),
        // `work_out` has it once every change is known.
        covering: Vec::new(),
    })
}

/// Fstab entry E's first four fields, as the dump has them, but its mount
/// point as the kernel names it (an older dump has it as written).
fn fields(e: &Value) -> [String; 4] {
    let [spec, file, ty, options] =
        ["spec", "file", "type", "options"].map(|k| s(e, k).unwrap_or_default());
    [spec, mount_point(&file), ty, options]
}

/// Fstab's entries for change C's folded mounts that name another filesystem
/// and are mounted by themselves at boot: with C's own gone, over the files
/// restored there, or holding the boot up for a disk that isn't there.  Of
/// C's old type only, and none on SRCS, the devices --reformat makes again (a
/// change sees to its own).  Nor where the source had another filesystem on
/// top: the backup's files there are that one's, and go back to it.
fn covering(v: &Value, c: &Change, srcs: &[String]) -> Vec<[String; 4]> {
    // autorewritten
    let folded: Vec<String> = c.folded.iter().map(|f| mount_point(f)).collect();
    let mounted_at_boot = |options: &str| {
        let has = |option: &str| options.split(',').any(|o| o == option);
        !has("noauto") || has("x-systemd.automount")
    };
    let own_on_top = |file: &str| {
        arr(v, &["storage", "mounts"])
            .iter()
            .rfind(|m| m.get_str("target") == Some(file))
            .is_none_or(|m| {
                m.get_str("device") == Some(c.src.as_str()) && m.get("alias_of").is_none()
            })
    };
    arr(v, &["storage", "fstab"])
        .iter()
        .filter(|e| s(e, "resolves_to").is_none_or(|dev| !srcs.contains(&dev)))
        .map(fields)
        .filter(|[_, file, ty, options]| {
            *ty == c.from && folded.contains(file) && mounted_at_boot(options) && own_on_top(file)
        })
        .collect()
}

/// The plan's notes on change C: what it becomes, then each fstab entry,
/// subvolume, snapshot and alias it touches, what doesn't come along, and
/// what boot rewrites.
fn change_notes(v: &Value, c: &Change, notes: &mut Notes) {
    // autorewritten
    let Change {
        mount,
        src,
        uuid,
        from,
        to,
        ..
    } = c;
    let label = c.label.as_ref();
    let label = label.map_or_else(String::new, |l| format!(", label {l:?}"));
    notes.push(
        Note::new(
            NoteCode::Reformat,
            format!(
                "reformat {src}: {from} {uuid} -> {to} (same UUID{label}); its features: {}",
                c.features_from
            ),
        )
        .with("mount", mount)
        .with("from", from)
        .with("to", to),
    );

    let dropped = if c.dropped.is_empty() {
        String::new()
    } else {
        format!("; {} dropped", c.dropped.join(","))
    };
    notes.push(format!(
        "fstab's {mount}: {} with {} (pass {}){dropped}",
        c.fstab_type, c.options, c.passno
    ));
    for f in &c.folded {
        notes.push(format!(
            "fstab's {f}: a directory of {mount} now (--reformat {mount}={to})"
        ));
    }
    for [spec, file, ty, _] in &c.covering {
        notes.push(format!("fstab's other line for {file} ({spec}, {ty}) goes too: at boot it would cover the files restored there, or stop the boot if its disk is missing"));
    }

    if !c.nested.is_empty() {
        notes.push(format!(
            "reformat {src}: subvolumes {} become plain directories",
            c.nested.join(", ")
        ));
    }
    for u in &c.unmounted {
        // Below a mount, but another covers its place there (audit
        // meta-1): the backup holds that one's files there.
        let why = match c.hidden.iter().find(|h| h.subvol == *u) {
            Some(shared::Hidden { by, path, at, .. }) => {
                format!("and the mount at {by} covers where it lies ({path}, below {at})")
            }
            None => "nor below a mount".to_string(),
        };
        notes.push(format!("reformat {src}: subvolume {u} isn't mounted, {why}, so it isn't in the backup; it isn't recreated"));
    }
    for (snapshot, at) in &c.snapshots {
        notes.push(format!("reformat {src}: snapshot {snapshot} isn't recreated: {to} has no btrfs snapshots, so the restore leaves out {at}"));
    }
    for alias in &c.aliases {
        notes.push(format!(
            "reformat {src}: {alias} is a mounted subvolume seen again; the restore leaves it out"
        ));
    }

    if from == "btrfs" {
        notes.push(format!("reformat {src}: chattr C and c and btrfs.* xattrs don't come along ({to} refuses them; rustic-bko warns in load.log)"));
    }
    if let Some(Value::Obj(block)) = grub_env_block(v, c) {
        let vars: Vec<String> = block
            .iter()
            .map(|(k, x)| format!("{k}={}", x.as_str().unwrap_or_default()))
            .collect();
        let vars = if vars.is_empty() {
            "no variables".to_string()
        } else {
            vars.join(" ")
        };
        notes.push(format!("reformat {src}: GRUB's environment block in btrfs's reserved area ({vars}) has no place on {to}: boot moves its variables into grubenv and takes out grubenv's env_block="));
    }
    if remakes_swapfiles(c) {
        for file in swap_files(v, c) {
            notes.push(format!("reformat {src}: the swap file {file} is made again, as btrfs swaps only on a file without copy-on-write: boot's rewrite empties it, sets chattr +C (no copy-on-write, so no compression), fallocates it to its restored size and runs mkswap with its UUID, label and page size, kept first in {}/rewrite so that a boot run again after a failed step makes it too; its owner, mode, xattrs and times stay", super::RUN_DIR));
        }
    }

    notes.push(if mount == "/" {
        "reformat: boot rewrites fstab and the kernel command lines (rootflags=, rootfstype=), then checks that the initramfs images it can list have the new type's module".to_string()
    } else {
        format!("reformat: boot rewrites fstab for {mount}")
    });
}

/// What --reformat changes, worked out from the source's layout, with its
/// storage.btrfs as load makes it (`layout::btrfs_load_makes`: a raw
/// snapshot's entry, a thin pool's own devices out), whether V is the dump
/// as read (load, rewrite) or a `Layout`'s (the --json plan's trials).
pub fn work_out(v: &Value, reformats: &[(String, String)]) -> Reformat {
    // autorewritten
    let mut r = Reformat::default();
    if reformats.is_empty() {
        return r;
    }
    let mut made = v.clone();
    super::layout::btrfs_load_makes(&mut made);
    let v = &made;
    r.mount_points = shared::backup_mount_points(v);
    if let Some(problem) = layout_refusal(v) {
        r.problems.push(problem);
        return r;
    }

    let packages = v.at(&["boot", "packages"]);
    let kernel = oldest_kernel(v);
    for (mount, to) in reformats {
        if let Some(c) = one_change(v, &mut r, packages, kernel, mount, to) {
            r.changes.push(c);
        }
    }
    // Only now is every device that is made again known.
    let srcs: Vec<String> = r.changes.iter().map(|c| c.src.clone()).collect();
    for c in &mut r.changes {
        c.covering = covering(v, c, &srcs);
        change_notes(v, c, &mut r.notes);
    }
    r
}

impl Reformat {
    /// The restore's exclusions, as --glob-file lines (`shared::Plan::globs`).
    pub fn restore_globs(&self) -> Vec<String> {
        // autorewritten
        let mut globs = Vec::new();
        for c in &self.changes {
            // A mount point below an alias, let through again after it
            // (`shared::alias_globs`): the restore stage puts `**` first.
            let mut mount_points = self.mount_points.clone();
            mount_points.push(c.mount.clone());
            mount_points.extend_from_slice(&c.folded);
            mount_points.sort();
            mount_points.dedup();
            for alias in &c.aliases {
                globs.extend(shared::alias_globs(alias, &mount_points));
            }
            // As `alias_globs` does, with each path literal: metacharacters
            // (`[`, `]`, `*`, `?`, `{`, `}`, `\`) aren't wildcards.
            for (_, at) in &c.snapshots {
                globs.push(format!("!{}/**", shared::glob_literal(at)));
            }
        }
        globs
    }
}

/// The new content of a reformatted device, of SIZE bytes.
fn content(c: &Change, size: Option<u64>) -> Value {
    // autorewritten
    let compat_ro = (c.to == "btrfs").then(|| c.compat_ro.clone());
    // mke2fs chooses all of an ext4's sizes, but 1.47.4 a wrong one for this.
    let has_orphan_file = c.to == "ext4" && c.features.iter().any(|f| f == "orphan_file");
    let orphan_blocks = size
        .filter(|_| has_orphan_file)
        .and_then(super::commands::new_ext_orphan_blocks);
    Obj::new()
        .set("type", &c.to)
        .set("usage", "filesystem")
        .set("uuid", &c.uuid)
        .set("label", c.label.clone())
        .set("features", c.features.clone())
        .set_some("compat_ro_features", compat_ro)
        .set_some("orphan_file_blocks", orphan_blocks)
        .set("reformatted_from", &c.from)
        .build()
}

/// The layout every stage works from: each change's device holds its new
/// filesystem, its btrfs entry is gone, its fstab entry is rewritten and its
/// folded mounts are out, `covering` too.  R's problems and notes go in as
/// `load_reformat.{problems,notes}`, for the plan, and what the dump has of
/// each filesystem it changes as `load_reformat.was` (`dumped_content`).  Its
/// storage.btrfs is as load makes it (`work_out`'s).
pub fn apply(mut v: Value, r: &Reformat) -> Value {
    // autorewritten
    super::layout::btrfs_load_makes(&mut v);
    let mut was = Obj::new();
    for c in &r.changes {
        for_each_device_mut(&mut v, |d| {
            if d.get_str("name") == Some(c.src.as_str()) {
                if let Some(old) = d.get("content") {
                    was.put(&c.src, old.clone());
                }
                d.put("content", content(c, d.get_u64("size_bytes")));
            }
        });
        if let Some(Value::Arr(btrfs)) = v.at_mut(&["storage", "btrfs"]) {
            btrfs.retain(|fs| fs.get_str("uuid") != Some(c.uuid.as_str()));
        }
        if let Some(Value::Arr(fstab)) = v.at_mut(&["storage", "fstab"]) {
            apply_to_fstab(fstab, c);
        }
    }
    // Problems and notes with their codes (codes::Coded::to_json), for the
    // plan to take back (commands.rs, build).
    v.put(
        "load_reformat",
        Obj::new()
            .set("problems", r.problems.to_json())
            .set("notes", r.notes.to_json())
            .set("restore_globs", r.restore_globs())
            .set("was", was),
    );
    v
}

/// `apply`'s change C to the layout's FSTAB.
fn apply_to_fstab(fstab: &mut Vec<Value>, c: &Change) {
    // autorewritten
    let is_own = |e: &Value| e.get_str("resolves_to") == Some(c.src.as_str());
    let is_folded = |e: &Value| {
        e.get_str("file")
            .is_some_and(|file| c.folded.iter().any(|f| f == file))
    };
    fstab.retain(|e| !(is_own(e) && is_folded(e) || c.covering.contains(&fields(e))));
    for e in fstab {
        if is_own(e) && e.get_str("file") == Some(c.mount.as_str()) {
            e.put("type", &c.to);
            e.put("options", &c.options);
            e.put("passno", Value::Int(c.passno.cast_signed()));
        }
    }
}

/// What the dump found on the device DEV of LAYOUT, which --reformat may have
/// edited: a disk has that until it is formatted, not what --reformat makes.
pub(crate) fn dumped_content<'a>(layout: &'a Layout, dev: &str) -> Option<&'a Value> {
    let was = layout.v.at(&["load_reformat", "was", dev]);
    was.or_else(|| layout.content(dev))
}

/// LAYOUT as the stages work from it with OPTS's --reformats: edited once
/// (`load::run` does it; `load_reformat` marks it done), else as it is.
pub fn edited(layout: &Layout, reformats: &[(String, String)]) -> Option<Layout> {
    if reformats.is_empty() || layout.v.get("load_reformat").is_some() {
        return None;
    }
    let r = work_out(&layout.v, reformats);
    Layout::from_json(apply(layout.v.clone(), &r)).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::json::parse;
    use crate::load::layout::{Layout, sample};
    use crate::load::shared::Hidden;

    const UUID: &str = "1b64a017-659b-4484-bf36-b97f639c3c35";
    /// What the second partition holds: `eos`'s btrfs, `split`'s /boot.
    const PART2: &str = "storage.disks.0.partitions.1.content";

    // --- The dumps --------------------------------------------------------

    fn json(text: &str) -> Value {
        parse(text).unwrap_or_else(|e| panic!("{e}: {text}"))
    }

    /// `EndeavourOS`'s: one btrfs, its subvolumes at /, /home, /var/cache and
    /// /var/log; @snapshots isn't mounted, and `portables` lies inside @.
    fn eos() -> Value {
        // autorewritten
        json(
            r#"{"format": "bko-holt", "schema": 1, "os": {"id": "endeavouros"},
  "storage": {
    "disks": [{"name": "nvme0n1", "partitions": [
      {"name": "nvme0n1p1", "number": 1, "content": {"type": "vfat", "uuid": "B9BB-8C26"}},
      {"name": "nvme0n1p2", "number": 2, "content": {"type": "btrfs", "uuid": "1b64a017-659b-4484-bf36-b97f639c3c35", "label": "endeavouros"}}]}],
    "btrfs": [{"uuid": "1b64a017-659b-4484-bf36-b97f639c3c35", "devices": ["nvme0n1p2"], "default_subvolume": {"id": 5},
               "subvolumes": [{"id": 256, "path": "<FS_TREE>/@"}, {"id": 257, "path": "<FS_TREE>/@home"}, {"id": 258, "path": "<FS_TREE>/@cache"},
                              {"id": 259, "path": "<FS_TREE>/@log"}, {"id": 260, "path": "@/var/lib/portables"}, {"id": 261, "path": "<FS_TREE>/@snapshots"}]}],
    "fstab": [
      {"spec": "UUID=B9BB-8C26", "file": "/efi", "type": "vfat", "options": "fmask=0137,dmask=0027", "passno": 2, "resolves_to": "nvme0n1p1"},
      {"spec": "UUID=1b64a017-659b-4484-bf36-b97f639c3c35", "file": "/", "type": "btrfs", "options": "subvol=/@,noatime,compress=zstd", "passno": 0, "resolves_to": "nvme0n1p2"},
      {"spec": "UUID=1b64a017-659b-4484-bf36-b97f639c3c35", "file": "/home", "type": "btrfs", "options": "subvol=/@home,noatime,compress=zstd", "passno": 0, "resolves_to": "nvme0n1p2"},
      {"spec": "UUID=1b64a017-659b-4484-bf36-b97f639c3c35", "file": "/var/cache", "type": "btrfs", "options": "subvol=/@cache,noatime,compress=zstd", "passno": 0, "resolves_to": "nvme0n1p2"},
      {"spec": "UUID=1b64a017-659b-4484-bf36-b97f639c3c35", "file": "/var/log", "type": "btrfs", "options": "subvol=/@log,noatime,compress=zstd", "passno": 0, "resolves_to": "nvme0n1p2"}
    ]},
  "boot": {"loader": {"name": "systemd-boot", "firmware": "uefi"},
           "kernels": {"installed": [{"version": "7.2.14-arch1-1"}, {"version": "6.18.60-1-lts"}]},
           "packages": {"xfsprogs": "7.2.1-1", "e2fsprogs": "1.47.4-1", "btrfs-progs": "7.3-1"}}}"#,
        )
    }

    /// One with a filesystem each for /, /boot and /data, booted by LOADER.
    fn split(loader: &str) -> Value {
        // autorewritten
        let v = json(
            r#"{"format": "bko-holt", "schema": 1, "os": {"id": "arch"},
  "storage": {
    "disks": [{"name": "sda", "partitions": [
      {"name": "sda1", "content": {"type": "vfat", "uuid": "ESP"}},
      {"name": "sda2", "content": {"type": "ext4", "uuid": "BOOT", "label": "boot"}},
      {"name": "sda3", "content": {"type": "xfs", "uuid": "ROOT", "label": "root"}},
      {"name": "sda4", "content": {"type": "ext4", "uuid": "DATA"}}]}],
    "fstab": [
      {"spec": "UUID=ROOT", "file": "/", "type": "xfs", "options": "defaults", "resolves_to": "sda3"},
      {"spec": "UUID=BOOT", "file": "/boot", "type": "ext4", "options": "defaults", "resolves_to": "sda2"},
      {"spec": "UUID=DATA", "file": "/data", "type": "ext4", "options": "discard,nofail", "resolves_to": "sda4"}
    ]},
  "boot": {"loader": {}, "kernels": {"installed": [{"version": "6.12.1"}]},
           "packages": {"xfsprogs": "6.13", "e2fsprogs": "1.47.2", "btrfs-progs": "6.14"}}}"#,
        );
        set(&v, "boot.loader.name", loader)
    }

    /// What V has at PATH (keys and indexes, a dot between them), null for
    /// nothing.
    fn at<'a>(v: &'a Value, path: &str) -> &'a Value {
        let steps: Vec<&str> = path.split('.').collect();
        v.at(&steps).unwrap_or(&Value::Null)
    }

    /// V with X at PATH, replaced or new.
    fn set(v: &Value, path: &str, x: impl Into<Value>) -> Value {
        let mut v = v.clone();
        let mut steps: Vec<&str> = path.split('.').collect();
        let last = steps.pop().unwrap();
        match v.at_mut(&steps).unwrap_or_else(|| panic!("no {path}")) {
            Value::Arr(a) => a[last.parse::<usize>().unwrap()] = x.into(),
            parent => parent.put(last, x),
        }
        v
    }

    /// V without the key or element at PATH.
    fn unset(v: &Value, path: &str) -> Value {
        // autorewritten
        let mut v = v.clone();
        let mut steps: Vec<&str> = path.split('.').collect();
        let last = steps.pop().unwrap();
        match v.at_mut(&steps).unwrap_or_else(|| panic!("no {path}")) {
            Value::Arr(a) => drop(a.remove(last.parse().unwrap())),
            Value::Obj(o) => {
                let before = o.len();
                o.retain(|(k, _)| k != last);
                assert_ne!(o.len(), before, "no {path}");
            }
            _ => panic!("nothing in {path}"),
        }
        v
    }

    /// V with XS (JSON) added to the array at PATH, which may not be there yet.
    fn add(v: &Value, path: &str, xs: &[impl AsRef<str>]) -> Value {
        let mut all = at(v, path).as_array().cloned().unwrap_or_default();
        all.extend(xs.iter().map(|x| json(x.as_ref())));
        set(v, path, all)
    }

    /// V with X (JSON) put first in the array at PATH.
    fn add_first(v: &Value, path: &str, x: &str) -> Value {
        let mut all = at(v, path).as_array().unwrap().clone();
        all.insert(0, json(x));
        set(v, path, all)
    }

    /// `eos` with SUBVOLUMES and fstab LINES of the btrfs (file, options) more.
    fn eos_with(subvolumes: &[&str], lines: &[(&str, &str)]) -> Value {
        let line = |(file, options): &(&str, &str)| {
            format!(
                r#"{{"spec": "UUID={UUID}", "file": "{file}", "type": "btrfs", "options": "{options}", "resolves_to": "nvme0n1p2"}}"#
            )
        };
        let lines: Vec<String> = lines.iter().map(line).collect();
        let v = add(&eos(), "storage.btrfs.0.subvolumes", subvolumes);
        add(&v, "storage.fstab", &lines)
    }

    // --- What is asked of them --------------------------------------------

    fn work(v: &Value, reformats: &[(&str, &str)]) -> Reformat {
        let owned = |(mount, to): &(&str, &str)| (mount.to_string(), to.to_string());
        work_out(v, &reformats.iter().map(owned).collect::<Vec<_>>())
    }

    /// `work` of `MOUNT=TO` alone, which nothing refuses.
    fn done(v: &Value, mount: &str, to: &str) -> Reformat {
        let r = work(v, &[(mount, to)]);
        assert!(r.problems.is_empty(), "{mount}={to}: {:?}", r.problems);
        assert_eq!(r.changes.len(), 1);
        r
    }

    fn change(v: &Value, mount: &str, to: &str) -> Change {
        done(v, mount, to).changes.remove(0)
    }

    /// What refuses `MOUNT=TO`, each (reason, text after `--reformat
    /// MOUNT=TO: `); every one is `reformat_refused` about that mount and type.
    fn refusals(v: &Value, mount: &str, to: &str) -> Vec<(String, String)> {
        // autorewritten
        let r = work(v, &[(mount, to)]);
        assert!(r.changes.is_empty(), "{mount}={to}: {:?}", r.changes);
        let start = format!("--reformat {mount}={to}: ");
        let refusal = |p: &Problem| {
            assert_eq!(p.code, ProblemCode::ReformatRefused);
            let keys: Vec<&str> = p.fields.iter().map(|(k, _)| k.as_str()).collect();
            assert_eq!(keys, ["mount", "type", "reason"]);
            assert_eq!(p.str_field("mount"), Some(mount));
            assert_eq!(p.str_field("type"), Some(to));
            let text = p.text.strip_prefix(&start);
            let text = text.unwrap_or_else(|| panic!("{}", p.text));
            (p.str_field("reason").unwrap().to_string(), text.to_string())
        };
        r.problems.iter().map(refusal).collect()
    }

    fn assert_refused(v: &Value, mount: &str, to: &str, reason: &str, text: &str) {
        let want = [(reason.to_string(), text.to_string())];
        assert_eq!(refusals(v, mount, to), want, "{mount}={to}");
    }

    fn strings(all: &[&str]) -> Vec<String> {
        all.iter().map(ToString::to_string).collect()
    }

    /// TABLE's lines, each cut at its `|`s.
    fn rows<const N: usize>(table: &str) -> impl Iterator<Item = [&str; N]> {
        table.trim_matches('\n').trim_end().lines().map(|line| {
            let cells: Vec<&str> = line.split('|').map(str::trim).collect();
            cells.try_into().unwrap_or_else(|_| panic!("{line}"))
        })
    }

    // --- The change and what is on it -------------------------------------

    #[test]
    #[cfg(debug_assertions)]
    #[should_panic(expected = "none: not in codes::REFORMAT_REASONS")]
    fn a_reason_must_be_in_the_table() {
        let reason = "none";
        refused(reason, None, None, String::new());
    }

    #[test]
    fn versions() {
        // autorewritten
        for (text, kernel, package) in [
            ("6.18.60-1-lts", Some((6, 18)), Some((6, 18))),
            ("1.47.4-1", Some((1, 47)), Some((1, 47))),
            // A package's epoch isn't its version.
            ("1:1.47.2-3", Some((1, 1)), Some((1, 47))),
            ("1:2:3.4", Some((1, 2)), Some((2, 3))),
            ("2:6", Some((2, 6)), None),
            ("6", None, None),
            ("", None, None),
            ("linux-6.1", None, None),
        ] {
            assert_eq!(kernel_version(text), kernel, "{text}");
            assert_eq!(package_version(text), package, "{text}");
        }
    }

    /// The oldest of those installed and the one that ran, which is all an
    /// Arch dump has; by number, not by text.
    #[test]
    fn the_oldest_kernel_is_of_those_installed_and_the_one_that_ran() {
        // autorewritten
        let two = r#"[{"version": "6.10.1"}, {"version": "6.9.2"}]"#;
        let odd = r#"[{"version": "linux"}, {"version": 5}, {}]"#;
        for (installed, ran, want) in [
            (two, "null", Some((6, 9))),
            (two, r#""5.4.0-generic""#, Some((5, 4))),
            (two, r#""7.0.1""#, Some((6, 9))),
            ("[]", r#""6.12.1-arch1-1""#, Some((6, 12))),
            (odd, r#""6.1.0""#, Some((6, 1))),
            ("[]", "null", None),
            ("{}", "6", None),
        ] {
            let v = json(&format!(
                r#"{{"boot": {{"kernels": {{"installed": {installed}}}}}, "os": {{"kernel_release": {ran}}}}}"#
            ));
            assert_eq!(oldest_kernel(&v), want, "{installed} {ran}");
        }
        assert_eq!(oldest_kernel(&Value::Null), None);
    }

    #[test]
    fn under_a_directory() {
        for (path, top) in [("/", "/"), ("/a", "/"), ("/home", "/home")] {
            assert!(under(path, top), "{path} under {top}");
        }
        assert!(under("/home/a", "/home"));
        for path in ["/homes", "/", "/a/home", "/a/home/b"] {
            assert!(!under(path, "/home"), "{path}");
        }
    }

    /// GRUB's environment block in a btrfs's reserved area (Leap 16's,
    /// `AnduinOS`'s, `BigLinux`'s GRUB): there for a btrfs that had one.
    #[test]
    fn grub_env_block_of_a_btrfs_that_had_one() {
        // autorewritten
        let at = format!("{PART2}.grub_env_block");
        let v = set(&eos(), &at, json(r#"{"next_entry": "1"}"#));
        let c = change(&v, "/", "ext4");
        let block = |v: &Value, c: &Change| grub_env_block(v, c).map(|b| b.compact());
        assert_eq!(block(&v, &c).as_deref(), Some(r#"{"next_entry":"1"}"#));
        assert_eq!(block(&eos(), &c), None);
        assert_eq!(block(&set(&v, &at, "next_entry=1"), &c), None);
        let (mut gone, mut ext4) = (c.clone(), c);
        gone.src = "sdz".into();
        ext4.from = "ext4".into();
        assert_eq!((block(&v, &gone), block(&v, &ext4)), (None, None));
    }

    /// By the longest mount above a path: / and what it folds, not the ESP.
    #[test]
    fn holds_the_paths_of_its_mounts() {
        // autorewritten
        let v = eos();
        let mut c = change(&v, "/", "ext4");
        for path in ["/", "/boot/grub/grubenv", "/home", "/var/log/x", "/efis"] {
            assert!(holds(&v, &c, path), "{path}");
        }
        assert!(!holds(&v, &c, "/efi") && !holds(&v, &c, "/efi/grub/grubenv"));
        // Not a filesystem below one it folds, nor anything without a mount.
        let v = set(&v, "storage.fstab.0.file", "/home/efi");
        assert!(!holds(&v, &c, "/home/efi/x") && holds(&v, &c, "/home/x"));
        assert!(!holds(&Value::Null, &c, "/x"));
        // What isn't a path is no mount.
        for mount in ["", "a/b"] {
            c.mount = mount.into();
            let v = set(
                &v,
                "storage.fstab",
                json(&format!(r#"[{{"file": "{mount}"}}]"#)),
            );
            assert!(!holds(&v, &c, &format!("{mount}/x")), "{mount}");
        }
    }

    /// Those swapped on, then fstab's that name a file, each once.
    #[test]
    fn swap_files_on_it() {
        // autorewritten
        let swaps = [
            r#"{"file": "/home/swap", "type": "file"}"#,
            r#"{"file": "/efi/swap", "type": "file"}"#,
            r#"{"file": "/dev/sda9", "type": "partition"}"#,
            r#"{"type": "file"}"#,
            r#"{"file": "/var/log/swap", "type": "file"}"#,
        ];
        let lines = [
            r#"{"spec": "/swapfile", "file": "none", "type": "swap", "resolves_to": null}"#,
            r#"{"spec": "/var/log/swap", "file": "none", "type": "swap"}"#,
            r#"{"spec": "/home/swap", "file": "none", "type": "swap"}"#,
            r#"{"spec": "/dev/sda8", "file": "none", "type": "swap"}"#,
            r#"{"spec": "/on/a/device", "file": "none", "type": "swap", "resolves_to": "sda7"}"#,
            r#"{"spec": "LABEL=s/1", "file": "none", "type": "swap"}"#,
            r#"{"spec": "/bind", "file": "/bound", "type": "none"}"#,
            r#"{"spec": "/devswap", "file": "none", "type": "swap"}"#,
            r#"{"spec": "/home/dev/swap", "file": "none", "type": "swap"}"#,
        ];
        let v = add(&eos(), "storage.swaps", &swaps);
        let v = add(&v, "storage.fstab", &lines);
        let v = add_first(&v, "storage.fstab", r#"{"spec": "/first", "type": "swap"}"#);
        let want = [
            "/home/swap",
            "/var/log/swap",
            "/first",
            "/swapfile",
            "/devswap",
            "/home/dev/swap",
        ];
        assert_eq!(swap_files(&v, &change(&v, "/", "ext4")), want);
        // A swap line that has the file's path as its second field too.
        let line = r#"{"spec": "/swapfile", "file": "/swapfile", "type": "swap"}"#;
        let v = add(&split(""), "storage.fstab", &[line]);
        assert_eq!(swap_files(&v, &change(&v, "/", "btrfs")), ["/swapfile"]);
    }

    #[test]
    fn swap_files_are_made_again_onto_btrfs_only() {
        // autorewritten
        let mut c = change(&eos(), "/", "ext4");
        for (from, to, want) in [
            ("ext4", "btrfs", true),
            ("xfs", "btrfs", true),
            ("btrfs", "btrfs", false),
            ("btrfs", "ext4", false),
            ("ext4", "xfs", false),
        ] {
            (c.from, c.to) = (from.into(), to.into());
            assert_eq!(remakes_swapfiles(&c), want, "{from} -> {to}");
        }
    }

    // --- Paths and options ------------------------------------------------

    /// fstab's `subvol=` names the subvolume as libmount gives it to the
    /// kernel, its \040 a space (audit records-2).  5 is the top level's ID,
    /// whatever is listed by it; of two listed by one ID, the first counts.
    #[test]
    fn mounted_subvolume_by_path_by_id_and_by_default() {
        // autorewritten
        let fs = json(
            r#"{"default_subvolume": {"id": 257}, "subvolumes": [
                {"id": 256, "path": "<FS_TREE>/@"}, {"id": 257, "path": "/@/deep/"}, {"id": 258},
                {"id": 4, "path": "four"}, {"id": 5, "path": "five"}, {"id": 6, "path": "six"}, {"id": 256, "path": "@again"}]}"#,
        );
        for (options, want) in [
            ("defaults,subvol=/@VirtualBox\\040VMs", "@VirtualBox VMs"),
            ("subvol=@home", "@home"),
            ("subvol=/@home/", "@home"),
            ("subvol=/", ""),
            ("subvol=/@home,subvolid=256", "@home"),
            ("subvolid=256,noatime", "@"),
            ("subvolid=257", "@/deep"),
            ("subvolid=5", ""),
            // None, one that isn't a number, one that isn't listed or has no
            // path: the default.
            ("noatime", "@/deep"),
            ("", "@/deep"),
            ("subvolid=x", "@/deep"),
            ("subvolid=999", "@/deep"),
            ("subvolid=258", "@/deep"),
        ] {
            assert_eq!(mounted_subvolume(options, &fs), want, "{options}");
        }
        for (default, want) in [
            ("5", ""),
            ("4", "four"),
            ("6", "six"),
            ("256", "@"),
            ("999", ""),
            ("null", ""),
        ] {
            let fs = set(&fs, "default_subvolume.id", json(default));
            assert_eq!(mounted_subvolume("", &fs), want, "default {default}");
        }
        assert_eq!(mounted_subvolume("subvolid=256", &Value::Null), "");
    }

    /// The recorded options, which the rewritten fstab keeps, stay escaped
    /// (audit records-2).
    #[test]
    fn generic_options_keep_fstab_escapes() {
        let line = "UUID=x /a\\040b btrfs subvol=@a\\040b,comment=my\\040disk 0 0\n";
        let e = &crate::mounts::parse_fstab(line)[0];
        assert_eq!(e.file, "/a b");
        assert_eq!(mounted_subvolume(&e.options, &Value::Null), "@a b");
        let (kept, dropped) = generic_options(&e.options);
        assert_eq!(kept, "comment=my\\040disk");
        assert_eq!(dropped, ["subvol=@a\\040b"]);
    }

    /// OPTIONS | kept | dropped.  A comma in quotes is part of its option; a
    /// quote that isn't closed is taken with all that is after it.
    #[test]
    fn generic_options_are_kept_and_the_old_types_dropped() {
        // autorewritten
        let every = "defaults,ro,rw,noatime,relatime,strictatime,lazytime,nolazytime,nodiratime,diratime,nodev,dev,nosuid,suid,noexec,exec,nofail,noauto,auto,sync";
        assert_eq!(generic_options(every), (every.to_string(), Vec::new()));
        let table = r#"
            subvol=/@,noatime,compress=zstd,x-systemd.device-timeout=0 | noatime,x-systemd.device-timeout=0 | subvol=/@ compress=zstd
            subvol=@ | defaults | subvol=@
            | defaults |
            ,,ro, | ro |
            comment=a,comment,xx,RO,max-a,nocomment=b | comment=a | comment xx RO max-a nocomment=b
            x-a="b,c",subvol="/a,ro",noatime | x-a="b,c",noatime | subvol="/a,ro"
            discard,x-b="d,nofail | x-b="d,nofail | discard
            ro,discard,x-b="d,nofail | ro,x-b="d,nofail | discard
            ro,x-b="d,ro,discard=async | ro | x-b="d,ro,discard=async
        "#;
        for [options, kept, dropped] in rows(table) {
            let dropped = dropped.split_whitespace().map(str::to_string).collect();
            let want = (kept.to_string(), dropped);
            assert_eq!(generic_options(options), want, "{options}");
        }
    }

    #[test]
    fn types_of_an_fstab_entry() {
        // autorewritten
        for ty in ["ext4", "auto", "xfs,ext4", "xfs,auto"] {
            assert!(finds(ty, "ext4"), "{ty}");
        }
        for ty in ["xfs", "ext4dev", ""] {
            assert!(!finds(ty, "ext4"), "{ty}");
        }
        for (ty, want) in [
            ("ext4", "xfs"),
            ("auto", "auto"),
            ("ext4,auto", "xfs,auto"),
            ("ext4,xfs,vfat", "xfs,vfat"),
            ("xfs,ext4", "xfs"),
            ("vfat,vfat,ext4", "vfat,vfat,xfs"),
            ("", ""),
        ] {
            assert_eq!(fstab_type(ty, "ext4", "xfs"), want, "{ty}");
        }
    }

    /// Each of PATHS as `grub_path` has it on C's new filesystem.
    fn assert_grub_paths(v: &Value, c: &Change, relative: bool, paths: &[(&str, Option<&str>)]) {
        for (path, want) in paths {
            let got = grub_path(v, c, path, relative);
            assert_eq!(got.as_deref(), *want, "{path}, relative {relative}");
        }
    }

    /// GRUB's paths on the old btrfs, from its top level, as the new
    /// filesystem has them (the ESP stub's prefix=($root)'/@/boot/grub').
    #[test]
    fn grub_paths_out_of_the_subvolumes() {
        // autorewritten
        // / is fstab's first line.
        let v = unset(&eos(), "storage.fstab.0");
        let mut c = change(&v, "/", "ext4");
        let paths = [
            ("/@/boot/grub", Some("/boot/grub")),
            ("/@/boot/grub/grub.cfg", Some("/boot/grub/grub.cfg")),
            ("//@/boot", Some("/boot")),
            ("/@home/u/x", Some("/home/u/x")),
            ("/@log", Some("/var/log")),
            // A directory's slash stays, and the root is /.
            ("/@/boot/", Some("/boot/")),
            ("/@/boot//", Some("/boot/")),
            ("/@log/", Some("/var/log/")),
            ("/@", Some("/")),
            ("/@/", Some("/")),
            // A nested subvolume is a directory of its mount's.
            ("/@/var/lib/portables/p", Some("/var/lib/portables/p")),
            // The top level isn't mounted, nor @snapshots; @home's mount
            // hides @/home; and neither @homes nor boot/@home is in @home.
            ("/boot/grub", None),
            ("/", None),
            ("/@snapshots/1", None),
            ("/@/home/u", None),
            ("/@homes/u", None),
            ("/boot/@home/u", None),
            // Not from the top level.
            ("@/boot/grub", None),
            ("", None),
        ];
        assert_grub_paths(&v, &c, false, &paths);
        // btrfs_relative_path: from the default subvolume, the top level here.
        assert_grub_paths(&v, &c, true, &paths);
        // A mounted subvolume that the dump doesn't list is one all the same.
        let unlisted = set(&v, "storage.btrfs", json("[]"));
        assert_grub_paths(&unlisted, &c, false, &paths);

        // A swap line of the same device is no mount of it.
        let swap = r#"{"file": "/s", "type": "swap", "options": "subvol=/@snapshots", "resolves_to": "nvme0n1p2"}"#;
        let with_swap = add(&v, "storage.fstab", &[swap]);
        assert_grub_paths(&with_swap, &c, false, &[("/@snapshots/1", None)]);
        // From ext4 or XFS, nothing moves.
        c.from = "ext4".into();
        assert_grub_paths(&v, &c, false, &[("/@/boot/grub", None)]);
    }

    /// `btrfs_relative_path` with another default subvolume: PATH is from it.
    #[test]
    fn grub_paths_from_the_default_subvolume() {
        // autorewritten
        let lines = [
            ("/srv/p", "subvol=/@/var/lib/portables"),
            ("/mnt/top", "subvolid=5"),
        ];
        let v = eos_with(&[], &lines);
        let c = change(&v, "/", "ext4");
        let default = |id: u64| set(&v, "storage.btrfs.0.default_subvolume.id", id);
        let (root, home, snapshots) = (default(256), default(257), default(261));
        let paths = [
            ("/boot/grub2", None),
            ("/", None),
            ("/var/lib/portables/x", Some("/srv/p/x")),
        ];
        assert_grub_paths(&root, &c, true, &paths);
        assert_grub_paths(&root, &c, false, &[("/boot/grub2", None)]);
        let paths = [
            ("/grub", Some("/home/grub")),
            ("/", Some("/home")),
            ("//", Some("/home/")),
        ];
        assert_grub_paths(&home, &c, true, &paths);
        let paths = [("/", Some("/mnt/top/@snapshots"))];
        assert_grub_paths(&snapshots, &c, true, &paths);
    }

    /// The top level mounted beside the subvolumes (btrbk's subvolid=5 at
    /// /mnt/top): only a path in a subvolume is the old btrfs's; the new
    /// filesystem's /boot/grub, or the ESP's /EFI/..., is left as it is,
    /// so `grub_path` of its own answer is None.
    #[test]
    fn grub_paths_with_the_top_level_mounted() {
        // autorewritten
        let lines = [
            ("/mnt/top", "subvolid=5,noatime"),
            ("/srv/home", "subvol=/@home"),
        ];
        let first = r#"{"id": 255, "path": "/@first/"}"#;
        let v = add_first(&eos_with(&[], &lines), "storage.btrfs.0.subvolumes", first);
        let c = change(&v, "/", "ext4");
        assert_eq!(c.folded[3..], ["/mnt/top", "/srv/home"]);
        let paths = [
            ("/@/boot/grub", Some("/boot/grub")),
            // Of a subvolume's two mounts, the last.
            ("/@home/u", Some("/srv/home/u")),
            ("/boot/grub", None),
            ("/boot/grub/grub.cfg", None),
            ("/EFI/BOOT/fbx64.efi", None),
            ("/", None),
            // A subvolume only the top level's mount holds is there.
            ("/@snapshots/1", Some("/mnt/top/@snapshots/1")),
            ("/@first/x", Some("/mnt/top/@first/x")),
        ];
        assert_grub_paths(&v, &c, false, &paths);
        assert_grub_paths(&v, &c, true, &paths);
        // By the first btrfs entry of its UUID, among others.
        let twin = format!(r#"{{"uuid": "{UUID}"}}"#);
        let v = add_first(&v, "storage.btrfs", r#"{"uuid": "another"}"#);
        assert_grub_paths(&add(&v, "storage.btrfs", &[twin]), &c, false, &paths);
        // The top level at / (Void's subvol=/): nothing moves.
        let v = set(&eos(), "storage.fstab.1.options", "subvol=/,noatime");
        let c = change(&v, "/", "ext4");
        let paths = [("/boot/grub", None), ("/@log/x", Some("/var/log/x"))];
        assert_grub_paths(&v, &c, false, &paths);
    }

    /// Of a btrfs that isn't /'s, the paths are from its own root, the
    /// mount point off; what it has mounted elsewhere isn't on it.
    #[test]
    fn grub_paths_of_a_btrfs_below_the_root() {
        // autorewritten
        let v = unset(&eos(), "storage.fstab.1");
        let v = set(&v, "storage.fstab.1.file", "/data/home");
        let v = set(&v, "storage.fstab.2.file", "/data/cache");
        let v = set(&v, "storage.fstab.3.file", "/data");
        let c = change(&v, "/data", "ext4");
        let paths = [
            ("/@log/boot/grub", Some("/boot/grub")),
            ("/@log", Some("/")),
            ("/@cache/x", Some("/cache/x")),
            // Hidden below /data/home's mount.
            ("/@log/home/x", None),
            ("/@log/homes", Some("/homes")),
        ];
        assert_grub_paths(&v, &c, false, &paths);
        let elsewhere = set(&v, "storage.fstab.2.file", "/srv/cache");
        assert_grub_paths(&elsewhere, &c, false, &[("/@cache/x", None)]);
    }

    /// A line's subvol= or subvolid= in quotes, after another one, or before one
    /// from a quote on that isn't closed, is read as it is alone: @home is
    /// folded, not left out as mounted nowhere.
    #[test]
    fn quoted_and_repeated_subvol() {
        // autorewritten
        let with = |home: &str| {
            let options = format!("{home},noatime");
            let v = set(&eos(), "storage.fstab.2.options", options);
            let r = done(&v, "/", "xfs");
            let path = grub_path(&v, &r.changes[0], "/@home/grub", false);
            (r, path)
        };
        let want = with("subvol=/@home");
        assert_eq!(want.1.as_deref(), Some("/home/grub"));
        assert_eq!(want.0.changes[0].unmounted, ["@snapshots"]);
        for said in [
            r#"subvol="/@home""#,
            "subvol=/@,subvol=/@home",
            r#"subvolid="257""#,
            "subvolid=256,subvolid=257",
            r#"subvol=/@home,subvol="/@"#,
            r#"subvolid=257,x="a,subvolid=256"#,
        ] {
            assert_eq!(with(said), want, "{said}");
        }
    }

    // --- What refuses it --------------------------------------------------

    /// GRUB reads /boot, or / with no /boot of its own.
    #[test]
    fn grub_reads_the_filesystem_with_the_kernels() {
        // autorewritten
        let reads = |v: &Value| ["sda2", "sda3", "sda4"].map(|src| loader_reads(v, src));
        let grub = split("grub");
        assert_eq!(reads(&grub), [true, false, false]);
        let one = unset(&grub, "storage.fstab.1");
        assert_eq!(reads(&one), [false, true, false]);
        // A /boot on no known device is no filesystem of its own.
        let unknown = unset(&grub, "storage.fstab.1.resolves_to");
        assert_eq!(reads(&unknown), [false, true, false]);
        // The first line for it counts.
        let line = r#"{"file": "/boot", "resolves_to": "sda4"}"#;
        let twice = add(&grub, "storage.fstab", &[line]);
        assert_eq!(reads(&twice), [true, false, false]);
        // Nor is anything read where fstab has neither.
        let bare = set(&grub, "storage.fstab", json("[]"));
        let unknown = unset(&grub, "boot.loader");
        for v in [split("refind"), unknown, bare, Value::Null] {
            assert_eq!(reads(&v), [false; 3]);
        }

        // Debian 13's dump has /boot on an ext4 of its own too.
        let debian = json(&sample::bios_mbr());
        let text = "GRUB reads /boot from it; under GRUB, --reformat makes ext4 only";
        for to in ["xfs", "btrfs"] {
            assert_refused(&grub, "/boot", to, "grub_reads", text);
            assert_refused(&debian, "/boot", to, "grub_reads", text);
        }
        let seed = "metadata_csum_seed".to_string();
        assert!(change(&grub, "/", "ext4").features.contains(&seed));
    }

    /// `split("refind")`, its ESP's contents FILES and KEYS (JSON, `, "k": v`).
    fn refind(files: &[&str], keys: &str) -> Value {
        let file = |path: &&str| json(&format!(r#"{{"path": "{path}"}}"#));
        let files = Value::from(files.iter().map(file).collect::<Vec<_>>()).compact();
        let esps = format!(r#"[{{"contents": {{"files": {files}{keys}}}}}]"#);
        set(&split("refind"), "boot.esps", json(&esps))
    }

    /// `refind_reads` of V's SRC, an ext4, made TO.
    fn refind_says(v: &Value, src: &str, to: &str) -> Result<Option<String>, String> {
        refind_reads(v, src, "ext4", to, "W")
    }

    const REFIND: &str = "EFI/refind/refind_x64.efi";
    const EXT4_DRIVER: &str = "EFI/refind/drivers_x64/ext4_x64.efi";
    /// Keys of a list that leaves out drivers; what isn't a name says nothing.
    const CUT: &str = r#", "truncated": true, "truncated_drivers": ["EFI/BOOT/drivers", 1, "EFI/refind/drivers_x64"]"#;
    /// The note where the ESP has neither type's driver.
    const NEITHER: &str = "W: rEFInd reads the kernels from it, and the ESP has no ext4 driver and no xfs driver (EFI/refind/drivers_*/), so how it reads them isn't known: if it is through a driver, the restored system won't boot";

    /// rEFInd reads the kernels through an EFI driver on the ESP, which the
    /// restore brings back as it was (audit rewrite-3): refused where the ESP
    /// has the old type's driver and not the new one's.
    #[test]
    fn refind_without_the_new_types_driver_refuses() {
        // autorewritten
        let xfs = "W: rEFInd reads the kernels from it with the ESP's ext4 driver, and the ESP has no xfs driver (rEFInd has none for XFS), so it wouldn't find them";
        let btrfs = "W: rEFInd reads the kernels from it with the ESP's ext4 driver, and the ESP has no btrfs driver, so it wouldn't find them";
        for driver in [
            EXT4_DRIVER,
            "EFI/refind/drivers/ext4.efi",
            "EFI/REFIND/DRIVERS_X64/EXT4_X64.EFI",
            "drivers_aa64/ext4_aa64.efi",
            "EFI/refind/drivers_x64/ext4_x64_old.efi",
        ] {
            // Whatever else may be cut from the list.
            for keys in ["", CUT] {
                let v = refind(&[REFIND, driver], keys);
                for (to, text) in [("xfs", xfs), ("btrfs", btrfs)] {
                    let got = refind_says(&v, "sda2", to);
                    assert_eq!(got, Err(text.to_string()), "{driver}");
                }
            }
        }
        // By work_out, with its reason.
        let v = refind(&[EXT4_DRIVER], "");
        assert_refused(&v, "/boot", "btrfs", "refind_reads", &btrfs[3..]);
    }

    #[test]
    fn refind_isnt_asked_or_has_the_driver() {
        // autorewritten
        let v = refind(&[EXT4_DRIVER], "");
        let fine = |v: &Value, src: &str, to: &str| {
            assert_eq!(refind_says(v, src, to), Ok(None), "{src} {to}");
        };
        // Another loader's, or a filesystem without the kernels.
        fine(&set(&v, "boot.loader.name", "grub"), "sda2", "xfs");
        fine(&v, "sda3", "xfs");
        // (Fstab's first line for /boot counts.)
        let line = r#"{"file": "/boot", "resolves_to": "sda4"}"#;
        fine(&add(&v, "storage.fstab", &[line]), "sda4", "xfs");
        // With no /boot of its own, / has them.
        let one = unset(&v, "storage.fstab.1");
        fine(&one, "sda2", "xfs");
        assert!(refind_says(&one, "sda3", "xfs").is_err());
        // The new type's driver there, on any ESP, even with a list cut short.
        let btrfs = "EFI/BOOT/drivers_x64/btrfs_x64.efi";
        fine(&refind(&[EXT4_DRIVER, btrfs], ""), "sda2", "btrfs");
        fine(&refind(&[REFIND, btrfs], CUT), "sda2", "btrfs");
        let second = format!(r#"{{"contents": {{"files": [{{"path": "{btrfs}"}}]}}}}"#);
        fine(&add(&v, "boot.esps", &[second]), "sda2", "btrfs");
    }

    /// Where it isn't known whether rEFInd reads the new type, a note.
    #[test]
    fn refind_notes_what_isnt_known() {
        // autorewritten
        let note = |v: &Value, src: &str, to: &str| refind_says(v, src, to).unwrap().unwrap();
        // No files listed at all: older dumps, or none of the ESPs mounted.
        let unlisted = "W: rEFInd reads the kernels from it through an EFI driver on the ESP, which comes back as it was, and the dump doesn't list the ESP's files: unless the ESP has a btrfs driver (EFI/refind/drivers_*/; rEFInd has none for XFS), the restored system won't boot";
        let null = json(r#"[{"contents": null}, {}]"#);
        for v in [
            split("refind"),
            refind(&[], ""),
            refind(&[], r#", "truncated": true"#),
            set(&split("refind"), "boot.esps", null),
        ] {
            assert_eq!(note(&v, "sda2", "btrfs"), unlisted);
        }
        // Neither type's driver: rEFInd reads it some other way.  A driver is
        // an .efi of that name in a drivers directory.
        for file in [
            REFIND,
            "EFI/refind/drivers_x64/hfs_x64.efi",
            "EFI/refind/drivers_x64/ext4_x64.png",
            "EFI/refind/drivers_x64/ext4fs_x64.efi",
            "EFI/refind/tools/ext4_x64.efi",
            "EFI/refind/old_drivers/ext4_x64.efi",
            "EFI/drivers/old/ext4_x64.efi",
            "ext4_x64.efi",
        ] {
            assert_eq!(note(&refind(&[file], ""), "sda2", "xfs"), NEITHER, "{file}");
        }
        // Kernels on the ESP itself, which rEFInd may boot without a driver:
        // whatever drivers are there or were cut.
        let kernels = |at: &str| {
            format!(
                "W: rEFInd may read the kernels from it, and the ESP has no xfs driver (EFI/refind/drivers_*/; rEFInd has none for XFS); the ESP holds kernels of its own, which rEFInd boots without one: if it boots the ones on {at} instead, the restored system won't boot"
            )
        };
        for v in [
            refind(&[EXT4_DRIVER, "EFI/pika/vmlinuz-6.19"], ""),
            refind(&["EFI/Linux/arch.efi"], CUT),
        ] {
            assert_eq!(note(&v, "sda2", "xfs"), kernels("/boot"));
            let one = unset(&v, "storage.fstab.1");
            assert_eq!(note(&one, "sda3", "xfs"), kernels("/"));
        }
        // By work_out, the change is made and the note said before its own.
        let r = done(&refind(&[REFIND], ""), "/boot", "xfs");
        let first = NEITHER.replace("W:", "--reformat /boot=xfs:");
        assert_eq!(r.notes[0].text, first);
        assert_eq!(r.notes[1].code, NoteCode::Reformat);
    }

    /// A drivers directory the dump didn't list whole, or an old dump's list
    /// (no `truncated` key) of `ESP_INVENTORY_CAP` files or more, whose large
    /// theme may hide the drivers: that unknown refuses (audit list A item 13).
    #[test]
    fn refind_refuses_when_the_drivers_may_be_cut_from_the_list() {
        // autorewritten
        assert_eq!(crate::boot::ESP_INVENTORY_CAP, 500);
        let check = |v: &Value, why: &str, way: &str| {
            for (to, never) in [("xfs", " (rEFInd has none for XFS)"), ("btrfs", "")] {
                let text = format!(
                    "W: rEFInd reads the kernels from it through an EFI driver on the ESP, and the dump's list of the ESP's files {why}, so whether the ESP has a driver for ext4 and none for {to} isn't known{never}; {way}"
                );
                assert_eq!(refind_says(v, "sda2", to), Err(text));
            }
        };
        let named = |v: &Value, dirs: &str| {
            let why = format!("leaves out files of {dirs}");
            check(v, &why, "restore without this --reformat");
        };
        let unknown = |v: &Value| {
            let why =
                "stops at 500 files, and the bko-holt that made it didn't say what it left out";
            let way =
                "dump the source again with this bko-holt, or restore without this --reformat";
            check(v, why, way);
        };

        let cut = refind(&[REFIND], CUT);
        named(&cut, "EFI/BOOT/drivers, EFI/refind/drivers_x64");
        // Each ESP's.
        let other = r#"{"contents": {"truncated": true, "truncated_drivers": ["drivers"]}}"#;
        let both = add(&cut, "boot.esps", &[other]);
        named(&both, "EFI/BOOT/drivers, EFI/refind/drivers_x64, drivers");

        // An old dump's, or one flagged without the directories; and that
        // stands whatever another ESP's list names.
        let icons = [REFIND; 501];
        let old = refind(&icons[..500], "");
        unknown(&old);
        unknown(&refind(&icons, ""));
        unknown(&add(&old, "boot.esps", &[r#"{"contents": {}}"#]));
        unknown(&refind(&[REFIND], r#", "truncated": true"#));
        for (one, other) in [(&cut, &old), (&old, &cut)] {
            let other = at(other, "boot.esps.0").compact();
            unknown(&add(one, "boot.esps", &[other]));
        }

        // Listed whole, or cut elsewhere: the note.
        for v in [
            refind(&icons[..499], ""),
            refind(&icons, r#", "truncated": false"#),
            refind(&icons, r#", "truncated": true, "truncated_drivers": []"#),
        ] {
            assert_eq!(refind_says(&v, "sda2", "xfs"), Ok(Some(NEITHER.into())));
        }
    }

    /// V refused as a whole, for REASON: about no one mount, so `mount` and
    /// `type` are there, null, and once, whatever is asked.
    fn assert_layout_refused(v: &Value, reason: &str, text: &str) {
        // autorewritten
        let r = work(v, &[("/", "xfs"), ("/nowhere", "xfs")]);
        assert!(r.changes.is_empty() && r.notes.is_empty());
        // Those a backup read are known all the same.
        let mount_points = ["/", "/efi", "/home", "/var/cache", "/var/log"];
        assert_eq!(r.mount_points, mount_points);
        let want = format!(
            r#"[{{"code":"reformat_refused","text":"{text}","mount":null,"type":null,"reason":"{reason}"}}]"#
        );
        assert_eq!(r.problems.to_json().compact(), want);
        assert_eq!(layout_refusal(v), Some(r.problems[0].clone()));
    }

    #[test]
    fn layouts_it_isnt_for() {
        // autorewritten
        assert_eq!(layout_refusal(&eos()), None);
        let edited = apply(eos(), &Reformat::default());
        let text = "this layout was edited by --reformat already; give the dump itself";
        assert_layout_refused(&edited, "edited", text);
        let null = set(&eos(), "load_reformat", Value::Null);
        assert_layout_refused(&null, "edited", text);
        let edited_bsd = set(&edited, "os.family", "freebsd");
        assert_layout_refused(&edited_bsd, "edited", text);
        let bsd = set(&eos(), "os.family", "freebsd");
        let bsd = set(&bsd, "os.id", "nixos");
        let text = "--reformat is for Linux sources only";
        assert_layout_refused(&bsd, "not_linux", text);
    }

    /// The systems whose own tools write fstab and the boot configuration
    /// (KDE Linux's tree is the btrfs top level, no fstab: load/kdelinux.rs;
    /// `SteamOS` has none either, and its GRUB and partsets name each
    /// filesystem).  Of a layout with several one's marks, the first of these
    /// is named.
    #[test]
    fn systems_with_their_own_tools() {
        // autorewritten
        let marks = [
            ("boot.deepin", "deepin"),
            ("boot.nitrux", "Nitrux"),
            ("boot.ostree", "an ostree system"),
            ("boot.abroot", "an ABRoot system"),
            ("boot.sysupdate.kdelinux", "KDE Linux"),
            ("boot.sysupdate.gnomeos", "GNOME OS"),
            ("os.id", "SteamOS"),
            ("boot.tinyhat", "Tiny Hat"),
            ("boot.puppy", "Puppy Linux"),
            ("boot.zimaos", "ZimaOS"),
            ("boot.easyos", "EasyOS"),
        ];
        let marked = |v: &Value, path: &str| match path {
            "os.id" => set(v, path, "steamos"),
            _ => set(v, path, json("{}")),
        };
        let check = |v: &Value, system: &str| {
            let text = format!(
                "--reformat isn't built for {system}: its fstab and boot configuration come from its own tools, which load's boot stage doesn't rewrite"
            );
            assert_layout_refused(v, "own_tools", &text);
        };
        let bare = set(&eos(), "boot.sysupdate", json("{}"));
        for (i, (path, system)) in marks.iter().enumerate() {
            check(&marked(&bare, path), system);
            let later = marks[i..].iter();
            check(&later.fold(bare.clone(), |v, (p, _)| marked(&v, p)), system);
        }
        for (id, system) in [
            ("deepin", "deepin"),
            ("nitrux", "Nitrux"),
            ("nixos", "NixOS"),
            ("guix", "Guix System"),
        ] {
            check(&set(&eos(), "os.id", id), system);
        }
        // (A store system comes after all of them.)
        let nixos = set(&eos(), "os.id", "nixos");
        check(&marked(&nixos, "boot.easyos"), "EasyOS");

        let none = json(r#"{"ostree": null, "puppy": "no", "sysupdate": {}}"#);
        assert_eq!(layout_refusal(&set(&eos(), "boot", none)), None);
    }

    /// `root_boot_refusal` of the dump whose `boot` is BOOT, without the WHAT.
    fn root_refusal(boot: &str) -> Option<String> {
        let v = json(&format!(r#"{{"boot": {boot}}}"#));
        let text = root_boot_refusal(&v, "W")?;
        Some(text.strip_prefix("W: ").unwrap().to_string())
    }

    /// Slackware 15.0's mkinitrd by its command line: made again
    /// (commands.rs `mkinitrd_cmd`), where load can.  And -current's
    /// geninitrd: only by its command generator, which probes the new
    /// filesystem.  Generator | its part of the dump | why not.
    #[test]
    fn slackwares_initrds() {
        // autorewritten
        let table = r#"
            mkinitrd | {"command_line": "/sbin/mkinitrd -c -k 5.15.19 -f xfs -m xfs", "kernels": ["5.15.19"]} |
            mkinitrd | {"command_line": "mkinitrd -FILE", "kernels": ["5.15.19"]} |
            mkinitrd | null | there's no /boot/initrd-tree/command_line to make it by: mkinitrd -F would read CONF
            mkinitrd | {"command_line": null, "conf": "/etc/mkinitrd.conf", "kernels": ["5.15.19"]} | there's no /boot/initrd-tree/command_line to make it by: mkinitrd -F would read CONF
            mkinitrd | {"command_line": "  ", "kernels": ["5.15.19"]} | there's no /boot/initrd-tree/command_line to make it by: mkinitrd -F would read CONF
            mkinitrd | {"command_line": "dracut -F", "kernels": []} | /boot/initrd-tree/command_line isn't a mkinitrd command
            mkinitrd | {"command_line": "/sbin/mkinitrd/x -c", "kernels": ["5.15.19"]} | /boot/initrd-tree/command_line isn't a mkinitrd command
            mkinitrd | {"command_line": "/sbin/my-mkinitrd -c", "kernels": ["5.15.19"]} | /boot/initrd-tree/command_line isn't a mkinitrd command
            mkinitrd | {"command_line": "/sbin/mkinitrd -k 5.15.19 -F", "kernels": []} | its command (mkinitrd -F) reads CONF
            mkinitrd | {"command_line": "mkinitrd -c -f xfs", "kernels": []} | no kernel has /lib/modules to make it for
            mkinitrd | {"command_line": "mkinitrd -c -f xfs"} | no kernel has /lib/modules to make it for
            geninitrd | {"runs": "mkinitrd_command_generator.sh"} |
            geninitrd | {"runs": "mkinitrd"} | its GENERATOR=mkinitrd reads CONF
            geninitrd | {"runs": "override"} | it runs a GENINITRD_OVERRIDE_SCRIPT, which bko-holt load doesn't run
            geninitrd | {"runs": "dracut"} | its generator (dracut) isn't one bko-holt load runs
            geninitrd | {"runs": null} | its generator (unknown) isn't one bko-holt load runs
        "#;
        let conf = "/etc/mkinitrd.conf, whose ROOTFS and MODULE_LIST name the old type and which bko-holt load doesn't rewrite";
        for [generator, part, why] in rows(table) {
            let got = root_refusal(&format!(
                r#"{{"initramfs": {{"generator": "{generator}", "{generator}": {part}}}}}"#
            ));
            let initrd = match generator {
                "mkinitrd" => "Slackware's initrd has",
                _ => "geninitrd's initrd images have",
            };
            let why = why.replace("CONF", conf);
            let text = format!("{initrd} to be made again for the new type, and {why}");
            let want = (!why.is_empty()).then_some(text);
            assert_eq!(got, want, "{generator} {part}");
        }
    }

    /// LILO's and ELILO's append= (or addappend=), the configuration's or an
    /// image's, with the root's type or options, which load doesn't rewrite.
    #[test]
    fn a_loaders_append_for_the_old_type() {
        // autorewritten
        for boot in [
            "{}",
            // The huge kernel, no initrd: nothing to make.
            r#"{"initramfs": {"generator": "none"}, "lilo": {"conf": "/etc/lilo.conf", "append": " vt.default_utf8=0", "images": [{"append": null}]}}"#,
            r#"{"lilo": null, "elilo": null}"#,
            r#"{"lilo": {"append": "xrootfs=1 rootfstype rootdelay=5"}}"#,
        ] {
            assert_eq!(root_refusal(boot), None, "{boot}");
        }
        // Of several, the first: the configuration's before its images',
        // append= before addappend=, LILO's before ELILO's; and before an
        // initrd.
        let table = r#"
            {"lilo": {"conf": "/etc/lilo.conf", "append": " vt=1 rootflags=noatime rootfs=xfs"}} | /etc/lilo.conf | rootflags=noatime
            {"lilo": {"addappend": "rootfs=ext4"}} | lilo.conf | rootfs=ext4
            {"lilo": {"images": [{}, {"addappend": "rootfs=ext4"}]}} | lilo.conf | rootfs=ext4
            {"elilo": {"configs": [{"append": "x"}, {"conf": "EFI/BOOT/elilo.conf", "images": [{"append": "root=/dev/vda3 rootfstype=xfs"}]}]}} | EFI/BOOT/elilo.conf | rootfstype=xfs
            {"elilo": {"configs": [{"append": "rootfstype=xfs"}, {"append": "rootfs=second"}]}} | elilo.conf | rootfstype=xfs
            {"lilo": {"images": [{"append": "rootfs=image"}], "append": "rootfs=own"}} | lilo.conf | rootfs=own
            {"lilo": {"addappend": "rootfs=add", "append": "rootfs=append"}} | lilo.conf | rootfs=append
            {"elilo": {"configs": [{"append": "rootfs=e"}]}, "lilo": {"append": "rootfs=l"}} | lilo.conf | rootfs=l
            {"initramfs": {"generator": "mkinitrd"}, "lilo": {"append": "rootfs=l"}} | lilo.conf | rootfs=l
        "#;
        for [boot, conf, word] in rows(table) {
            let want = format!(
                "{conf}'s append= gives the kernel {word}, for the old type, and bko-holt load doesn't rewrite lilo.conf or elilo.conf; take it out there and back up again"
            );
            assert_eq!(root_refusal(boot), Some(want), "{boot}");
        }
        // Only / is what they boot.
        let lilo = json(r#"{"append": "rootfs=xfs"}"#);
        let v = set(&split("lilo"), "boot.lilo", lilo);
        assert_eq!(refusals(&v, "/", "ext4")[0].0, "other");
        change(&v, "/data", "xfs");
    }

    // --- One change -------------------------------------------------------

    /// The mount named must be one of fstab's, of a filesystem the layout has.
    #[test]
    fn mounts_with_no_filesystem_known() {
        // autorewritten
        let unknown = |v: &Value, mount: &str, text: &str| {
            assert_refused(v, mount, "xfs", "other", text);
        };
        let v = eos();
        unknown(&v, "/srv", "no fstab entry mounts /srv");
        unknown(&v, "/home/", "no fstab entry mounts /home/");
        unknown(&v, "", "no fstab entry mounts ");
        let swap = r#"{"file": "/swap", "type": "swap", "resolves_to": "nvme0n1p2"}"#;
        let v = add(&v, "storage.fstab", &[swap]);
        unknown(&v, "/swap", "no fstab entry mounts /swap");

        let dev = "storage.fstab.1.resolves_to";
        let text = "fstab's / isn't on the layout's disks";
        unknown(&unset(&v, dev), "/", text);
        unknown(&set(&v, dev, Value::Null), "/", text);
        let text = "sdz has no filesystem in the layout";
        unknown(&set(&v, dev, "sdz"), "/", text);
        let text = "nvme0n1p2 has no filesystem in the layout";
        unknown(&unset(&v, PART2), "/", text);
        unknown(&set(&v, PART2, Value::Null), "/", text);
    }

    #[test]
    fn filesystems_it_cant_be_done_to() {
        // autorewritten
        let v = eos();
        let text = "/efi is vfat on nvme0n1p1; --reformat converts ext4, XFS and btrfs";
        assert_refused(&v, "/efi", "xfs", "not_convertible", text);
        let untyped = set(&v, PART2, json("{}"));
        let text = "/ is  on nvme0n1p2; --reformat converts ext4, XFS and btrfs";
        assert_refused(&untyped, "/", "xfs", "not_convertible", text);

        assert_refused(&v, "/", "btrfs", "same_type", "/ is btrfs already");
        let text = "/data is ext4 already";
        assert_refused(&split("grub"), "/data", "ext4", "same_type", text);

        let unnamed = unset(&v, &format!("{PART2}.uuid"));
        let text = "nvme0n1p2's filesystem has no UUID in the layout";
        assert_refused(&unnamed, "/", "xfs", "no_uuid", text);

        // On two devices, a seed it is built on counting too.
        let text = format!("btrfs {UUID} is on 2 devices; --reformat takes a btrfs on one");
        for (key, devices) in [
            ("devices", r#"["nvme0n1p2", "sdb"]"#),
            ("seeds", r#"["sdb"]"#),
        ] {
            let v = set(&v, &format!("storage.btrfs.0.{key}"), json(devices));
            assert_refused(&v, "/", "xfs", "multi_device", &text);
        }
        // An ext4 whose UUID a btrfs or two happen to have is still one, though
        // the first's subvolumes are taken for its own; it shows none again.
        let ids = json(
            r#"[{"uuid": "DATA", "devices": ["a", "b"], "subvolumes": [{"path": "x"}, {"path": "y"}]}, {"uuid": "DATA"}]"#,
        );
        let line =
            r#"{"file": "/data/z", "type": "ext4", "options": "subvol=x", "resolves_to": "sda4"}"#;
        let v = add(&split(""), "storage.fstab", &[line]);
        let c = change(&set(&v, "storage.btrfs", ids), "/data", "xfs");
        assert_eq!((c.nested, c.aliases), (strings(&["y"]), Vec::new()));
    }

    /// Another btrfs of the same fsid (a clone, its own storage.btrfs
    /// entry): refused whichever is listed first, and both entries stay, so
    /// the plan still says the two can't both be made.
    #[test]
    fn a_btrfs_with_a_twin_stays() {
        // autorewritten
        let twin = format!(
            r#"{{"uuid": "{UUID}", "devices": ["sdb2"], "default_subvolume": {{"id": 5}}, "subvolumes": [{{"id": 256, "path": "<FS_TREE>/@other"}}]}}"#
        );
        let last = add(&eos(), "storage.btrfs", &[twin]);
        let mut first = last.clone();
        let btrfs = first.at_mut(&["storage", "btrfs"]).unwrap();
        btrfs.as_array_mut().unwrap().reverse();
        let text = format!(
            "two separate btrfs filesystems have the fsid {UUID}; --reformat takes a btrfs whose fsid is its own"
        );
        for v in [first, last] {
            assert_refused(&v, "/", "ext4", "multi_device", &text);
            let edited = apply(v.clone(), &work(&v, &[("/", "ext4")]));
            assert_eq!(at(&edited, "storage"), at(&v, "storage"));
        }
    }

    /// Every other mount of the filesystem becomes a directory of the one
    /// named, so each must be under it: a problem for each that isn't.
    #[test]
    fn mounted_elsewhere_too() {
        // autorewritten
        let text = |file: &str| {
            let text = format!(
                "the same filesystem is mounted at {file} too, which isn't under /home; name the mount point that holds the others"
            );
            ("mounted_elsewhere".to_string(), text)
        };
        let lines = [
            ("/home/x", "subvol=/@x"),
            ("/homes", "subvol=/@y"),
            ("/home/z", "subvol=/@z"),
        ];
        let mut v = eos_with(&[], &lines);
        let want = ["/", "/var/cache", "/var/log", "/homes"].map(text);
        assert_eq!(refusals(&v, "/home", "xfs"), want);
        // And then one for each mount point under it that boot won't find.
        for i in 5..8 {
            v = set(&v, &format!("storage.fstab.{i}.type"), "xfs");
        }
        let found = refusals(&v, "/home", "ext4");
        assert_eq!(found[..4], want);
        let want = ["/home/x", "/home/z"].map(|file| {
            let text = format!(
                "fstab mounts {file} as xfs, but nvme0n1p2 holds btrfs; make that btrfs on the source and back up again"
            );
            ("other".to_string(), text)
        });
        assert_eq!(found[4..], want);
    }

    /// The boot stage (`rewrite::fstab`) must find each mount point's line by
    /// its type: the old one, or one mount finds it by; the new one where
    /// there is nothing to fold.
    #[test]
    fn the_type_an_fstab_line_is_found_by() {
        // autorewritten
        // /data's TYPE with SPEC, onto XFS: the entry's new type.
        let data = |ty: &str, spec: &str| {
            let v = set(&split(""), "storage.fstab.2.type", ty);
            set(&v, "storage.fstab.2.spec", spec)
        };
        for (ty, spec, want) in [
            ("ext4", "UUID=DATA", "xfs"),
            ("auto", "UUID=DATA", "auto"),
            ("ext4,auto", "UUID=DATA", "xfs,auto"),
            ("vfat,ext4", "UUID=DATA", "vfat,xfs"),
            ("xfs", "UUID=DATA", "xfs"),
            ("ext4", "LABEL=\u{fffd}", "xfs"),
        ] {
            let c = change(&data(ty, spec), "/data", "xfs");
            assert_eq!(c.fstab_type, want, "{ty}");
        }
        // Of two lines for it, the first that is found so.
        let more = |ty: &str, spec: &str, lines: &[(&str, &str)]| {
            let line = |(ty, spec): &(&str, &str)| {
                format!(
                    r#"{{"spec": "{spec}", "file": "/data", "type": "{ty}", "resolves_to": "sda4"}}"#
                )
            };
            let lines: Vec<String> = lines.iter().map(line).collect();
            add(&data(ty, spec), "storage.fstab", &lines)
        };
        let v = more("auto", "UUID=DATA", &[("ext4,auto", "/dev/sda4")]);
        assert_eq!(change(&v, "/data", "xfs").fstab_type, "auto");
        // A spec whose bytes aren't UTF-8 isn't as fstab has it, so boot
        // can't tell a line of `auto` by it, nor by the others with it; by
        // the old type it can.
        let odd = ("auto", "LABEL=\u{fffd}");
        for (ty, v) in [
            ("auto", data(odd.0, odd.1)),
            (
                "auto",
                more("auto", "UUID=DATA", &[odd, ("auto", "/dev/sda4")]),
            ),
            ("vfat", data("vfat", "UUID=DATA")),
            ("vfat", more("vfat", "UUID=DATA", &[("msdos", "/dev/sda4")])),
        ] {
            let text = format!(
                "fstab mounts /data as {ty}, but sda4 holds ext4; make that ext4 on the source and back up again"
            );
            assert_refused(&v, "/data", "xfs", "other", &text);
        }
        // No type: taken for the old one.
        let untyped = unset(&split(""), "storage.fstab.2.type");
        assert_eq!(change(&untyped, "/data", "xfs").fstab_type, "xfs");

        // The new type already, but others to fold.
        let v = set(&eos(), "storage.fstab.1.type", "xfs");
        let text = "fstab mounts / as xfs, but nvme0n1p2 holds btrfs; make that btrfs on the source and back up again";
        assert_refused(&v, "/", "xfs", "other", text);
        // Of two lines for one mount point, one of the old type will do.
        let line = r#"{"file": "/", "type": "btrfs", "resolves_to": "nvme0n1p2"}"#;
        let v = add(&v, "storage.fstab", &[line]);
        assert_eq!(change(&v, "/", "xfs").fstab_type, "xfs");
    }

    /// The new type's tools must be on the restored system, for its fsck.
    #[test]
    fn the_new_types_tools() {
        // autorewritten
        let v = split("");
        for (mount, to, tool) in [
            ("/data", "xfs", "xfsprogs"),
            ("/data", "btrfs", "btrfs-progs"),
            ("/", "ext4", "e2fsprogs"),
        ] {
            let text = format!(
                "the source doesn't have {tool} installed; install it there and back up again, or the restored system has no fsck or repair for {to}"
            );
            let of_tool = format!("boot.packages.{tool}");
            for v in [
                unset(&v, &of_tool),
                set(&v, &of_tool, Value::Null),
                set(&v, "boot.packages", Value::Null),
            ] {
                assert_refused(&v, mount, to, "no_fsck", &text);
            }
            // Packages not listed at all: a note.
            let r = done(&unset(&v, "boot.packages"), mount, to);
            let note = format!(
                "--reformat {mount}={to}: the layout doesn't list the source's packages, so whether it has {tool} isn't known"
            );
            assert_eq!(r.notes[0].text, note);
        }
    }

    /// `split` with KERNEL the only one installed.
    fn with_kernel(kernel: &str) -> Value {
        set(&split(""), "boot.kernels.installed.0.version", kernel)
    }

    #[test]
    fn xfs_features_follow_the_oldest_kernel() {
        // autorewritten
        for (profile, kernels) in [
            ((4, 19), ["4.19.0", "5.3.1"]),
            ((5, 4), ["5.4.1", "5.9.1"]),
            ((5, 10), ["5.10.1", "5.14.9"]),
            ((5, 15), ["5.15.0", "6.0.1"]),
            ((6, 1), ["6.1.115-1-lts", "6.5.1"]),
            ((6, 6), ["6.6.1", "6.11.1"]),
            ((6, 12), ["6.12.0", "7.2.14-arch1-1"]),
        ] {
            let (_, features) = XFS_PROFILES.iter().find(|(k, _)| *k == profile).unwrap();
            for kernel in kernels {
                let c = change(&with_kernel(kernel), "/data", "xfs");
                let (major, minor) = kernel_version(kernel).unwrap();
                let want = format!(
                    "mkfs.xfs's lts_{}.{} profile (the oldest installed kernel is {major}.{minor})",
                    profile.0, profile.1
                );
                assert_eq!(c.features_from, want);
                assert_eq!(c.features, *features, "{kernel}");
                assert!(c.compat_ro.is_empty());
            }
        }
        // As the XFS probe names a v5 superblock's, so that format's
        // read-back holds.
        let c = change(&eos(), "/", "xfs");
        for feature in ["attr2", "projid32bit", "rmapbt", "nrext64"] {
            assert!(c.features.iter().any(|f| f == feature), "{feature}");
        }
        for (kernel, named) in [("4.18.20", "4.18"), ("4.4.1", "4.4")] {
            let text = format!(
                "the oldest installed kernel, {named}, is older than mkfs.xfs's oldest profile (4.19)"
            );
            assert_refused(&with_kernel(kernel), "/data", "xfs", "old_kernel", &text);
        }
        for to in ["xfs", "btrfs"] {
            let text = format!(
                "the layout lists no installed kernel, so the {to} features it can mount aren't known"
            );
            assert_refused(&with_kernel("linux"), "/data", to, "old_kernel", &text);
        }
    }

    /// The orphan file from e2fsprogs 1.47 and Linux 5.15 on, and with it
    /// `metadata_csum_seed`, but not for GRUB, which refuses it before 2.12.
    /// Loader | e2fsprogs | kernel | features beside the usual | from.
    #[test]
    fn ext4_features() {
        // autorewritten
        let table = "
            other | 1.47.0 | 5.15.0 | orphan_file metadata_csum_seed | e2fsprogs 1.47's defaults, for a 5.15 kernel
            other | 1:1.48 | 6.1.0 | orphan_file metadata_csum_seed | e2fsprogs 1.48's defaults, for a 6.1 kernel
            other | 1.46.6 | 5.15.0 | | e2fsprogs 1.46's defaults, for a 5.15 kernel
            other | 1.47.0 | 5.14.9 | | e2fsprogs 1.47's defaults, for a 5.14 kernel
            other | 1.43 | 3.2 | | e2fsprogs 1.43's defaults, for a 3.2 kernel
            grub | 1.47.0 | 5.15.0 | orphan_file | e2fsprogs 1.47's defaults, for a 5.15 kernel, that GRUB reads
            grub | 1.46.6 | 5.15.0 | | e2fsprogs 1.46's defaults, for a 5.15 kernel, that GRUB reads
            other | ? | 6.1.0 | | e2fsprogs 1.43's defaults (its version isn't in the layout), for a 6.1 kernel
            grub | ? | 6.1.0 | | e2fsprogs 1.43's defaults (its version isn't in the layout), for a 6.1 kernel
        ";
        for [loader, tool, kernel, more, from] in rows(table) {
            // With no /boot of its own, / is what GRUB reads.
            let v = unset(&split(loader), "storage.fstab.1");
            let v = set(&v, "boot.packages.e2fsprogs", tool);
            let v = set(&v, "boot.kernels.installed.0.version", kernel);
            let c = change(&v, "/", "ext4");
            let more: Vec<&str> = more.split_whitespace().collect();
            assert_eq!(c.features, [&EXT4_BASE[..], &more].concat(), "{from}");
            assert_eq!(c.features_from, from);
            assert!(c.compat_ro.is_empty());
        }
    }

    /// `free_space_tree` from Linux 4.5 on, a `compat_ro` feature.
    #[test]
    fn btrfs_features() {
        // autorewritten
        for (kernel, named, compat_ro) in [
            ("4.4.302", "4.4", &[][..]),
            ("4.5.0", "4.5", &["free_space_tree"]),
            ("6.12.1", "6.12", &["free_space_tree"]),
        ] {
            let v = with_kernel(kernel);
            let r = done(&v, "/data", "btrfs");
            let c = &r.changes[0];
            assert_eq!(c.features, ["extended_iref", "skinny_metadata", "no_holes"]);
            assert_eq!(c.compat_ro, compat_ro, "{kernel}");
            let from = format!("mkfs.btrfs's defaults, for a {named} kernel");
            assert_eq!(c.features_from, from);
            // Written where there are none too.
            let written = "storage.disks.0.partitions.3.content.compat_ro_features";
            let want = Value::from(strings(compat_ro));
            assert_eq!(at(&apply(v, &r), written), &want);
        }
    }

    /// Cut to the new type's limit in bytes, at a whole character: the old
    /// one is kept, for what names the filesystem by it (audit rewrite-2).
    #[test]
    fn labels_are_cut_to_the_new_types_limit() {
        // autorewritten
        for (mount, part, to, limit) in [
            ("/data", 3, "xfs", 12),
            ("/", 2, "ext4", 16),
            ("/data", 3, "btrfs", 255),
        ] {
            let a = |n: usize| "a".repeat(n);
            for (label, want) in [
                (a(limit), a(limit)),
                (a(limit + 1), a(limit)),
                (a(limit - 2) + "\u{e9}", a(limit - 2) + "\u{e9}"),
                (a(limit - 1) + "\u{e9}", a(limit - 1)),
                (a(limit - 3) + "\u{1f9a6}", a(limit - 3)),
                (a(limit - 1) + "\u{e9}z", a(limit - 1)),
            ] {
                let path = format!("storage.disks.0.partitions.{part}.content.label");
                let r = done(&set(&split(""), &path, &label), mount, to);
                let c = &r.changes[0];
                assert_eq!(c.label.as_ref(), Some(&want), "{to}: {label}");
                let is_cut = label != want;
                assert_eq!(c.label_was, is_cut.then(|| label.clone()), "{to}");
                let note = format!(
                    "--reformat {mount}={to}: the label {label:?} is cut to {want:?}, {to}'s limit; what names it by its old label (fstab's LABEL= or /dev/disk/by-label/, root=LABEL=, a mount unit's What=) is made to name it by its UUID"
                );
                assert_eq!(r.notes[0].text == note, is_cut, "{:?}", r.notes);
            }
        }
        for label in [Value::Null, "".into()] {
            let v = set(&eos(), &format!("{PART2}.label"), label);
            let c = change(&v, "/", "ext4");
            assert_eq!((c.label, c.label_was), (None, None));
        }
    }

    /// A swap file under the mount refuses it where the system hibernates
    /// into it (the file moves, and `resume_offset=` with it), else is noted;
    /// onto btrfs, where it is made again, by `change_notes`.
    #[test]
    fn swap_files_and_hibernation() {
        // autorewritten
        let swaps = [
            r#"{"file": "/data/swap", "type": "file"}"#,
            r#"{"file": "/swapfile", "type": "file"}"#,
            r#"{"file": "/data/part", "type": "partition"}"#,
            r#"{"file": "/data/swap2", "type": "file"}"#,
        ];
        let v = add(&split(""), "storage.swaps", &swaps);
        let on_it = |to: &str| {
            let mut notes = done(&v, "/data", to).notes.texts();
            notes.retain(|n| n.ends_with(" is on it"));
            notes
        };
        let want = ["/data/swap", "/data/swap2"]
            .map(|f| format!("--reformat /data=xfs: the swap file {f} is on it"));
        assert_eq!(on_it("xfs"), want);
        assert!(on_it("btrfs").is_empty());

        let hibernates = |offset: &str| {
            let cmdline = format!(r#"{{"storage": {{"resume_offset": {offset}}}}}"#);
            set(&v, "boot.cmdline", json(&cmdline))
        };
        let want = ["/data/swap", "/data/swap2"].map(|f| {
            let text = format!("the system hibernates into the swap file {f} on it, and resume_offset= would no longer match");
            ("hibernation".to_string(), text)
        });
        for to in ["xfs", "btrfs"] {
            assert_eq!(refusals(&hibernates("34816"), "/data", to), want);
            change(&hibernates("null"), "/data", to);
        }
        change(&hibernates(r#""34816""#), "/boot", "xfs");
    }

    /// Under / but on another filesystem (the longest fstab mount above it),
    /// a swap file neither refuses / nor is noted.  One whose mount's device
    /// isn't known (a bind mount, which may be of / itself) still does.
    #[test]
    fn a_swap_file_on_another_filesystem_is_fine() {
        let swap = |file: &str| {
            let v = add(
                &split(""),
                "storage.swaps",
                &[&format!(r#"{{"file": "{file}", "type": "file"}}"#)],
            );
            // A swap line's second field is no mount, even as a path.
            let line = format!(r#"{{"spec": "{file}", "file": "{file}", "type": "swap"}}"#);
            add(&v, "storage.fstab", &[&line])
        };
        let hibernates = |v: &Value| {
            let cmdline = json(r#"{"storage": {"resume_offset": "34816"}}"#);
            set(v, "boot.cmdline", cmdline)
        };
        let noted = |v: &Value| {
            let notes = done(v, "/", "ext4").notes.texts();
            notes.iter().any(|n| n.ends_with(" is on it"))
        };
        let data = swap("/data/swap");
        assert!(!noted(&data));
        change(&hibernates(&data), "/", "ext4");
        change(&hibernates(&data), "/", "btrfs");

        let root = swap("/swapfile");
        let bind = set(&data, "storage.fstab.2.resolves_to", Value::Null);
        for (v, file) in [(&root, "/swapfile"), (&bind, "/data/swap")] {
            assert!(noted(v), "{file}");
            let text = format!(
                "the system hibernates into the swap file {file} on it, and resume_offset= would no longer match"
            );
            let want = [("hibernation".to_string(), text)];
            assert_eq!(refusals(&hibernates(v), "/", "ext4"), want);
        }
        // So is one in another mounted subvolume of the same btrfs.
        let eos = add(
            &eos(),
            "storage.swaps",
            &[r#"{"file": "/home/swap", "type": "file"}"#],
        );
        assert_eq!(refusals(&hibernates(&eos), "/", "ext4").len(), 1);
    }

    /// ext4's fsck pass, 1 for / and 2 for another; none for XFS and btrfs.
    #[test]
    fn passno_and_specs() {
        // autorewritten
        let v = split("");
        for (mount, to, want) in [
            ("/", "ext4", 1),
            ("/", "btrfs", 0),
            ("/data", "xfs", 0),
            ("/data", "btrfs", 0),
        ] {
            assert_eq!(change(&v, mount, to).passno, want, "{mount}={to}");
        }
        let v = set(&v, "storage.disks.0.partitions.3.content.type", "xfs");
        let v = set(&v, "storage.fstab.2.type", "xfs");
        // A second line of it, and one of nothing known.
        let lines = [
            r#"{"spec": "/dev/sda4", "file": "/data", "type": "xfs", "resolves_to": "sda4"}"#,
            r#"{"spec": "tmpfs", "file": "/tmp", "type": "tmpfs"}"#,
        ];
        let c = change(&add(&v, "storage.fstab", &lines), "/data", "ext4");
        assert_eq!(c.passno, 2);
        assert_eq!(c.specs, ["UUID=DATA", "/dev/sda4"]);
        assert_eq!(c.other_specs, ["UUID=ROOT", "UUID=BOOT", "tmpfs"]);
        assert!(c.folded.is_empty());
    }

    /// openSUSE's layout: the root is snapper's snapshot 1, seen again
    /// under /.snapshots, and snapshot 2 is in the backup as a full tree.  So
    /// is one that names a listed subvolume as its parent; one whose parent
    /// is gone, or that has none, is a plain directory.
    #[test]
    fn snapshots_and_aliases_are_left_out() {
        // autorewritten
        let v = eos_with(
            &[
                r#"{"id": 262, "path": "@/.snapshots", "uuid": "u262"}"#,
                r#"{"id": 263, "path": "@/.snapshots/1/snapshot", "uuid": "u263"}"#,
                r#"{"id": 264, "path": "@/.snapshots/2/snapshot", "uuid": "u264"}"#,
                r#"{"id": 265, "path": "@home/before", "uuid": "u265", "parent_uuid": "u262"}"#,
                r#"{"id": 266, "path": "@home/lone", "uuid": "u266", "parent_uuid": "gone"}"#,
                r#"{"id": 267, "path": "@home/new", "uuid": "u267"}"#,
                r#"{"id": 268, "path": "@home/old", "parent_uuid": "u256"}"#,
            ],
            &[("/.snapshots", "subvol=/@/.snapshots")],
        );
        let root = "subvol=/@/.snapshots/1/snapshot,noatime";
        let v = set(&v, "storage.fstab.1.options", root);
        let v = set(&v, "storage.btrfs.0.subvolumes.0.uuid", "u256");
        let r = done(&v, "/", "ext4");
        let c = &r.changes[0];
        let snapshots = [
            ("@/.snapshots/2/snapshot", "/.snapshots/2/snapshot"),
            ("@home/before", "/home/before"),
            ("@home/old", "/home/old"),
        ];
        let snapshots = snapshots.map(|(subvolume, at)| (subvolume.into(), at.into()));
        assert_eq!(c.snapshots, snapshots);
        assert_eq!(c.aliases, ["/.snapshots/1/snapshot"]);
        assert_eq!(c.nested, ["@home/lone", "@home/new"]);
        assert_eq!(c.unmounted, ["@", "@/var/lib/portables", "@snapshots"]);
        let globs = [
            "!/.snapshots/1/snapshot/**",
            "!/.snapshots/2/snapshot/**",
            "!/home/before/**",
            "!/home/old/**",
        ];
        assert_eq!(r.restore_globs(), globs);
        let written = Value::from(strings(&globs));
        assert_eq!(at(&apply(v, &r), "load_reformat.restore_globs"), &written);
    }

    /// `eos_with` subvolumes whose names have a space, each of UNREAD (mount
    /// point, subvolume), as an older dump has them: aliases of the top
    /// level's mount at TOP, if any, and not among the backup's sources.
    fn older_dump(unread: &[(&str, &str)], top: Option<&str>) -> Value {
        // autorewritten
        let options = unread.iter().map(|(_, subvol)| {
            let escaped = subvol.replace(' ', "\\\\040");
            format!("subvol=/{escaped}")
        });
        let options: Vec<String> = options.collect();
        let mounts = unread.iter().map(|(mount, _)| *mount);
        let mut lines: Vec<(&str, &str)> = mounts.zip(options.iter().map(String::as_str)).collect();
        lines.extend(top.map(|top| (top, "subvolid=5")));
        let alias = |(mount, subvol): &(&str, &str)| {
            format!(
                r#"{{"target": "{mount}", "device": "nvme0n1p2", "fstype": "btrfs", "root": "/{subvol}", "super_options": "rw,subvol=/{subvol}", "alias_of": "/mnt/top"}}"#
            )
        };
        let aliases: Vec<String> = unread.iter().map(alias).collect();
        let v = add(&eos_with(&[], &lines), "storage.mounts", &aliases);
        let mut sources = vec![("/", "/@"), ("/home", "/@home")];
        sources.extend(top.map(|top| (top, "/")));
        let source = |(path, subvol): (&str, &str)| {
            format!(
                r#"{{"path": "{path}", "device": "nvme0n1p2", "fstype": "btrfs", "subvol": "{subvol}"}}"#
            )
        };
        let sources: Vec<String> = sources.into_iter().map(source).collect();
        add(&v, "storage.backup_sources", &sources)
    }

    /// Subvolumes that an older dump took for aliases of another mount
    /// (`unlisted::as_read`): where the backup has the files of each, or that
    /// it has them nowhere, is said; and that place is one the backup read.
    #[test]
    fn a_subvolume_an_older_dump_didnt_list() {
        // autorewritten
        let start = |at: &str, subvol: &str| {
            format!(
                "the dump, one of an older bko-holt, doesn't list {at} among what a backup reads, as subvolume {subvol} is mounted there and has a space, a comma or a backslash in its name"
            )
        };
        let top = Some("/mnt/top");
        let unread = [
            ("/srv/d", "@my data"),
            ("/srv/o", "@my other"),
            ("/srv/e", "@my data"),
        ];
        let r = done(&older_dump(&unread, top), "/", "ext4");
        let notes = [("/srv/d and /srv/e", "@my data"), ("/srv/o", "@my other")].map(|(at, subvol)| {
            let start = start(at, subvol);
            format!(
                "--reformat /=ext4: {start}: the backup has its files under /mnt/top/{subvol}, and there they are restored; move them to {at} afterwards"
            )
        });
        assert_eq!(r.notes[..2], notes);
        assert_eq!(r.notes[2].code, NoteCode::Reformat);
        let read = [
            "/",
            "/home",
            "/mnt/top",
            "/mnt/top/@my data",
            "/mnt/top/@my other",
        ];
        assert_eq!(r.mount_points, read);

        let r = done(&older_dump(&unread[..1], None), "/", "ext4");
        let start = start("/srv/d", "@my data");
        let note = format!(
            "--reformat /=ext4: WARNING: {start}, and nothing else that it lists shows that subvolume's files: unless the backup has them there all the same, they are in no backup, and it comes back EMPTY"
        );
        assert_eq!(r.notes[0].text, note);
        assert_eq!(r.mount_points, read[..2]);

        // Mounted where the other mount shows it: nothing to say.
        let v = older_dump(&[("/mnt/top/@my data", "@my data")], top);
        let r = done(&v, "/", "ext4");
        assert_eq!(r.notes[0].code, NoteCode::Reformat);
        assert_eq!(r.mount_points, read[..3]);
    }

    /// The btrfs entries are taken as load makes them
    /// (`layout::btrfs_load_makes`), by the dump as read too: an idle thin
    /// snapshot of the btrfs, whose bytes come back raw, is no twin of it.
    #[test]
    fn a_raw_snapshot_is_no_twin() {
        let raw = r#"{"name": "dm-3", "raw_volume": {"id": 1}}"#;
        let v = add(&eos(), "storage.dm_devices", &[raw]);
        let snapshot = format!(r#"{{"uuid": "{UUID}", "devices": ["dm-3"]}}"#);
        let with = add(&v, "storage.btrfs", &[snapshot]);
        assert_eq!(change(&with, "/", "ext4"), change(&v, "/", "ext4"));
        let edited = apply(with, &Reformat::default());
        assert_eq!(at(&edited, "storage"), at(&v, "storage"));
    }

    /// A change refused half way leaves what was said, and the mount points
    /// found, before that.
    #[test]
    fn a_refused_change_leaves_its_earlier_notes() {
        // autorewritten
        let check = |v: &Value, mount: &str, to: &str, reason: &str, notes: &[&str]| {
            assert_eq!(refusals(v, mount, to)[0].0, reason);
            let noted = |n: &&str| format!("--reformat {mount}={to}: {n}");
            let notes: Vec<String> = notes.iter().map(noted).collect();
            assert_eq!(work(v, &[(mount, to)]).notes, notes);
        };
        let unlisted =
            "the layout doesn't list the source's packages, so whether it has xfsprogs isn't known";
        let v = unset(&with_kernel("4.18.1"), "boot.packages");
        check(&v, "/data", "xfs", "old_kernel", &[unlisted]);

        // rEFInd's note, then the packages', the label's, and hibernation.
        let v = refind(&[REFIND], "");
        let refind = &NEITHER[3..];
        let no_tool = unset(&v, "boot.packages.xfsprogs");
        check(&no_tool, "/boot", "xfs", "no_fsck", &[refind]);
        let v = unset(&v, "boot.packages");
        let v = set(&v, &format!("{PART2}.label"), "thirteen-long");
        let swap = r#"{"file": "/boot/swap", "type": "file"}"#;
        let v = add(&v, "storage.swaps", &[swap]);
        let cmdline = json(r#"{"storage": {"resume_offset": 1}}"#);
        let v = set(&v, "boot.cmdline", cmdline);
        let label = r#"the label "thirteen-long" is cut to "thirteen-lon", xfs's limit; what names it by its old label (fstab's LABEL= or /dev/disk/by-label/, root=LABEL=, a mount unit's What=) is made to name it by its UUID"#;
        let notes = [refind, unlisted, label];
        check(&v, "/boot", "xfs", "hibernation", &notes);

        // An older dump's mount point stays too, before GRUB's refusal.
        let v = older_dump(&[("/srv/d", "@my data")], Some("/mnt/top"));
        let r = work(&set(&v, "boot.loader.name", "grub"), &[("/", "xfs")]);
        assert_eq!(r.problems[0].str_field("reason"), Some("grub_reads"));
        assert_eq!(r.notes.len(), 1);
        assert!(r.mount_points.contains(&"/mnt/top/@my data".to_string()));
        // And one it can't name at all says nothing.
        check(&eos(), "/srv", "xfs", "other", &[]);
    }

    /// `one_change` by itself: the change comes back, and only its problems
    /// and notes go into R, after those there.
    #[test]
    fn one_change_adds_to_what_is_there() {
        // autorewritten
        let v = split("");
        let mut r = Reformat::default();
        let packages = v.at(&["boot", "packages"]);
        let c = one_change(&v, &mut r, packages, Some((5, 14)), "/data", "xfs").unwrap();
        assert_eq!((c.src.as_str(), c.uuid.as_str()), ("sda4", "DATA"));
        assert_eq!((c.from.as_str(), c.to.as_str()), ("ext4", "xfs"));
        assert!(c.features_from.contains("lts_5.10 "), "{}", c.features_from);
        assert_eq!(c.options, "nofail");
        assert_eq!(c.dropped, ["discard"]);
        assert_eq!(r, Reformat::default());

        r.changes.push(c);
        let again = one_change(&v, &mut r, None, Some((5, 14)), "/data", "xfs");
        assert_eq!(again, None);
        let twice = "--reformat /data=xfs: sda4 is reformatted twice";
        assert_eq!(r.problems, [twice]);
        assert_eq!(one_change(&v, &mut r, None, None, "/", "ext4"), None);
        assert_eq!(r.problems.len(), 2);
        assert_eq!((r.changes.len(), r.notes.len()), (1, 1));
    }

    // --- The plan and the edited layout -----------------------------------

    #[test]
    fn the_first_four_fields() {
        let line = r#"{"spec": "UUID=v", "file": "/./home/", "type": "btrfs", "options": "ro", "passno": 0}"#;
        assert_eq!(fields(&json(line)), ["UUID=v", "/home", "btrfs", "ro"]);
        let odd = json(r#"{"file": "none", "type": 5}"#);
        assert_eq!(fields(&odd), ["", "none", "", ""]);
    }

    #[test]
    fn nothing_asked_changes_nothing() {
        assert_eq!(work(&eos(), &[]), Reformat::default());
        // Not even on a layout it isn't for.
        let nixos = set(&eos(), "os.id", "nixos");
        assert_eq!(work(&nixos, &[]), Reformat::default());
    }

    #[test]
    fn endeavouros_btrfs_onto_xfs() {
        // autorewritten
        let r = done(&eos(), "/", "xfs");
        let mount_points = ["/", "/efi", "/home", "/var/cache", "/var/log"];
        assert_eq!(r.mount_points, mount_points);
        let (_, features) = XFS_PROFILES.last().unwrap();
        let features_from =
            "mkfs.xfs's lts_6.12 profile (the oldest installed kernel is 6.18)".to_string();
        let want = Change {
            mount: "/".into(),
            src: "nvme0n1p2".into(),
            uuid: UUID.into(),
            from: "btrfs".into(),
            to: "xfs".into(),
            label: Some("endeavouros".into()),
            label_was: None,
            folded: strings(&["/home", "/var/cache", "/var/log"]),
            unmounted: strings(&["@snapshots"]),
            hidden: Vec::new(),
            nested: strings(&["@/var/lib/portables"]),
            snapshots: Vec::new(),
            aliases: Vec::new(),
            features: strings(features),
            compat_ro: Vec::new(),
            features_from,
            fstab_type: "xfs".into(),
            options: "noatime".into(),
            dropped: strings(&["subvol=/@", "compress=zstd"]),
            passno: 0,
            specs: vec![format!("UUID={UUID}"); 4],
            other_specs: strings(&["UUID=B9BB-8C26"]),
            covering: Vec::new(),
        };
        assert_eq!(r.changes, [want]);
        assert!(r.restore_globs().is_empty());
        let first = format!(
            "reformat nvme0n1p2: btrfs {UUID} -> xfs (same UUID, label \"endeavouros\"); its features: mkfs.xfs's lts_6.12 profile (the oldest installed kernel is 6.18)"
        );
        assert_eq!(
            r.notes,
            [
                first.as_str(),
                "fstab's /: xfs with noatime (pass 0); subvol=/@,compress=zstd dropped",
                "fstab's /home: a directory of / now (--reformat /=xfs)",
                "fstab's /var/cache: a directory of / now (--reformat /=xfs)",
                "fstab's /var/log: a directory of / now (--reformat /=xfs)",
                "reformat nvme0n1p2: subvolumes @/var/lib/portables become plain directories",
                "reformat nvme0n1p2: subvolume @snapshots isn't mounted, nor below a mount, so it isn't in the backup; it isn't recreated",
                "reformat nvme0n1p2: chattr C and c and btrfs.* xattrs don't come along (xfs refuses them; rustic-bko warns in load.log)",
                "reformat: boot rewrites fstab and the kernel command lines (rootflags=, rootfstype=), then checks that the initramfs images it can list have the new type's module",
            ]
        );
    }

    /// A dump with all that a change has a note for: `eos` with the top level
    /// at / (Void's), so that every mounted subvolume shows again below it,
    /// and an ext4 at /data.
    fn eventful() -> Value {
        // autorewritten
        let block = json(r#"{"next_entry": "1", "saved": null, "a": "b c"}"#);
        let v = unset(&eos(), "boot.packages");
        let v = set(&v, "storage.fstab.1.options", "noatime");
        let v = set(&v, &format!("{PART2}.label"), "a-long-label-here");
        let v = set(&v, &format!("{PART2}.grub_env_block"), block);
        let v = set(&v, "boot.loader.name", "refind");
        let v = set(&v, "storage.fstab.0.file", "/srv");
        // Fstab's first line, for a mount that isn't the first folded.
        let first =
            r#"{"spec": "UUID=x", "file": "/var/log", "type": "btrfs", "options": "nofail"}"#;
        let v = add_first(&v, "storage.fstab", first);
        [
            ("storage.swaps", r#"{"type": "file", "file": "/home/swap"}"#),
            ("storage.btrfs.0.subvolumes", r#"{"id": 300, "path": "/srv/data/"}"#),
            ("storage.btrfs.0.subvolumes", r#"{"id": 302, "path": "srv/more"}"#),
            ("storage.btrfs.0.subvolumes", r#"{"id": 301, "path": ".snapshots/7/snapshot"}"#),
            ("storage.fstab", r#"{"spec": "UUID=v", "file": "/home", "type": "btrfs", "options": "nofail", "resolves_to": null}"#),
            ("storage.fstab", r#"{"spec": "UUID=w", "file": "/data", "type": "ext4", "options": "acl", "resolves_to": "sda1"}"#),
            ("storage.disks", r#"{"name": "sda", "partitions": [{"name": "sda1", "content": {"type": "ext4", "uuid": "w"}}]}"#),
        ]
        .into_iter()
        .fold(v, |v, (path, x)| add(&v, path, &[x]))
    }

    /// Every note a change can have, in the plan's order: first those that
    /// come up as each is checked, then the changes', one after the other.
    #[test]
    fn all_the_notes_in_their_order() {
        // autorewritten
        let r = work(&eventful(), &[("/", "ext4"), ("/data", "xfs")]);
        assert!(r.problems.is_empty(), "{:?}", r.problems);
        let first = format!(
            "reformat nvme0n1p2: btrfs {UUID} -> ext4 (same UUID, label \"a-long-label-her\"); its features: e2fsprogs 1.43's defaults (its version isn't in the layout), for a 6.18 kernel"
        );
        assert_eq!(
            r.notes,
            [
                "--reformat /=ext4: rEFInd reads the kernels from it through an EFI driver on the ESP, which comes back as it was, and the dump doesn't list the ESP's files: unless the ESP has a ext4 driver (EFI/refind/drivers_*/; rEFInd has none for XFS), the restored system won't boot",
                "--reformat /=ext4: the layout doesn't list the source's packages, so whether it has e2fsprogs isn't known",
                "--reformat /=ext4: the label \"a-long-label-here\" is cut to \"a-long-label-her\", ext4's limit; what names it by its old label (fstab's LABEL= or /dev/disk/by-label/, root=LABEL=, a mount unit's What=) is made to name it by its UUID",
                "--reformat /=ext4: the swap file /home/swap is on it",
                "--reformat /data=xfs: the layout doesn't list the source's packages, so whether it has xfsprogs isn't known",
                first.as_str(),
                "fstab's /: ext4 with noatime (pass 1)",
                "fstab's /home: a directory of / now (--reformat /=ext4)",
                "fstab's /var/cache: a directory of / now (--reformat /=ext4)",
                "fstab's /var/log: a directory of / now (--reformat /=ext4)",
                "fstab's other line for /var/log (UUID=x, btrfs) goes too: at boot it would cover the files restored there, or stop the boot if its disk is missing",
                "fstab's other line for /home (UUID=v, btrfs) goes too: at boot it would cover the files restored there, or stop the boot if its disk is missing",
                "reformat nvme0n1p2: subvolumes @, @/var/lib/portables, @snapshots become plain directories",
                "reformat nvme0n1p2: subvolume srv/data isn't mounted, and the mount at /srv covers where it lies (/srv/data, below /), so it isn't in the backup; it isn't recreated",
                "reformat nvme0n1p2: subvolume srv/more isn't mounted, and the mount at /srv covers where it lies (/srv/more, below /), so it isn't in the backup; it isn't recreated",
                "reformat nvme0n1p2: snapshot .snapshots/7/snapshot isn't recreated: ext4 has no btrfs snapshots, so the restore leaves out /.snapshots/7/snapshot",
                "reformat nvme0n1p2: /@cache is a mounted subvolume seen again; the restore leaves it out",
                "reformat nvme0n1p2: /@home is a mounted subvolume seen again; the restore leaves it out",
                "reformat nvme0n1p2: /@log is a mounted subvolume seen again; the restore leaves it out",
                "reformat nvme0n1p2: chattr C and c and btrfs.* xattrs don't come along (ext4 refuses them; rustic-bko warns in load.log)",
                "reformat nvme0n1p2: GRUB's environment block in btrfs's reserved area (next_entry=1 saved= a=b c) has no place on ext4: boot moves its variables into grubenv and takes out grubenv's env_block=",
                "reformat: boot rewrites fstab and the kernel command lines (rootflags=, rootfstype=), then checks that the initramfs images it can list have the new type's module",
                "reformat sda1: ext4 w -> xfs (same UUID); its features: mkfs.xfs's lts_6.12 profile (the oldest installed kernel is 6.18)",
                "fstab's /data: xfs with defaults (pass 0); acl dropped",
                "reformat: boot rewrites fstab for /data",
            ]
        );
        // Each change's first says what it is about; the others are plain.
        let (own, plain): (Vec<&Note>, Vec<&Note>) =
            r.notes.iter().partition(|n| n.code == NoteCode::Reformat);
        let own = own.iter().map(|n| Value::Obj(n.fields.clone()).compact());
        assert_eq!(
            own.collect::<Vec<_>>(),
            [
                r#"{"mount":"/","from":"btrfs","to":"ext4"}"#,
                r#"{"mount":"/data","from":"ext4","to":"xfs"}"#,
            ]
        );
        let is_plain = |n: &&Note| n.code == NoteCode::Other && n.fields.is_empty();
        assert!(plain.iter().all(is_plain));

        // A block without variables.
        let v = set(&eos(), &format!("{PART2}.grub_env_block"), json("{}"));
        let text = "reformat nvme0n1p2: GRUB's environment block in btrfs's reserved area (no variables) has no place on xfs: boot moves its variables into grubenv and takes out grubenv's env_block=";
        assert!(done(&v, "/", "xfs").notes.has_text(text));
    }

    /// Onto btrfs, each swap file on it is made again.
    #[test]
    fn notes_of_an_ext4_onto_btrfs() {
        // autorewritten
        let swap = r#"{"file": "/data/swap", "type": "file"}"#;
        let v = add(&split(""), "storage.swaps", &[swap]);
        let made_again = format!(
            "reformat sda4: the swap file /data/swap is made again, as btrfs swaps only on a file without copy-on-write: boot's rewrite empties it, sets chattr +C (no copy-on-write, so no compression), fallocates it to its restored size and runs mkswap with its UUID, label and page size, kept first in {}/rewrite so that a boot run again after a failed step makes it too; its owner, mode, xattrs and times stay",
            crate::load::RUN_DIR
        );
        assert_eq!(
            done(&v, "/data", "btrfs").notes,
            [
                "reformat sda4: ext4 DATA -> btrfs (same UUID); its features: mkfs.btrfs's defaults, for a 6.12 kernel",
                "fstab's /data: btrfs with nofail (pass 0); discard dropped",
                made_again.as_str(),
                "reformat: boot rewrites fstab for /data",
            ]
        );
        // Nothing dropped, nothing said of it.
        let r = done(&v, "/boot", "xfs");
        assert_eq!(r.notes[1].text, "fstab's /boot: xfs with defaults (pass 0)");
    }

    /// Audit meta-1's plan note (VM 2a, al.1 rfx): a subvolume that lies
    /// below a mount (@/srv/data at /srv/data, below /), where another
    /// filesystem mounted at /srv covers it, isn't said to be "nor below a
    /// mount" (`all_the_notes_in_their_order` has the note).
    #[test]
    fn a_subvolume_another_mount_covers() {
        // autorewritten
        let below = [
            r#"{"id": 270, "path": "@/srv/data"}"#,
            r#"{"id": 271, "path": "@/srv/more"}"#,
        ];
        let v = eos_with(&below, &[]);
        let covered = change(&set(&v, "storage.fstab.0.file", "/srv"), "/", "ext4");
        let unmounted = ["@snapshots", "@/srv/data", "@/srv/more"];
        assert_eq!(covered.unmounted, unmounted);
        let hidden = ["/srv/data", "/srv/more"].map(|path| Hidden {
            subvol: format!("@{path}"),
            at: "/".into(),
            path: path.into(),
            by: "/srv".into(),
        });
        assert_eq!(covered.hidden, hidden);
        // With nothing mounted at /srv, they are directories of /'s.
        let c = change(&v, "/", "ext4");
        assert!(c.hidden.is_empty());
        let nested = ["@/var/lib/portables", "@/srv/data", "@/srv/more"];
        assert_eq!(c.nested, nested);
    }

    /// Audit meta-1, by --reformat's route: with the top level at /, @home
    /// shows again at /@home, an alias left out; but where another
    /// filesystem (the ESP here) was mounted at /@home the backup holds its
    /// files there, so it is no alias, and one mounted below it (at
    /// /@home/efi) is let through again after the alias's exclusion.
    #[test]
    fn another_filesystem_on_or_below_an_alias_is_restored() {
        // autorewritten
        let check = |esp: &str, aliases: &[&str], globs: &[&str]| {
            let v = set(&eos(), "storage.fstab.1.options", "noatime");
            let v = set(&v, "storage.fstab.0.file", esp);
            let r = done(&v, "/", "ext4");
            assert_eq!(r.changes[0].aliases, aliases, "{esp}");
            assert_eq!(r.restore_globs(), globs, "{esp}");
            let written = Value::from(strings(globs));
            assert_eq!(at(&apply(v, &r), "load_reformat.restore_globs"), &written);
        };
        let all = ["/@cache", "/@home", "/@log"];
        check("/efi", &all, &["!/@cache/**", "!/@home/**", "!/@log/**"]);
        let but_home = ["!/@cache/**", "!/@log/**"];
        check("/@home", &["/@cache", "/@log"], &but_home);
        // The restore stage puts ** first for these.
        let let_through = [
            "!/@cache/**",
            "!/@home/**",
            "/@home/efi/**",
            "/@home/efi",
            "!/@log/**",
        ];
        check("/@home/efi", &all, &let_through);
    }

    /// Paths are literal in the globs, and each change's own mount points are
    /// let through below its aliases, each once.
    #[test]
    fn restore_globs_escape_and_let_through() {
        // autorewritten
        let c = Change {
            mount: "/a/m".into(),
            folded: strings(&["/a/g", "/b", "/a/f"]),
            aliases: strings(&["/a", "/[x]"]),
            snapshots: vec![("@s".into(), "/s*/{1}".into())],
            ..change(&eos(), "/", "ext4")
        };
        let mut none = c.clone();
        none.aliases.clear();
        let r = Reformat {
            changes: vec![c, none],
            mount_points: strings(&["/a/z", "/a/f", "/ab", "/a"]),
            ..Reformat::default()
        };
        let want = [
            "!/a/**",
            "/a/f/**",
            "/a/f",
            "/a/g/**",
            "/a/g",
            "/a/m/**",
            "/a/m",
            "/a/z/**",
            "/a/z",
            "!/\\[x\\]/**",
            "!/s\\*/\\{1\\}/**",
            "!/s\\*/\\{1\\}/**",
        ];
        assert_eq!(r.restore_globs(), want);
    }

    /// The whole edited layout: the device's new content, its btrfs entry and
    /// folded lines gone, its own line rewritten (to the new type, though the
    /// plan leaves `auto`), all else as it was, and `load_reformat` for the
    /// plan.
    #[test]
    fn the_layout_edited() {
        // autorewritten
        // A swap line of the same device, one of its that names no mount
        // point, and another's line for /, stay.
        let lines = [
            r#"{"spec": "/swap", "file": "/swap", "type": "swap", "resolves_to": "nvme0n1p2"}"#,
            r#"{"spec": "/dev/nvme0n1p2", "type": "btrfs", "resolves_to": "nvme0n1p2"}"#,
            r#"{"spec": "UUID=o", "file": "/", "type": "btrfs", "options": "noauto", "resolves_to": "sdz1"}"#,
        ];
        let v = add(&eos(), "storage.fstab", &lines);
        let v = set(&v, "storage.fstab.1.type", "auto");
        let r = done(&v, "/", "xfs");
        let c = &r.changes[0];
        assert_eq!(c.fstab_type, "auto");
        assert_eq!(c.folded, ["/home", "/var/cache", "/var/log", ""]);

        let features = Value::from(c.features.clone()).compact();
        let content = format!(
            r#"{{"type": "xfs", "usage": "filesystem", "uuid": "{UUID}", "label": "endeavouros", "features": {features}, "reformatted_from": "btrfs"}}"#
        );
        let mut want = set(&v, PART2, json(&content));
        for _ in 0..3 {
            want = unset(&want, "storage.fstab.2");
        }
        want = set(&want, "storage.fstab.1.type", "xfs");
        want = set(&want, "storage.fstab.1.options", "noatime");
        want = set(&want, "storage.btrfs", json("[]"));
        let notes = r.notes.to_json().compact();
        let was = at(&v, PART2).compact();
        let load_reformat = format!(
            r#"{{"problems": [], "notes": {notes}, "restore_globs": [], "was": {{"nvme0n1p2": {was}}}}}"#
        );
        want = set(&want, "load_reformat", json(&load_reformat));
        assert_eq!(apply(v, &r).compact(), want.compact());
    }

    #[test]
    fn a_new_btrfs_and_a_new_ext4_in_the_layout() {
        // autorewritten
        let v = split("");
        let r = work(&v, &[("/data", "btrfs"), ("/", "ext4")]);
        assert_eq!(r.changes.len(), 2, "{:?}", r.problems);
        let edited = apply(v, &r);
        let content = |part: &str| at(&edited, &format!("{part}.content")).compact();
        assert_eq!(
            content("storage.disks.0.partitions.3"),
            r#"{"type":"btrfs","usage":"filesystem","uuid":"DATA","label":null,"features":["extended_iref","skinny_metadata","no_holes"],"compat_ro_features":["free_space_tree"],"reformatted_from":"ext4"}"#
        );
        let root = content("storage.disks.0.partitions.2");
        let start = r#"{"type":"ext4","usage":"filesystem","uuid":"ROOT","label":"root","features":["has_journal","#;
        let end = r#""metadata_csum_seed"],"reformatted_from":"xfs"}"#;
        assert!(root.starts_with(start) && root.ends_with(end), "{root}");
        // ext4's root is checked first.
        let passno = at(&edited, "storage.fstab.0.passno");
        assert!(matches!(passno, Value::Int(1)), "{passno:?}");
        // What each was is kept.
        let was = at(&edited, "load_reformat.was").as_object().unwrap();
        let was: Vec<&str> = was.iter().map(|(dev, _)| dev.as_str()).collect();
        assert_eq!(was, ["sda4", "sda3"]);
    }

    /// From 8 GiB on, the orphan file has the 512 blocks that every mke2fs
    /// but 1.47.4 (2 blocks) makes by itself.  Under that, and without the
    /// feature, mke2fs is asked for nothing.
    #[test]
    fn a_new_ext4_of_8_gib_has_the_usual_orphan_file() {
        // autorewritten
        const GIB: u64 = 1 << 30;
        let made = |size: Option<u64>, v: &Value| {
            let r = done(v, "/", "ext4");
            let v = set(v, "storage.disks.0.partitions.1.size_bytes", size);
            let l = Layout::from_json(apply(v, &r)).unwrap();
            let c = l.content("nvme0n1p2").unwrap();
            let words = crate::load::commands::mke2fs("/dev/x", c).join(" ");
            (c.get_u64("orphan_file_blocks"), words)
        };
        let v = eos();
        let (blocks, words) = made(Some(8 * GIB), &v);
        assert_eq!(blocks, Some(512));
        let end = " -E orphan_file_size=512 /dev/x";
        assert!(words.ends_with(end), "{words}");
        for size in [Some(8 * GIB - 4096), None] {
            let (blocks, words) = made(size, &v);
            assert_eq!(blocks, None);
            let is_plain = words.contains(",orphan_file,") && !words.contains(" -E ");
            assert!(is_plain, "{words}");
        }
        // The restored system's e2fsprogs knows no orphan_file.
        let old = set(&v, "boot.packages.e2fsprogs", "1.46.5");
        let (blocks, words) = made(Some(8 * GIB), &old);
        assert_eq!(blocks, None);
        assert!(!words.contains("orphan_file"), "{words}");
    }

    /// Problems and notes travel through the edited layout with their codes
    /// (`codes::Coded`), for the plan to take back; what can't be done leaves
    /// the rest as it was.
    #[test]
    fn problems_travel_with_the_layout() {
        // autorewritten
        let v = eos();
        let r = work(&v, &[("/", "btrfs"), ("/srv", "xfs")]);
        let edited = apply(v.clone(), &r);
        assert_eq!(at(&edited, "storage"), at(&v, "storage"));
        let back = edited.arr_at(&["load_reformat", "problems"]).iter();
        let back: Vec<Problem> = back.filter_map(Problem::from_json).collect();
        assert_eq!(back, r.problems.0);
        assert_eq!(
            r.problems,
            [
                "--reformat /=btrfs: / is btrfs already",
                "--reformat /srv=xfs: no fstab entry mounts /srv",
            ]
        );
        assert_eq!(at(&edited, "load_reformat.was"), &json("{}"));
    }

    /// One that can't be done doesn't stop the next; the same device twice
    /// does, by whichever of its mount points.
    #[test]
    fn several_at_once() {
        // autorewritten
        let asked = [
            ("/data", "xfs"),
            ("/nope", "xfs"),
            ("/", "ext4"),
            ("/data", "btrfs"),
            ("/", "btrfs"),
        ];
        let r = work(&split(""), &asked);
        let made: Vec<&str> = r.changes.iter().map(|c| c.mount.as_str()).collect();
        assert_eq!(made, ["/data", "/"]);
        let want = [
            "--reformat /nope=xfs: no fstab entry mounts /nope",
            "--reformat /data=btrfs: sda4 is reformatted twice",
            "--reformat /=btrfs: sda3 is reformatted twice",
        ];
        assert_eq!(r.problems, want);
        let fields = ["mount", "type", "reason"].map(|k| r.problems[1].str_field(k));
        assert_eq!(fields, ["/data", "btrfs", "twice"].map(Some));

        let r = work(&eos(), &[("/", "xfs"), ("/home", "ext4")]);
        let text = "--reformat /home=ext4: nvme0n1p2 is reformatted twice";
        assert_eq!(r.problems, [text]);
    }

    /// Another filesystem's line that would be mounted at boot over a mount
    /// that is a directory now (QA 54): the restored fstab loses it, and the
    /// edited layout too, or the mount stage would put /home's files on that
    /// one.  It stays with `noauto` alone, of another type, and where the
    /// source had that one mounted there: the backup's files are its.
    #[test]
    fn a_line_over_a_folded_mount_goes_from_the_layout() {
        // autorewritten
        // V's line for /home, with /home's MOUNTS on the source: left in the
        // layout, or not, as the plan says.
        let stays = |ty: &str, options: &str, mounts: &[&str]| {
            let line = format!(
                r#"{{"spec": "UUID=v", "file": "/home", "type": "{ty}", "options": "{options}", "resolves_to": "sda1"}}"#
            );
            let mount = |m: &&str| format!(r#"{{"target": "/home", {m}}}"#);
            let mounts: Vec<String> = mounts.iter().map(mount).collect();
            let v = add(&eos(), "storage.fstab", &[line]);
            let v = add(&v, "storage.mounts", &mounts);
            let r = done(&v, "/", "xfs");
            let edited = apply(v, &r);
            let fstab = arr(&edited, &["storage", "fstab"]);
            let left = fstab.iter().any(|e| e.get_str("spec") == Some("UUID=v"));
            assert_eq!(fstab.len(), 2 + usize::from(left));
            assert_eq!(r.changes[0].covering.is_empty(), left);
            assert_eq!(r.notes.iter().any(|n| n.contains("UUID=v")), !left);
            left
        };
        let own = r#""device": "nvme0n1p2""#;
        let theirs = r#""device": "sda1""#;
        // Not on the dump's disks, and a bind mount of a directory of `/`.
        let elsewhere = r#""device": null"#;
        let bind = r#""device": "nvme0n1p2", "alias_of": "/""#;
        let null = r#""device": "nvme0n1p2", "alias_of": null"#;
        // The last one mounted there is on top.
        let own_on_top = [&[][..], &[own], &[theirs, own]];
        let covered = [
            &[theirs][..],
            &[own, theirs],
            &[own, elsewhere],
            &[own, bind],
            &[own, null],
        ];
        for (options, plain) in [
            ("defaults", false),
            ("nofail", false),
            ("noauto", true),
            ("ro,noauto", true),
            ("noauto,x-systemd.automount", false),
        ] {
            for mounts in own_on_top {
                let left = stays("btrfs", options, mounts);
                assert_eq!(left, plain, "{options} {mounts:?}");
                for ty in ["ext4", "auto"] {
                    assert!(stays(ty, options, mounts), "{ty} {options} {mounts:?}");
                }
            }
            for mounts in covered {
                assert!(stays("btrfs", options, mounts), "{options} {mounts:?}");
            }
        }
    }

    /// However fstab writes /home for either of them: a dump from before QA
    /// 24 has it as written, a later one as the kernel names it.
    #[test]
    fn a_line_over_a_folded_mount_goes_however_it_is_written() {
        // autorewritten
        let own = format!("UUID={UUID}");
        // Whether the dump is an older one, and what is on top at /home.
        let dumps = [
            (true, "nvme0n1p2"),
            (true, "sda1"),
            (false, "nvme0n1p2"),
            (false, "sda1"),
        ];
        for (ours, theirs) in [
            ("/home", "/home/"),
            ("/home/", "/home"),
            ("//home", "/./home"),
        ] {
            let other = format!("UUID=v {theirs} btrfs defaults 0 0\n");
            let text = format!(
                "{own} / btrfs subvol=/@ 0 0\n{own} {ours} btrfs subvol=/@home 0 0\n{other}"
            );
            for (is_older, on_top) in dumps {
                let line = |(e, as_written): (&crate::mounts::FstabEntry, &str)| {
                    let on = if e.spec == own { "nvme0n1p2" } else { "sda1" };
                    let mut e = e.to_json(Some(on));
                    if is_older {
                        e.put("file", as_written);
                    }
                    e
                };
                let lines = crate::mounts::parse_fstab(&text);
                let lines = lines.iter().zip(["/", ours, theirs]).map(line);
                let v = set(&eos(), "storage.fstab", lines.collect::<Vec<_>>());
                let mount = format!(r#"{{"target": "/home", "device": "{on_top}"}}"#);
                let v = add(&v, "storage.mounts", &[mount]);
                let r = done(&v, "/", "xfs");
                let is_said = r.notes.iter().any(|n| n.contains("UUID=v"));
                let left = arr(&apply(v, &r), &["storage", "fstab"]).len();
                // The boot stage's fstab as the layout's.
                let fstab = crate::load::rewrite::fstab(&text, &r.changes[0]).unwrap();
                let goes = on_top == "nvme0n1p2";
                let root = format!("{own}\t/\txfs\tdefaults\t0\t0\n");
                let want = if goes { root } else { root + &other };
                assert_eq!(
                    (fstab, left, is_said),
                    (want, 2 - usize::from(goes), goes),
                    "{ours}, {theirs}, older {is_older}, on top {on_top}"
                );
            }
        }
    }

    /// Nor one of a filesystem that is reformatted too: its own change keeps
    /// it, whichever is asked for first.
    #[test]
    fn a_line_over_a_folded_mount_may_be_reformatted_too() {
        // autorewritten
        let disk = r#"{"name": "sda", "partitions": [{"name": "sda1", "number": 1, "content": {"type": "btrfs", "uuid": "v"}}]}"#;
        let line = r#"{"spec": "UUID=v", "file": "/home", "type": "btrfs", "options": "defaults", "resolves_to": "sda1"}"#;
        let v = add(&eos(), "storage.disks", &[disk]);
        let v = add_first(&v, "storage.fstab", line);
        let text = format!(
            "UUID=v /home btrfs defaults 0 0\n\
             UUID={UUID} / btrfs subvol=/@,noatime 0 0\n\
             UUID={UUID} /home btrfs subvol=/@home 0 0\n\
             UUID={UUID} /var/cache btrfs subvol=/@cache 0 0\n\
             UUID={UUID} /var/log btrfs subvol=/@log 0 0\n"
        );
        let want =
            format!("UUID=v\t/home\text4\tdefaults\t0\t2\nUUID={UUID}\t/\txfs\tnoatime\t0\t0\n");
        for reformats in [
            [("/", "xfs"), ("/home", "ext4")],
            [("/home", "ext4"), ("/", "xfs")],
        ] {
            let r = work(&v, &reformats);
            assert!(r.problems.is_empty(), "{:?}", r.problems);
            assert!(r.changes.iter().all(|c| c.covering.is_empty()));
            let rewritten = r.changes.iter().fold(text.clone(), |text, c| {
                crate::load::rewrite::fstab(&text, c).unwrap()
            });
            assert_eq!(rewritten, want);
            let edited = apply(v.clone(), &r);
            let lines = arr(&edited, &["storage", "fstab"]).iter().map(fields);
            let lines: Vec<String> = lines
                .map(|[_, file, ty, options]| format!("{file} {ty} {options}"))
                .collect();
            let want = [
                "/home ext4 defaults",
                "/efi vfat fmask=0137,dmask=0027",
                "/ xfs noatime",
            ];
            assert_eq!(lines, want);
        }
    }

    /// `edited` edits once, and what the dump had stays known.
    #[test]
    fn edited_once() {
        // autorewritten
        let ask = [("/".to_string(), "ext4".to_string())];
        let layout = Layout::from_json(eos()).unwrap();
        assert!(edited(&layout, &[]).is_none());
        let done = edited(&layout, &ask).unwrap();
        assert!(edited(&done, &ask).is_none());

        let ty = |content: Option<&Value>| at(content.unwrap(), "type").compact();
        assert_eq!(ty(done.content("nvme0n1p2")), r#""ext4""#);
        assert_eq!(ty(dumped_content(&done, "nvme0n1p2")), r#""btrfs""#);
        assert_eq!(ty(dumped_content(&layout, "nvme0n1p2")), r#""btrfs""#);
        // One it doesn't change is as it is; and none there is none.
        assert_eq!(ty(dumped_content(&done, "nvme0n1p1")), r#""vfat""#);
        assert_eq!(dumped_content(&done, "sdz"), None);
    }
}
