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
use super::layout::{find_device, for_each_device_mut};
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

/// Whether PATH (in the restored system) is on C's filesystem: the source's
/// fstab mount holding it, the longest one above it, is C's mount or one
/// it folds.
pub fn holds(v: &Value, c: &Change, path: &str) -> bool {
    arr(v, &["storage", "fstab"])
        .iter()
        .filter_map(|e| e.get_str("file"))
        .filter(|file| file.starts_with('/') && under(path, file))
        .max_by_key(|file| file.len())
        .is_some_and(|file| file == c.mount || c.folded.iter().any(|f| f == file))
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

/// The swap files under ASKED's mount: refused, each, when the system
/// hibernates into one (the file moves, and `resume_offset=` with it), else
/// noted.
fn check_swap_files(v: &Value, asked: &Asked<'_>, notes: &mut Notes) -> Result<(), Problems> {
    // autorewritten
    let &Asked { mount, to, what } = asked;
    let hibernates = v
        .at(&["boot", "cmdline", "storage", "resume_offset"])
        .is_some_and(|offset| !offset.is_null());
    let files: Vec<&str> = arr(v, &["storage", "swaps"])
        .iter()
        .filter(|sw| sw.get_str("type") == Some("file"))
        .filter_map(|sw| sw.get_str("file"))
        .filter(|file| under(file, mount))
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
    check_swap_files(v, asked, &mut r.notes)?;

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
    let own_on_top = |file: &str| {
        arr(v, &["storage", "mounts"])
            .iter()
            .rfind(|m| s(m, "target").as_deref() == Some(file))
            .is_none_or(|m| {
                s(m, "device").as_deref() == Some(c.src.as_str()) && m.get("alias_of").is_none()
            })
    };
    arr(v, &["storage", "fstab"])
        .iter()
        .filter(|e| s(e, "resolves_to").is_none_or(|d| !srcs.contains(&d)))
        .map(fields)
        .filter(|[_, file, ty, options]| {
            let o: Vec<&str> = options.split(',').collect();
            *ty == c.from
                && c.folded.iter().any(|f| mount_point(f) == *file)
                && (!o.contains(&"noauto") || o.contains(&"x-systemd.automount"))
                && own_on_top(file)
        })
        .collect()
}

/// The plan's notes on change C: what it becomes, then each fstab entry,
/// subvolume, snapshot and alias it touches, what doesn't come along, and
/// what boot rewrites.
fn change_notes(v: &Value, c: &Change, notes: &mut Notes) {
    let first = format!(
        "reformat {}: {} {} -> {} (same UUID{}); its features: {}",
        c.src,
        c.from,
        c.uuid,
        c.to,
        c.label
            .as_ref()
            .map(|l| format!(", label {l:?}"))
            .unwrap_or_default(),
        c.features_from
    );
    notes.push(
        Note::new(NoteCode::Reformat, first)
            .with("mount", c.mount.as_str())
            .with("from", c.from.as_str())
            .with("to", c.to.as_str()),
    );
    let mut n = Vec::new();
    n.push(format!(
        "fstab's {}: {} with {} (pass {}){}",
        c.mount,
        c.fstab_type,
        c.options,
        c.passno,
        if c.dropped.is_empty() {
            String::new()
        } else {
            format!("; {} dropped", c.dropped.join(","))
        }
    ));
    for f in &c.folded {
        n.push(format!(
            "fstab's {f}: a directory of {} now (--reformat {}={})",
            c.mount, c.mount, c.to
        ));
    }
    for [spec, file, ty, _] in &c.covering {
        n.push(format!(
            "fstab's other line for {file} ({spec}, {ty}) goes too: at boot it would cover the files restored there, or stop the boot if its disk is missing"
        ));
    }
    if !c.nested.is_empty() {
        n.push(format!(
            "reformat {}: subvolumes {} become plain directories",
            c.src,
            c.nested.join(", ")
        ));
    }
    for u in &c.unmounted {
        match c.hidden.iter().find(|h| h.subvol == *u) {
            // Below a mount, but another covers its place there (audit
            // meta-1): the backup holds that one's files there.
            Some(h) => n.push(format!("reformat {}: subvolume {u} isn't mounted, and the mount at {} covers where it lies ({}, below {}), so it isn't in the backup; it isn't recreated", c.src, h.by, h.path, h.at)),
            None => n.push(format!("reformat {}: subvolume {u} isn't mounted, nor below a mount, so it isn't in the backup; it isn't recreated", c.src)),
        }
    }
    for (sv, b) in &c.snapshots {
        n.push(format!("reformat {}: snapshot {sv} isn't recreated: {} has no btrfs snapshots, so the restore leaves out {b}", c.src, c.to));
    }
    for a in &c.aliases {
        n.push(format!(
            "reformat {}: {a} is a mounted subvolume seen again; the restore leaves it out",
            c.src
        ));
    }
    if c.from == "btrfs" {
        n.push(format!("reformat {}: chattr C and c and btrfs.* xattrs don't come along ({} refuses them; rustic-bko warns in load.log)", c.src, c.to));
    }
    if let Some(b) = grub_env_block(v, c) {
        let vars: Vec<String> = b
            .as_object()
            .into_iter()
            .flatten()
            .map(|(k, x)| format!("{k}={}", x.as_str().unwrap_or_default()))
            .collect();
        let vars = if vars.is_empty() {
            "no variables".to_string()
        } else {
            vars.join(" ")
        };
        n.push(format!("reformat {}: GRUB's environment block in btrfs's reserved area ({vars}) has no place on {}: boot moves its variables into grubenv and takes out grubenv's env_block=", c.src, c.to));
    }
    if remakes_swapfiles(c) {
        for f in swap_files(v, c) {
            n.push(format!("reformat {}: the swap file {f} is made again, as btrfs swaps only on a file without copy-on-write: boot's rewrite empties it, sets chattr +C (no copy-on-write, so no compression), fallocates it to its restored size and runs mkswap with its UUID, label and page size, kept first in {}/rewrite so that a boot run again after a failed step makes it too; its owner, mode, xattrs and times stay", c.src, super::RUN_DIR));
        }
    }
    if c.mount == "/" {
        n.push("reformat: boot rewrites fstab and the kernel command lines (rootflags=, rootfstype=), then checks the initramfs has the new type's module".into());
    } else {
        n.push(format!("reformat: boot rewrites fstab for {}", c.mount));
    }
    notes.extend(n);
}

/// What --reformat changes, worked out from the source's layout, with its
/// storage.btrfs as load makes it (`layout::btrfs_load_makes`: a raw
/// snapshot's entry, a thin pool's own devices out), whether V is the dump
/// as read (load, rewrite) or a `Layout`'s (the --json plan's trials).
pub fn work_out(v: &Value, reformats: &[(String, String)]) -> Reformat {
    let mut r = Reformat::default();
    if reformats.is_empty() {
        return r;
    }
    let mut taken = v.clone();
    super::layout::btrfs_load_makes(&mut taken);
    let v = &taken;
    r.mount_points = shared::backup_mount_points(v);
    if let Some(p) = layout_refusal(v) {
        r.problems.push(p);
        return r;
    }
    let packages = v.at(&["boot", "packages"]);
    let kernel = oldest_kernel(v);
    for (mount, to) in reformats {
        if let Some(c) = one_change(v, &mut r, packages, kernel, mount, to) {
            r.changes.push(c);
        }
    }
    let srcs: Vec<String> = r.changes.iter().map(|c| c.src.clone()).collect();
    for c in &mut r.changes {
        c.covering = covering(v, c, &srcs);
    }
    for c in &r.changes {
        change_notes(v, c, &mut r.notes);
    }
    r
}

impl Reformat {
    /// The restore's exclusions, as --glob-file lines (`shared::Plan::globs`).
    pub fn restore_globs(&self) -> Vec<String> {
        // Escape literal paths with `shared::glob_literal` so metacharacters
        // (`[`, `]`, `*`, `?`, `{`, `}`, `\`) aren't parsed as wildcards.
        let mut g = Vec::new();
        for c in &self.changes {
            // A mount point below an alias, let through again after it
            // (`shared::alias_globs`): the restore stage puts `**` first.
            let mut mps: Vec<String> = self.mount_points.clone();
            mps.extend(std::iter::once(&c.mount).chain(&c.folded).cloned());
            mps.sort();
            mps.dedup();
            g.extend(c.aliases.iter().flat_map(|a| shared::alias_globs(a, &mps)));
            g.extend(
                c.snapshots
                    .iter()
                    .map(|(_, b)| format!("!{}/**", shared::glob_literal(b))),
            );
        }
        g
    }
}

/// The new content of a reformatted device, of SIZE bytes.
fn content(c: &Change, size: Option<u64>) -> Value {
    let mut o = Obj::new()
        .set("type", c.to.as_str())
        .set("usage", "filesystem")
        .set("uuid", c.uuid.as_str())
        .set("label", c.label.clone())
        .set(
            "features",
            c.features.iter().map(String::as_str).collect::<Vec<_>>(),
        );
    if c.to == "btrfs" {
        o = o.set(
            "compat_ro_features",
            c.compat_ro.iter().map(String::as_str).collect::<Vec<_>>(),
        );
    }
    // mke2fs chooses all of an ext4's sizes, but 1.47.4 a wrong one for this.
    if c.to == "ext4" && c.features.iter().any(|f| f == "orphan_file") {
        if let Some(n) = size.and_then(super::commands::new_ext_orphan_blocks) {
            o = o.set("orphan_file_blocks", n);
        }
    }
    o.set("reformatted_from", c.from.as_str()).build()
}

/// The layout every stage works from: each change's device holds its new
/// filesystem, its btrfs entry is gone, its fstab entry is rewritten and its
/// folded mounts are out, `covering` too.  R's problems and notes go in as
/// `load_reformat.{problems,notes}`, for the plan, and what the dump has of
/// each filesystem it changes as `load_reformat.was` (`dumped_content`).  Its
/// storage.btrfs is as load makes it (`work_out`'s).
pub fn apply(mut v: Value, r: &Reformat) -> Value {
    super::layout::btrfs_load_makes(&mut v);
    let mut was = Obj::new().build();
    for c in &r.changes {
        for_each_device_mut(&mut v, |d| {
            if d.get("name").and_then(Value::as_str) == Some(c.src.as_str()) {
                if let Some(old) = d.get("content") {
                    was.put(&c.src, old.clone());
                }
                let size = d.get("size_bytes").and_then(Value::as_u64);
                d.put("content", content(c, size));
            }
        });
        if let Some(list) = v
            .at_mut(&["storage", "btrfs"])
            .and_then(Value::as_array_mut)
        {
            list.retain(|f| f.get("uuid").and_then(Value::as_str) != Some(c.uuid.as_str()));
        }
        if let Some(list) = v
            .at_mut(&["storage", "fstab"])
            .and_then(Value::as_array_mut)
        {
            list.retain(|e| {
                !(e.get("resolves_to").and_then(Value::as_str) == Some(c.src.as_str())
                    && e.get("file")
                        .and_then(Value::as_str)
                        .is_some_and(|f| c.folded.iter().any(|x| x == f)))
                    && !c.covering.contains(&fields(e))
            });
            for e in list.iter_mut() {
                if e.get("resolves_to").and_then(Value::as_str) == Some(c.src.as_str())
                    && e.get("file").and_then(Value::as_str) == Some(c.mount.as_str())
                {
                    e.put("type", c.to.as_str());
                    e.put("options", c.options.as_str());
                    e.put("passno", Value::Int(c.passno as i64));
                }
            }
        }
    }
    // Problems and notes with their codes (codes::Coded::to_json), for the
    // plan to take back (commands.rs, build).
    let problems: Vec<Value> = r.problems.iter().map(Problem::to_json).collect();
    let notes: Vec<Value> = r.notes.iter().map(Note::to_json).collect();
    v.put(
        "load_reformat",
        Obj::new()
            .set("problems", problems)
            .set("notes", notes)
            .set("restore_globs", r.restore_globs())
            .set("was", was)
            .build(),
    );
    v
}

/// What the dump found on the device DEV of LAYOUT, which --reformat may have
/// edited: a disk has that until it is formatted, not what --reformat makes.
pub(crate) fn dumped_content<'a>(
    layout: &'a crate::load::layout::Layout,
    dev: &str,
) -> Option<&'a Value> {
    let was = layout.v.at(&["load_reformat", "was", dev]);
    was.or_else(|| layout.content(dev))
}

/// LAYOUT as the stages work from it with OPTS's --reformats: edited once
/// (`load::run` does it; `load_reformat` marks it done), else as it is.
pub fn edited(
    layout: &crate::load::layout::Layout,
    reformats: &[(String, String)],
) -> Option<crate::load::layout::Layout> {
    if reformats.is_empty() || layout.v.get("load_reformat").is_some() {
        return None;
    }
    crate::load::layout::Layout::from_json(apply(layout.v.clone(), &work_out(&layout.v, reformats)))
        .ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::load::layout::sample;

    /// fstab's `subvol=` names the subvolume as libmount gives it to the
    /// kernel, its \040 a space (audit records-2); the recorded options,
    /// which the rewritten fstab keeps (`generic_options`), stay escaped.
    #[test]
    fn mounted_subvolume_decodes_fstab_escapes() {
        assert_eq!(
            mounted_subvolume("defaults,subvol=/@VirtualBox\\040VMs", &Value::Null),
            "@VirtualBox VMs"
        );
        assert_eq!(mounted_subvolume("subvol=@home", &Value::Null), "@home");
        let e = crate::mounts::parse_fstab(
            "UUID=x /a\\040b btrfs subvol=@a\\040b,comment=my\\040disk 0 0\n",
        );
        assert_eq!(e[0].file, "/a b");
        assert_eq!(e[0].options, "subvol=@a\\040b,comment=my\\040disk");
        assert_eq!(
            generic_options(&e[0].options).0,
            "comment=my\\040disk"
        );
    }

    fn eos() -> Value {
        crate::json::parse(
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
        .unwrap()
    }

    /// A line's subvol= or subvolid= in quotes, after another one, or before one
    /// from a quote on that isn't closed, is read as it is alone: @home is
    /// folded, not left out as mounted nowhere.
    #[test]
    fn quoted_and_repeated_subvol() {
        let with = |home: &str| {
            let j = eos().compact();
            let quoted = home.replace('"', r#"\""#);
            assert!(j.contains("subvol=/@home,"), "{j}");
            let j = j.replace("subvol=/@home,", &format!("{quoted},"));
            let v = crate::json::parse(&j).unwrap();
            let r = work_out(&v, &re(&[("/", "xfs")]));
            assert!(r.problems.is_empty(), "{:?}", r.problems);
            let path = grub_path(&v, &r.changes[0], "/@home/grub", false);
            (r, path)
        };
        let want = with("subvol=/@home");
        assert_eq!(want.1.as_deref(), Some("/home/grub"));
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

    fn re(a: &[(&str, &str)]) -> Vec<(String, String)> {
        a.iter()
            .map(|(m, t)| (m.to_string(), t.to_string()))
            .collect()
    }

    #[test]
    fn endeavouros_btrfs_onto_xfs() {
        let r = work_out(&eos(), &re(&[("/", "xfs")]));
        assert!(r.problems.is_empty(), "{:?}", r.problems);
        let c = &r.changes[0];
        assert_eq!(
            (c.src.as_str(), c.from.as_str(), c.to.as_str()),
            ("nvme0n1p2", "btrfs", "xfs")
        );
        assert_eq!(c.folded, ["/home", "/var/cache", "/var/log"]);
        assert_eq!(c.nested, ["@/var/lib/portables"]);
        assert_eq!(c.unmounted, ["@snapshots"]);
        assert_eq!(c.options, "noatime");
        assert_eq!(c.dropped, ["subvol=/@", "compress=zstd"]);
        assert_eq!(c.passno, 0);
        assert_eq!(c.label.as_deref(), Some("endeavouros"));
        assert!(c.features_from.contains("lts_6.12"), "{}", c.features_from);
        assert!(
            c.features.contains(&"rmapbt".to_string())
                && c.features.contains(&"nrext64".to_string())
        );
        // As the XFS probe names a v5 superblock's, so that format's read-back holds.
        assert!(
            c.features.contains(&"attr2".to_string())
                && c.features.contains(&"projid32bit".to_string())
        );
        assert!(c.snapshots.is_empty() && c.aliases.is_empty());
        assert!(
            r.notes
                .iter()
                .any(|n| n.starts_with("fstab's /home: a directory of / now")),
            "{:?}",
            r.notes
        );

        let v = apply(eos(), &r);
        let fstab = v
            .at(&["storage", "fstab"])
            .and_then(Value::as_array)
            .unwrap();
        assert_eq!(fstab.len(), 2);
        assert_eq!(fstab[1].get("type").and_then(Value::as_str), Some("xfs"));
        assert_eq!(
            fstab[1].get("options").and_then(Value::as_str),
            Some("noatime")
        );
        assert_eq!(
            v.at(&["storage", "btrfs"])
                .and_then(Value::as_array)
                .map(Vec::len),
            Some(0)
        );
        let c2 = v
            .at(&["storage", "disks", "0", "partitions", "1", "content"])
            .unwrap();
        assert_eq!(c2.get("type").and_then(Value::as_str), Some("xfs"));
        assert_eq!(
            c2.get("uuid").and_then(Value::as_str),
            Some("1b64a017-659b-4484-bf36-b97f639c3c35")
        );
        assert_eq!(
            v.at(&["load_reformat", "problems"])
                .and_then(Value::as_array)
                .map(Vec::len),
            Some(0)
        );
    }

    #[test]
    fn xfs_profile_follows_the_oldest_kernel() {
        let old =
            crate::json::parse(&eos().compact().replace("6.18.60-1-lts", "6.1.115-1-lts")).unwrap();
        let c = &work_out(&old, &re(&[("/", "xfs")])).changes[0];
        assert!(c.features_from.contains("lts_6.1 "), "{}", c.features_from);
        assert!(!c.features.contains(&"rmapbt".to_string()));
        let ancient =
            crate::json::parse(&eos().compact().replace("6.18.60-1-lts", "4.14.1")).unwrap();
        let r = work_out(&ancient, &re(&[("/", "xfs")]));
        assert!(
            r.problems[0].contains("older than mkfs.xfs's oldest profile"),
            "{:?}",
            r.problems
        );
    }

    #[test]
    fn ext4_features_and_label() {
        let r = work_out(
            &crate::json::parse(
                &eos()
                    .compact()
                    .replace("\"endeavouros\"}", "\"a-long-label-here\"}"),
            )
            .unwrap(),
            &re(&[("/", "ext4")]),
        );
        let c = &r.changes[0];
        assert_eq!(c.passno, 1);
        assert!(
            c.features.contains(&"orphan_file".to_string())
                && c.features.contains(&"metadata_csum_seed".to_string())
        );
        assert_eq!(c.label.as_deref(), Some("a-long-label-her"));
        assert!(r.notes.iter().any(|n| n.contains("is cut to")));
    }

    /// From 8 GiB on, the orphan file has the 512 blocks that every mke2fs
    /// but 1.47.4 (2 blocks) makes by itself.  Under that, and without the
    /// feature, mke2fs is asked for nothing.
    #[test]
    fn a_new_ext4_of_8_gib_has_the_usual_orphan_file() {
        const GIB: u64 = 1 << 30;
        let made = |size: Option<u64>, v: &Value| {
            let r = work_out(v, &re(&[("/", "ext4")]));
            let mut v = v.clone();
            for_each_device_mut(&mut v, |d| {
                if d.get("name").and_then(Value::as_str) == Some(r.changes[0].src.as_str()) {
                    d.put("size_bytes", size);
                }
            });
            let l = crate::load::layout::Layout::from_json(apply(v, &r)).unwrap();
            let c = l.content(&r.changes[0].src).unwrap().clone();
            let words = crate::load::commands::mke2fs("/dev/x", &c).join(" ");
            (c.get("orphan_file_blocks").and_then(Value::as_u64), words)
        };
        let v = eos();
        let (n, words) = made(Some(8 * GIB), &v);
        assert_eq!(n, Some(512));
        assert!(
            words.ends_with(" -E orphan_file_size=512 /dev/x"),
            "{words}"
        );
        for size in [Some(8 * GIB - 4096), None] {
            let (n, words) = made(size, &v);
            assert_eq!(n, None);
            assert!(
                words.contains(",orphan_file,") && !words.contains(" -E "),
                "{words}"
            );
        }
        // The restored system's e2fsprogs knows no orphan_file.
        let old = v
            .compact()
            .replace(r#""e2fsprogs":"1.47"#, r#""e2fsprogs":"1.46"#);
        let old = crate::json::parse(&old).unwrap();
        assert_ne!(old.compact(), v.compact());
        let (n, words) = made(Some(8 * GIB), &old);
        assert_eq!(n, None);
        assert!(!words.contains("orphan_file"), "{words}");
    }

    #[test]
    fn refusals() {
        let v = eos();
        let p = |a: &[(&str, &str)]| work_out(&v, &re(a)).problems;
        assert!(p(&[("/srv", "xfs")])[0].contains("no fstab entry mounts /srv"));
        assert!(p(&[("/efi", "xfs")])[0].contains("is vfat"));
        assert!(p(&[("/", "btrfs")])[0].contains("is btrfs already"));
        assert!(p(&[("/home", "xfs")])[0].contains("mounted at / too, which isn't under /home"));
        let no_tools =
            crate::json::parse(&v.compact().replace("\"xfsprogs\":\"7.2.1-1\",", "")).unwrap();
        assert!(
            work_out(&no_tools, &re(&[("/", "xfs")])).problems[0]
                .contains("doesn't have xfsprogs installed")
        );
        // GRUB reads Debian 13's / (no /boot of its own here would) -- the
        // sample has /boot on ext4 apart, so / is free; /boot isn't.
        let deb = crate::json::parse(&sample::bios_mbr()).unwrap();
        assert!(work_out(&deb, &re(&[("/boot", "xfs")])).problems[0].contains("GRUB reads /boot"));
        let r = work_out(&deb, &re(&[("/boot", "btrfs")]));
        assert!(
            r.problems[0].contains("GRUB reads /boot"),
            "{:?}",
            r.problems
        );
    }

    /// Every refusal is `reformat_refused`, its reason the table's, about
    /// the mount and type asked for; the change's own note is `reformat`;
    /// and both travel through the edited layout with their codes.
    #[test]
    fn refusals_carry_their_codes() {
        use crate::load::codes::ProblemCode;
        let v = eos();
        let one = |v: &Value, a: &[(&str, &str)]| {
            let r = work_out(v, &re(a));
            assert!(
                !r.problems.is_empty()
                    && r.problems
                        .iter()
                        .all(|p| p.code == ProblemCode::ReformatRefused),
                "{a:?}: {:?}",
                r.problems
            );
            let p = r.problems[0].clone();
            (
                p.str_field("reason").unwrap_or("").to_string(),
                p.str_field("mount").map(str::to_string),
                p.str_field("type").map(str::to_string),
                p.text.clone(),
            )
        };
        let (r, m, t, text) = one(&v, &[("/efi", "xfs")]);
        assert_eq!(
            (r.as_str(), m.as_deref(), t.as_deref()),
            ("not_convertible", Some("/efi"), Some("xfs"))
        );
        assert!(
            text.starts_with("--reformat /efi=xfs: /efi is vfat"),
            "{text}"
        );
        assert_eq!(one(&v, &[("/", "btrfs")]).0, "same_type");
        assert_eq!(one(&v, &[("/home", "xfs")]).0, "mounted_elsewhere");
        assert_eq!(one(&v, &[("/srv", "xfs")]).0, "other");
        let no_tools =
            crate::json::parse(&v.compact().replace("\"xfsprogs\":\"7.2.1-1\",", "")).unwrap();
        assert_eq!(one(&no_tools, &[("/", "xfs")]).0, "no_fsck");
        let deb = crate::json::parse(&sample::bios_mbr()).unwrap();
        assert_eq!(one(&deb, &[("/boot", "xfs")]).0, "grub_reads");
        let nixos = crate::json::parse(
            &eos()
                .compact()
                .replace(r#""id":"endeavouros""#, r#""id":"nixos""#),
        )
        .unwrap();
        let (r, m, ..) = one(&nixos, &[("/", "xfs")]);
        assert_eq!((r.as_str(), m), ("own_tools", None));
        // KDE Linux: its tree is the btrfs top level, no fstab (load/kdelinux.rs).
        let kde = crate::json::parse(&eos().compact().replace(
            r#""boot":{"#,
            r#""boot":{"sysupdate":{"kdelinux":{"layout":"rootfsv3-etc-mstack"}},"#,
        ))
        .unwrap();
        let p = &work_out(&kde, &re(&[("/", "xfs")])).problems[0];
        assert!(
            p.text.contains("--reformat isn't built for KDE Linux"),
            "{}",
            p.text
        );
        // SteamOS: no fstab, and GRUB and the partsets name each filesystem.
        let deck = crate::json::parse(
            &eos()
                .compact()
                .replace(r#""id":"endeavouros""#, r#""id":"steamos""#),
        )
        .unwrap();
        assert_eq!(one(&deck, &[("/", "xfs")]).0, "own_tools");
        // Not about one mount: mount and type are there, null.
        let p = &work_out(&nixos, &re(&[("/", "xfs")])).problems[0];
        assert_eq!(
            p.fields
                .iter()
                .map(|(k, v)| (k.as_str(), v.is_null()))
                .collect::<Vec<_>>(),
            [("mount", true), ("type", true), ("reason", false)]
        );
        let bsd = crate::json::parse(
            &eos()
                .compact()
                .replace(r#""os":{"#, r#""os":{"family":"freebsd","#),
        )
        .unwrap();
        assert_eq!(one(&bsd, &[("/", "xfs")]).0, "not_linux");
        // The change's note, and the trip through the edited layout.
        let ok = work_out(&v, &re(&[("/", "xfs")]));
        assert!(ok.problems.is_empty(), "{:?}", ok.problems);
        let n = &ok.notes[0];
        assert_eq!(
            (
                n.code,
                n.str_field("mount"),
                n.str_field("from"),
                n.str_field("to")
            ),
            (NoteCode::Reformat, Some("/"), Some("btrfs"), Some("xfs"))
        );
        let edited = apply(
            v.clone(),
            &work_out(&v, &re(&[("/", "btrfs"), ("/srv", "xfs")])),
        );
        let back: Vec<Problem> = edited
            .arr_at(&["load_reformat", "problems"])
            .iter()
            .filter_map(Problem::from_json)
            .collect();
        assert_eq!(
            back.iter()
                .map(|p| (p.code, p.str_field("reason")))
                .collect::<Vec<_>>(),
            [
                (ProblemCode::ReformatRefused, Some("same_type")),
                (ProblemCode::ReformatRefused, Some("other"))
            ]
        );
        assert_eq!(
            apply(v.clone(), &work_out(&v, &re(&[("/", "btrfs")])))
                .arr_at(&["load_reformat", "problems"])[0]
                .get_str("text"),
            Some("--reformat /=btrfs: / is btrfs already")
        );
        let edited_twice = apply(edited.clone(), &Reformat::default());
        assert_eq!(one(&edited_twice, &[("/", "xfs")]).0, "edited");
    }

    /// Audit meta-1, by --reformat's route: with the top level at /, @home
    /// shows again at /@home, an alias left out; but where another
    /// filesystem (the ESP here) was mounted at /@home the backup holds its
    /// files there, so it is no alias, and one mounted below it (at
    /// /@home/efi) is let through again after the alias's exclusion.
    #[test]
    fn another_filesystem_on_or_below_an_alias_is_restored() {
        let top = eos()
            .compact()
            .replace("subvol=/@,noatime", "noatime");
        let globs = |text: &str| {
            let r = work_out(&crate::json::parse(text).unwrap(), &re(&[("/", "ext4")]));
            assert!(r.problems.is_empty(), "{:?}", r.problems);
            (r.changes[0].aliases.clone(), r.restore_globs())
        };
        let (aliases, g) = globs(&top);
        assert!(aliases.contains(&"/@home".to_string()), "{aliases:?}");
        assert!(g.contains(&"!/@home/**".to_string()), "{g:?}");
        assert!(g.iter().all(|x| x.starts_with('!')), "{g:?}");

        let (aliases, g) = globs(&top.replace(r#""file":"/efi""#, r#""file":"/@home""#));
        assert!(!aliases.contains(&"/@home".to_string()), "{aliases:?}");
        assert!(!g.iter().any(|x| x.starts_with("!/@home")), "{g:?}");

        let (aliases, g) = globs(&top.replace(r#""file":"/efi""#, r#""file":"/@home/efi""#));
        assert!(aliases.contains(&"/@home".to_string()), "{aliases:?}");
        let at = g.iter().position(|x| x == "!/@home/**").expect("the alias's exclusion");
        assert_eq!(g[at + 1..at + 3], ["/@home/efi/**", "/@home/efi"], "{g:?}");
        // The restore stage puts ** first for these.
        let v = apply(
            crate::json::parse(&top.replace(r#""file":"/efi""#, r#""file":"/@home/efi""#)).unwrap(),
            &work_out(
                &crate::json::parse(&top.replace(r#""file":"/efi""#, r#""file":"/@home/efi""#)).unwrap(),
                &re(&[("/", "ext4")]),
            ),
        );
        assert!(
            v.at(&["load_reformat", "restore_globs"])
                .and_then(Value::as_array)
                .is_some_and(|a| a.iter().any(|x| x.as_str() == Some("/@home/efi/**")))
        );
    }

    /// Audit meta-1's plan note (VM 2a, al.1 rfx): a subvolume that lies
    /// below a mount (@/srv/data at /srv/data, below /), where another
    /// filesystem mounted at /srv covers it, isn't said to be "nor below a
    /// mount": the note names the mount that covers it.  One that is below
    /// no mount (@snapshots) keeps its wording.
    #[test]
    fn a_subvolume_another_mount_covers_is_said_so() {
        let text = eos()
            .compact()
            .replace(
                r#"{"id":256,"path":"<FS_TREE>/@"}"#,
                r#"{"id":256,"path":"<FS_TREE>/@"},{"id":270,"path":"@/srv/data"}"#,
            )
            .replace(r#""file":"/efi""#, r#""file":"/srv""#);
        assert!(
            text.contains("@/srv/data") && text.contains(r#""file":"/srv""#),
            "{text}"
        );
        let r = work_out(&crate::json::parse(&text).unwrap(), &re(&[("/", "ext4")]));
        assert!(r.problems.is_empty(), "{:?}", r.problems);
        let c = &r.changes[0];
        assert_eq!(c.unmounted, ["@/srv/data", "@snapshots"]);
        assert_eq!(
            c.hidden,
            [shared::Hidden {
                subvol: "@/srv/data".into(),
                at: "/".into(),
                path: "/srv/data".into(),
                by: "/srv".into(),
            }]
        );
        let texts = r.notes.texts();
        let note = |sv: &str| {
            texts
                .iter()
                .filter(|n| n.contains(&format!("subvolume {sv} ")))
                .cloned()
                .collect::<Vec<_>>()
        };
        assert_eq!(
            note("@/srv/data"),
            [
                "reformat nvme0n1p2: subvolume @/srv/data isn't mounted, and the mount at /srv covers where it lies (/srv/data, below /), so it isn't in the backup; it isn't recreated"
            ],
            "{:?}",
            r.notes
        );
        assert!(
            !texts
                .iter()
                .any(|n| n.contains("@/srv/data") && n.contains("nor below a mount"))
        );
        assert_eq!(
            note("@snapshots"),
            [
                "reformat nvme0n1p2: subvolume @snapshots isn't mounted, nor below a mount, so it isn't in the backup; it isn't recreated"
            ]
        );
        // With nothing mounted at /srv, it is a directory of /'s, as before.
        let r = work_out(&eos(), &re(&[("/", "ext4")]));
        assert!(r.changes[0].hidden.is_empty(), "{:?}", r.changes[0]);
    }

    /// openSUSE's layout: the root is snapper's snapshot 1, seen again
    /// under /.snapshots, and snapshot 2 is in the backup as a full tree.
    #[test]
    fn snapper_snapshots_and_aliases_are_left_out() {
        let text = eos()
            .compact()
            .replace(r#"{"id":256,"path":"<FS_TREE>/@"}"#, r#"{"id":256,"path":"<FS_TREE>/@"},{"id":262,"path":"@/.snapshots","uuid":"u262"},{"id":263,"path":"@/.snapshots/1/snapshot","uuid":"u263"},{"id":264,"path":"@/.snapshots/2/snapshot","uuid":"u264","parent_uuid":"u263"}"#)
            .replace("subvol=/@,noatime", "subvol=/@/.snapshots/1/snapshot,noatime")
            .replace(
                r#"{"spec":"UUID=1b64a017-659b-4484-bf36-b97f639c3c35","file":"/home""#,
                r#"{"spec":"UUID=1b64a017-659b-4484-bf36-b97f639c3c35","file":"/.snapshots","type":"btrfs","options":"subvol=/@/.snapshots","passno":0,"resolves_to":"nvme0n1p2"},{"spec":"UUID=1b64a017-659b-4484-bf36-b97f639c3c35","file":"/home""#,
            );
        assert!(
            text.contains("/@/.snapshots/1/snapshot") && text.contains(r#""file":"/.snapshots""#),
            "{text}"
        );
        let r = work_out(&crate::json::parse(&text).unwrap(), &re(&[("/", "ext4")]));
        assert!(r.problems.is_empty(), "{:?}", r.problems);
        let c = &r.changes[0];
        assert_eq!(
            c.snapshots,
            [(
                "@/.snapshots/2/snapshot".to_string(),
                "/.snapshots/2/snapshot".to_string()
            )]
        );
        assert_eq!(c.aliases, ["/.snapshots/1/snapshot"]);
        assert!(
            c.unmounted.contains(&"@".to_string())
                && !c.nested.iter().any(|n| n.contains("snapshot")),
            "{c:?}"
        );
        assert_eq!(
            r.restore_globs(),
            ["!/.snapshots/1/snapshot/**", "!/.snapshots/2/snapshot/**"]
        );
        let v = apply(crate::json::parse(&text).unwrap(), &r);
        assert_eq!(
            v.at(&["load_reformat", "restore_globs"])
                .map(Value::compact)
                .as_deref(),
            Some(r#"["!/.snapshots/1/snapshot/**","!/.snapshots/2/snapshot/**"]"#)
        );
    }

    #[test]
    fn btrfs_features_and_other_systems() {
        let ext4 = eos()
            .compact()
            .replace(r#""type":"btrfs""#, r#""type":"ext4""#);
        let r = work_out(&crate::json::parse(&ext4).unwrap(), &re(&[("/", "btrfs")]));
        assert!(r.problems.is_empty(), "{:?}", r.problems);
        let v = apply(crate::json::parse(&ext4).unwrap(), &r);
        let c = v
            .at(&["storage", "disks", "0", "partitions", "1", "content"])
            .unwrap();
        assert_eq!(
            c.get("features").map(Value::compact).as_deref(),
            Some(r#"["extended_iref","skinny_metadata","no_holes"]"#)
        );
        assert_eq!(
            c.get("compat_ro_features").map(Value::compact).as_deref(),
            Some(r#"["free_space_tree"]"#)
        );
        let nixos = crate::json::parse(
            &eos()
                .compact()
                .replace(r#""id":"endeavouros""#, r#""id":"nixos""#),
        )
        .unwrap();
        assert!(
            work_out(&nixos, &re(&[("/", "xfs")])).problems[0].contains("isn't built for NixOS"),
            "{:?}",
            work_out(&nixos, &re(&[("/", "xfs")])).problems
        );
    }

    /// Another btrfs of the same fsid (a clone, its own storage.btrfs
    /// entry): refused whichever is listed first, and both entries stay, so
    /// the plan still says the two can't both be made.
    #[test]
    fn a_btrfs_with_a_twin_is_not_reformatted() {
        for first in [false, true] {
            let mut v = eos();
            let list = v
                .at_mut(&["storage", "btrfs"])
                .and_then(Value::as_array_mut)
                .unwrap();
            let twin = crate::json::parse(
                r#"{"uuid": "1b64a017-659b-4484-bf36-b97f639c3c35", "devices": ["sdb2"], "default_subvolume": {"id": 5}, "subvolumes": [{"id": 256, "path": "<FS_TREE>/@other"}]}"#,
            )
            .unwrap();
            list.insert(usize::from(!first), twin);
            let r = work_out(&v, &re(&[("/", "ext4")]));
            assert!(r.changes.is_empty(), "{:?}", r.changes);
            assert_eq!(r.problems.len(), 1, "{:?}", r.problems);
            assert_eq!(r.problems[0].str_field("reason"), Some("multi_device"));
            assert!(
                r.problems[0]
                    .text
                    .contains("two separate btrfs filesystems have the fsid"),
                "{}",
                r.problems[0].text
            );
            let edited = apply(v.clone(), &r);
            assert_eq!(
                edited.at(&["storage", "btrfs"]),
                v.at(&["storage", "btrfs"])
            );
        }
    }

    /// Another filesystem's line that would be mounted at boot over a mount
    /// that is a directory now (QA 54): the restored fstab loses it, and the
    /// edited layout too, or the mount stage would put /home's files on that
    /// one.  It stays with `noauto` alone, of another type, and where the
    /// source had that one mounted there: the backup's files are its.
    #[test]
    fn a_line_over_a_folded_mount_goes_from_the_layout() {
        // V's line for /home, with /home's MOUNTS on the source: left in the
        // layout, or not, as the plan says.
        let stays = |ty: &str, options: &str, mounts: &[&str]| {
            let mounts: Vec<String> = mounts
                .iter()
                .map(|m| format!(r#"{{"target": "/home", {m}}}"#))
                .collect();
            let text = eos().compact().replace(
                r#""fstab":["#,
                &format!(
                    r#""mounts": [{}], "fstab": [{{"spec": "UUID=v", "file": "/home", "type": "{ty}", "options": "{options}", "resolves_to": "sda1"}}, "#,
                    mounts.join(", ")
                ),
            );
            let v = crate::json::parse(&text).unwrap();
            let r = work_out(&v, &re(&[("/", "xfs")]));
            assert!(r.problems.is_empty(), "{:?}", r.problems);
            let v = apply(v, &r);
            let fstab = arr(&v, &["storage", "fstab"]);
            let left = fstab
                .iter()
                .any(|e| s(e, "spec").as_deref() == Some("UUID=v"));
            assert_eq!(fstab.len(), 2 + usize::from(left));
            let said = r.notes.iter().any(|n| n.contains("UUID=v"));
            assert_ne!(left, said, "{:?}", r.notes);
            left
        };
        let own = r#""device": "nvme0n1p2""#;
        let theirs = r#""device": "sda1""#;
        // Not on the dump's disks, and a bind mount of a directory of `/`.
        let (elsewhere, bind) = (
            r#""device": null"#,
            r#""device": "nvme0n1p2", "alias_of": "/""#,
        );
        for (options, plain) in [
            ("defaults", false),
            ("nofail", false),
            ("noauto", true),
            ("noauto,x-systemd.automount", false),
        ] {
            for mounts in [&[][..], &[own], &[theirs, own]] {
                assert_eq!(
                    stays("btrfs", options, mounts),
                    plain,
                    "{options} {mounts:?}"
                );
                assert!(stays("ext4", options, mounts), "{options} {mounts:?}");
            }
            for mounts in [
                &[theirs][..],
                &[own, theirs],
                &[own, elsewhere],
                &[own, bind],
            ] {
                assert!(stays("btrfs", options, mounts), "{options} {mounts:?}");
            }
        }
    }

    /// However fstab writes /home for either of them: a dump from before QA
    /// 24 has it as written, a later one as the kernel names it.
    #[test]
    fn a_line_over_a_folded_mount_goes_however_it_is_written() {
        let own = "UUID=1b64a017-659b-4484-bf36-b97f639c3c35";
        for [ours, theirs] in [
            ["/home", "/home/"],
            ["/home/", "/home"],
            ["//home", "/./home"],
        ] {
            let other = format!("UUID=v {theirs} btrfs defaults 0 0\n");
            let text = format!(
                "{own} / btrfs subvol=/@ 0 0\n{own} {ours} btrfs subvol=/@home 0 0\n{other}"
            );
            for (older, on_top, goes) in [
                (true, "nvme0n1p2", true),
                (true, "sda1", false),
                (false, "nvme0n1p2", true),
                (false, "sda1", false),
            ] {
                let lines = crate::mounts::parse_fstab(&text);
                let lines = lines.iter().zip(["/", ours, theirs]).map(|(e, file)| {
                    let on = if e.spec == own { "nvme0n1p2" } else { "sda1" };
                    let mut e = e.to_json(Some(on));
                    if older {
                        e.put("file", file);
                    }
                    e
                });
                let mut v = eos();
                let st = v.get_mut("storage").unwrap();
                st.put("fstab", lines.collect::<Vec<_>>());
                let mount = format!(r#"[{{"target": "/home", "device": "{on_top}"}}]"#);
                st.put("mounts", crate::json::parse(&mount).unwrap());
                let what = format!("{ours}, {theirs}, older {older}, on top {on_top}");
                let r = work_out(&v, &re(&[("/", "xfs")]));
                assert!(r.problems.is_empty(), "{what}: {:?}", r.problems);
                let said = r.notes.iter().any(|n| n.contains("UUID=v"));
                let v = apply(v, &r);
                let left = arr(&v, &["storage", "fstab"]).len();
                let fstab = crate::load::rewrite::fstab(&text, &r.changes[0]).unwrap();
                let root = format!("{own}\t/\txfs\tdefaults\t0\t0\n");
                let want = if goes { root } else { root + &other };
                assert_eq!(
                    (fstab, left, said),
                    (want, 2 - usize::from(goes), goes),
                    "{what}"
                );
            }
        }
    }

    /// Nor one of a filesystem that is reformatted too: its own change keeps
    /// it.
    #[test]
    fn a_line_over_a_folded_mount_may_be_reformatted_too() {
        let text = eos()
            .compact()
            .replace(
                r#""disks":["#,
                r#""disks": [{"name": "sda", "partitions": [{"name": "sda1", "number": 1, "content": {"type": "btrfs", "uuid": "v"}}]}, "#,
            )
            .replace(
                r#""fstab":["#,
                r#""fstab": [{"spec": "UUID=v", "file": "/home", "type": "btrfs", "options": "defaults", "resolves_to": "sda1"}, "#,
            );
        let v = crate::json::parse(&text).unwrap();
        for a in [
            [("/", "xfs"), ("/home", "ext4")],
            [("/home", "ext4"), ("/", "xfs")],
        ] {
            let r = work_out(&v, &re(&a));
            assert!(r.problems.is_empty(), "{:?}", r.problems);
            let mut fstab = "UUID=v /home btrfs defaults 0 0\n\
                UUID=1b64a017-659b-4484-bf36-b97f639c3c35 / btrfs subvol=/@,noatime 0 0\n\
                UUID=1b64a017-659b-4484-bf36-b97f639c3c35 /home btrfs subvol=/@home 0 0\n\
                UUID=1b64a017-659b-4484-bf36-b97f639c3c35 /var/cache btrfs subvol=/@cache 0 0\n\
                UUID=1b64a017-659b-4484-bf36-b97f639c3c35 /var/log btrfs subvol=/@log 0 0\n"
                .to_string();
            for c in &r.changes {
                fstab = crate::load::rewrite::fstab(&fstab, c).unwrap();
            }
            let want = "UUID=v\t/home\text4\tdefaults\t0\t2\n\
                UUID=1b64a017-659b-4484-bf36-b97f639c3c35\t/\txfs\tnoatime\t0\t0\n";
            assert_eq!(fstab, want);
            let v = apply(v.clone(), &r);
            let fstab = arr(&v, &["storage", "fstab"]).iter().map(fields);
            let fstab: Vec<String> = fstab
                .map(|[_, file, ty, _]| format!("{file} {ty}"))
                .collect();
            assert_eq!(fstab, ["/home ext4", "/efi vfat", "/ xfs"]);
        }
    }

    /// A btrfs whose reserved area holds GRUB's environment block (Leap
    /// 16's, `AnduinOS`'s, `BigLinux`'s GRUB): the new type has none, which the
    /// plan says; the block's mounts are the files it holds.
    #[test]
    fn grub_env_block_on_a_reformatted_btrfs() {
        let with = crate::json::parse(&eos().compact().replace(
            r#""label":"endeavouros"}"#,
            r#""label":"endeavouros","grub_env_block":{"next_entry":"1"}}"#,
        ))
        .unwrap();
        let r = work_out(&with, &re(&[("/", "ext4")]));
        assert!(r.problems.is_empty(), "{:?}", r.problems);
        let c = &r.changes[0];
        assert_eq!(
            grub_env_block(&with, c).map(|b| b.compact()).as_deref(),
            Some(r#"{"next_entry":"1"}"#)
        );
        assert!(r.notes.iter().any(|n| n == "reformat nvme0n1p2: GRUB's environment block in btrfs's reserved area (next_entry=1) has no place on ext4: boot moves its variables into grubenv and takes out grubenv's env_block="), "{:?}", r.notes);
        let none = work_out(&eos(), &re(&[("/", "ext4")]));
        assert!(grub_env_block(&eos(), &none.changes[0]).is_none());
        assert!(
            !none.notes.iter().any(|n| n.contains("environment block")),
            "{:?}",
            none.notes
        );
        // Which files are on it: / and what it folds, not the ESP.
        assert!(
            holds(&with, c, "/boot/grub/grubenv")
                && holds(&with, c, "/var/log/x")
                && holds(&with, c, "/home")
        );
        assert!(!holds(&with, c, "/efi/grub/grubenv") && !holds(&with, c, "/efi"));
    }

    /// GRUB's paths on the old btrfs, from its top level, as the new
    /// filesystem has them (the ESP stub's prefix=($root)'/@/boot/grub').
    #[test]
    fn grub_paths_out_of_the_subvolumes() {
        let v = eos();
        let c = work_out(&v, &re(&[("/", "ext4")])).changes.remove(0);
        let g = |p: &str| grub_path(&v, &c, p, false);
        assert_eq!(g("/@/boot/grub").as_deref(), Some("/boot/grub"));
        assert_eq!(
            g("/@/boot/grub/grub.cfg").as_deref(),
            Some("/boot/grub/grub.cfg")
        );
        assert_eq!(g("/@home/u/x").as_deref(), Some("/home/u/x"));
        assert_eq!(g("/@log").as_deref(), Some("/var/log"));
        assert_eq!(g("/@/").as_deref(), Some("/"));
        // A nested subvolume is a directory of its mount's.
        assert_eq!(
            g("/@/var/lib/portables/p").as_deref(),
            Some("/var/lib/portables/p")
        );
        // The top level isn't mounted; @snapshots isn't; @home's mount hides @/home.
        assert_eq!(g("/boot/grub"), None);
        assert_eq!(g("/@snapshots/1"), None);
        assert_eq!(g("/@/home/u"), None);
        assert_eq!(g("@/boot/grub"), None);
        // btrfs_relative_path: from the default subvolume (the top level here).
        assert_eq!(
            grub_path(&v, &c, "/@/boot/grub", true).as_deref(),
            Some("/boot/grub")
        );
        let def = crate::json::parse(&v.compact().replace(
            r#""default_subvolume":{"id":5}"#,
            r#""default_subvolume":{"id":256}"#,
        ))
        .unwrap();
        assert_eq!(grub_path(&def, &c, "/boot/grub2", true), None);
        assert_eq!(grub_path(&def, &c, "/boot/grub2", false), None);
        // Off ext4 or XFS, nothing moves.
        let ext4 = v.compact().replace(r#""type":"btrfs""#, r#""type":"ext4""#);
        let ext4 = crate::json::parse(&ext4).unwrap();
        let c2 = work_out(&ext4, &re(&[("/", "btrfs")])).changes.remove(0);
        assert_eq!(grub_path(&ext4, &c2, "/boot/grub", false), None);
    }

    /// The top level mounted beside the subvolumes (btrbk's subvolid=5 at
    /// /mnt/top): only a path in a subvolume is the old btrfs's; the new
    /// filesystem's /boot/grub, or the ESP's /EFI/..., is left as it is,
    /// so `grub_path` of its own answer is None.
    #[test]
    fn grub_paths_with_the_top_level_mounted() {
        let top = r#"{"spec": "UUID=1b64a017-659b-4484-bf36-b97f639c3c35", "file": "/mnt/top", "type": "btrfs", "options": "subvolid=5,noatime", "passno": 0, "resolves_to": "nvme0n1p2"},"#;
        let v = crate::json::parse(&eos().compact().replacen(
            r#""fstab":["#,
            &format!(r#""fstab":[{top}"#),
            1,
        ))
        .unwrap();
        let r = work_out(&v, &re(&[("/", "ext4")]));
        assert!(r.problems.is_empty(), "{:?}", r.problems);
        let c = &r.changes[0];
        assert!(c.folded.iter().any(|f| f == "/mnt/top"), "{:?}", c.folded);
        let g = |p: &str| grub_path(&v, c, p, false);
        assert_eq!(g("/@/boot/grub").as_deref(), Some("/boot/grub"));
        assert_eq!(g("/@home/u").as_deref(), Some("/home/u"));
        assert_eq!(g("/boot/grub"), None);
        assert_eq!(g("/boot/grub/grub.cfg"), None);
        assert_eq!(g("/EFI/BOOT/fbx64.efi"), None);
        assert_eq!(g("/"), None);
        assert_eq!(grub_path(&v, c, "/boot/grub", true), None);
        // A subvolume only the top level's mount holds is there.
        assert_eq!(g("/@snapshots/1").as_deref(), Some("/mnt/top/@snapshots/1"));
        // The top level at / (Void's subvol=/): nothing moves.
        let void = crate::json::parse(&eos().compact().replace("subvol=/@,", "subvol=/,")).unwrap();
        let cv = work_out(&void, &re(&[("/", "ext4")])).changes.remove(0);
        assert_eq!(grub_path(&void, &cv, "/boot/grub", false), None);
    }

    #[test]
    fn options() {
        assert_eq!(
            generic_options("subvol=/@,noatime,compress=zstd,x-systemd.device-timeout=0"),
            (
                "noatime,x-systemd.device-timeout=0".to_string(),
                vec!["subvol=/@".to_string(), "compress=zstd".to_string()]
            )
        );
        assert_eq!(generic_options("subvol=@").0, "defaults");
        // A comma in quotes; and a quote that isn't closed, with what is after it.
        for (open, is_kept) in [
            ("x-b=\"d,nofail", true),
            ("x-b=\"d,ro,discard=async", false),
        ] {
            let all = format!("x-a=\"b,c\",subvol=\"/a,ro\",noatime,{open}");
            let mut kept = "x-a=\"b,c\",noatime".to_string();
            let mut dropped = vec!["subvol=\"/a,ro\"".to_string()];
            if is_kept {
                kept = format!("{kept},{open}");
            } else {
                dropped.push(open.to_string());
            }
            assert_eq!(generic_options(&all), (kept, dropped));
        }
        assert_eq!(kernel_version("6.18.60-1-lts"), Some((6, 18)));
        assert_eq!(package_version("1:1.47.2-3"), Some((1, 47)));
    }

    /// What boots / on Slackware (and any LILO or ELILO) under --reformat
    /// of /: the initrd load can make again for the new type, and loader
    /// command lines it doesn't rewrite (`root_boot_refusal`).
    #[test]
    fn slackware_root_refusals() {
        let j = |t: &str| crate::json::parse(t).unwrap();
        let w = "--reformat /=ext4";
        let mk = |m: &str| {
            j(&format!(
                r#"{{"boot":{{"initramfs":{{"generator":"mkinitrd","mkinitrd":{m}}}}}}}"#
            ))
        };
        // 15.0's mkinitrd by its command line: made again (commands.rs).
        assert_eq!(
            root_boot_refusal(
                &mk(
                    r#"{"command_line":"/sbin/mkinitrd -c -k 5.15.19 -f xfs -m xfs","kernels":["5.15.19"]}"#
                ),
                w
            ),
            None
        );
        let r = |v: &Value| root_boot_refusal(v, w).unwrap_or_default();
        assert!(
            r(&mk(
                r#"{"command_line":"/sbin/mkinitrd -F -k 5.15.19","kernels":["5.15.19"]}"#
            ))
            .contains("its command (mkinitrd -F) reads /etc/mkinitrd.conf")
        );
        assert!(
            r(&mk(
                r#"{"command_line":null,"conf":"/etc/mkinitrd.conf","kernels":["5.15.19"]}"#
            ))
            .contains("there's no /boot/initrd-tree/command_line")
        );
        assert!(
            r(&mk(r#"{"command_line":"dracut -f","kernels":["5.15.19"]}"#))
                .contains("isn't a mkinitrd command")
        );
        assert!(
            r(&mk(r#"{"command_line":"mkinitrd -c -f xfs","kernels":[]}"#))
                .contains("no kernel has /lib/modules")
        );
        // -current's geninitrd: only by its command generator, which
        // probes the new filesystem.
        let geninitrd = |runs: &str| {
            j(&format!(
                r#"{{"boot":{{"initramfs":{{"generator":"geninitrd","geninitrd":{{"runs":"{runs}"}}}}}}}}"#
            ))
        };
        assert_eq!(
            root_boot_refusal(&geninitrd("mkinitrd_command_generator.sh"), w),
            None
        );
        assert!(r(&geninitrd("mkinitrd")).contains("GENERATOR=mkinitrd reads /etc/mkinitrd.conf"));
        assert!(r(&geninitrd("override")).contains("GENINITRD_OVERRIDE_SCRIPT"));
        // The huge kernel, no initrd: nothing to make; LILO's and ELILO's
        // append= (global or an image's, addappend= too) with the root's
        // type or options: refused.
        let none = r#""initramfs":{"generator":"none"}"#;
        assert_eq!(
            root_boot_refusal(
                &j(&format!(
                    r#"{{"boot":{{{none},"lilo":{{"conf":"/etc/lilo.conf","append":" vt.default_utf8=0","images":[{{"append":null}}]}}}}}}"#
                )),
                w
            ),
            None
        );
        assert!(r(&j(&format!(r#"{{"boot":{{{none},"lilo":{{"conf":"/etc/lilo.conf","append":" rootflags=noatime","images":[]}}}}}}"#))).contains("/etc/lilo.conf's append= gives the kernel rootflags=noatime"));
        assert!(r(&j(&format!(r#"{{"boot":{{{none},"lilo":{{"conf":"/etc/lilo.conf","images":[{{"addappend":"rootfs=ext4"}}]}}}}}}"#))).contains("gives the kernel rootfs=ext4"));
        assert!(r(&j(&format!(r#"{{"boot":{{{none},"elilo":{{"configs":[{{"conf":"EFI/BOOT/elilo.conf","images":[{{"append":"root=/dev/vda3 rootfstype=xfs"}}]}}]}}}}}}"#))).contains("EFI/BOOT/elilo.conf's append= gives the kernel rootfstype=xfs"));
    }
}
