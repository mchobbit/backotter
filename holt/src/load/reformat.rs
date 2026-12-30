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
pub use crate::fsprofiles::kernel_version;
use crate::fsprofiles::{EXT4_BASE, XFS_PROFILES};
use crate::json::{Obj, Value};
use crate::load::shared::{self, Mount};
use crate::mounts::{last_value, mount_point, split_options, unescape};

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

/// Whether the source's boot loader reads the filesystem on SRC: GRUB, with
/// /boot on it (or no /boot of its own, and it holds /).
fn loader_reads(v: &Value, src: &str) -> bool {
    if v.at(&["boot", "loader", "name"]).and_then(Value::as_str) != Some("grub") {
        return false;
    }
    let fstab = arr(v, &["storage", "fstab"]);
    let on = |file: &str| {
        fstab
            .iter()
            .find(|e| s(e, "file").as_deref() == Some(file))
            .and_then(|e| s(e, "resolves_to"))
    };
    match on("/boot") {
        Some(b) => b == src,
        None => on("/").as_deref() == Some(src),
    }
}

/// Whether a file NAME on an ESP is a rEFInd EFI driver for the filesystem
/// type TY: `TY_ARCH.efi` (or `TY.efi`) in a `drivers...` directory
/// (`EFI/refind/drivers_x64/ext4_x64.efi`), case aside as FAT has it.
fn refind_driver(path: &str, ty: &str) -> bool {
    let p = path.to_ascii_lowercase();
    let mut parts: Vec<&str> = p.split('/').collect();
    let Some(file) = parts.pop() else {
        return false;
    };
    let Some(stem) = file.strip_suffix(".efi") else {
        return false;
    };
    parts.last().is_some_and(|d| d.starts_with("drivers"))
        && (stem == ty || stem.split_once('_').is_some_and(|(t, _)| t == ty))
}

/// What a dump's ESP file lists left out of rEFInd's drivers.
#[derive(Debug, PartialEq)]
enum Unlisted {
    /// These `drivers*` directories (`truncated_drivers`), not listed whole.
    Dirs(Vec<String>),
    /// Not known: a list of `ESP_INVENTORY_CAP` files or more from a dump
    /// older than the `truncated` flag (it walked EFI/ in name order and
    /// stopped there, so a large theme in EFI/BOOT could hide
    /// EFI/refind's drivers), or one flagged without the directories.
    Unknown,
}

/// Whether the dump's ESP lists (`boot.esps[].contents`, esp_inventory's)
/// left out any of a `drivers*` directory's files; None when every one is
/// listed whole, as far as the dump says.
fn refind_drivers_unlisted(v: &Value) -> Option<Unlisted> {
    let mut dirs: Vec<String> = Vec::new();
    let mut unknown = false;
    for c in arr(v, &["boot", "esps"])
        .iter()
        .filter_map(|e| e.get("contents"))
        .filter(|c| !c.is_null())
    {
        match c.get("truncated").and_then(Value::as_bool) {
            Some(false) => {}
            Some(true) => match c.get("truncated_drivers").and_then(Value::as_array) {
                Some(d) => dirs.extend(d.iter().filter_map(Value::as_str).map(str::to_string)),
                None => unknown = true,
            },
            None => unknown |= arr(c, &["files"]).len() >= crate::boot::ESP_INVENTORY_CAP,
        }
    }
    if unknown {
        Some(Unlisted::Unknown)
    } else if dirs.is_empty() {
        None
    } else {
        Some(Unlisted::Dirs(dirs))
    }
}

/// rEFInd and --reformat of the filesystem on SRC (type FROM) to TO, when
/// rEFInd reads the kernels from it (/boot on it, or no /boot of its own and
/// it holds /): it reads them through an EFI driver on the ESP, which the
/// restore brings back as it was, and it has none for XFS at all (audit
/// rewrite-3).  Err with the refusal: the ESPs the dump lists have a FROM
/// driver and no TO one, or no TO one listed and a `drivers*` directory not
/// listed whole (or maybe not, in a dump older than the `truncated` flag),
/// and no kernels on the ESP either way.  Ok with a note: the dump lists
/// no ESP's files, or no FROM driver either (rEFInd reads it some other
/// way), so whether it reads TO isn't known.
fn refind_reads(
    v: &Value,
    src: &str,
    from: &str,
    to: &str,
    what: &str,
) -> Result<Option<String>, String> {
    if v.at(&["boot", "loader", "name"]).and_then(Value::as_str) != Some("refind") {
        return Ok(None);
    }
    let fstab = arr(v, &["storage", "fstab"]);
    let on = |file: &str| {
        fstab
            .iter()
            .find(|e| s(e, "file").as_deref() == Some(file))
            .and_then(|e| s(e, "resolves_to"))
    };
    let reads = match on("/boot") {
        Some(b) => b == src,
        None => on("/").as_deref() == Some(src),
    };
    if !reads {
        return Ok(None);
    }
    let files: Vec<String> = arr(v, &["boot", "esps"])
        .iter()
        .flat_map(|e| arr(e, &["contents", "files"]))
        .filter_map(|f| s(f, "path"))
        .collect();
    let has = |ty: &str| files.iter().any(|p| refind_driver(p, ty));
    if has(to) {
        return Ok(None);
    }
    if files.is_empty() {
        return Ok(Some(format!("{what}: rEFInd reads the kernels from it through an EFI driver on the ESP, which comes back as it was, and the dump doesn't list the ESP's files: unless the ESP has a {to} driver (EFI/refind/drivers_*/; rEFInd has none for XFS), the restored system won't boot")));
    }
    // Kernels on the ESP itself (a hook's copies, unified kernel images):
    // rEFInd may boot those, which no driver reads; said, not refused.
    let esp_kernels = files.iter().any(|p| crate::boot::is_esp_kernel(p));
    if has(from) && !esp_kernels {
        return Err(format!("{what}: rEFInd reads the kernels from it with the ESP's {from} driver, and the ESP has no {to} driver{}, so it wouldn't find them", if to == "xfs" { " (rEFInd has none for XFS)" } else { "" }));
    }
    // A drivers directory the dump didn't list whole: whether it has a
    // FROM driver and no TO one isn't known, and that unknown refuses
    // (audit list A item 13).
    if !esp_kernels {
        if let Some(cut) = refind_drivers_unlisted(v) {
            let (why, way) = match cut {
                Unlisted::Dirs(d) => (
                    format!("leaves out files of {}", d.join(", ")),
                    "restore without this --reformat",
                ),
                Unlisted::Unknown => (
                    format!("stops at {} files, and the bko-holt that made it didn't say what it left out", crate::boot::ESP_INVENTORY_CAP),
                    "dump the source again with this bko-holt, or restore without this --reformat",
                ),
            };
            return Err(format!("{what}: rEFInd reads the kernels from it through an EFI driver on the ESP, and the dump's list of the ESP's files {why}, so whether the ESP has a driver for {from} and none for {to} isn't known{}; {way}", if to == "xfs" { " (rEFInd has none for XFS)" } else { "" }));
        }
    }
    if esp_kernels {
        return Ok(Some(format!("{what}: rEFInd may read the kernels from it, and the ESP has no {to} driver (EFI/refind/drivers_*/; rEFInd has none for XFS); the ESP holds kernels of its own, which rEFInd boots without one: if it boots the ones on {} instead, the restored system won't boot", if on("/boot").is_some() { "/boot" } else { "/" })));
    }
    Ok(Some(format!("{what}: rEFInd reads the kernels from it, and the ESP has no {from} driver and no {to} driver (EFI/refind/drivers_*/), so how it reads them isn't known: if it is through a driver, the restored system won't boot")))
}

/// Why --reformat can't be done on layout V at all: one it edited already,
/// a source that isn't Linux, or one whose own tools write its fstab and
/// boot configuration.
fn layout_refusal(v: &Value) -> Option<Problem> {
    if v.get("load_reformat").is_some() {
        return Some(refused(
            "edited",
            None,
            None,
            "this layout was edited by --reformat already; give the dump itself".into(),
        ));
    }
    if crate::other::Family::of_layout(v).is_some() {
        return Some(refused(
            "not_linux",
            None,
            None,
            "--reformat is for Linux sources only".into(),
        ));
    }
    // Their boot stages aren't the one that runs `bko-holt rewrite`, and
    // each keeps what names its filesystems elsewhere: ostree's and ABRoot's
    // own configuration, NixOS's and Guix's in the store.
    let id = v.at(&["os", "id"]).and_then(Value::as_str);
    let other = if crate::load::deepin::of(v).is_some() {
        Some("deepin".to_string())
    } else if crate::load::nitrux::of(v).is_some() {
        Some("Nitrux".to_string())
    } else if crate::load::ostree::of(v).is_some() {
        Some("an ostree system".to_string())
    } else if crate::load::abroot::of(v).is_some() {
        Some("an ABRoot system".to_string())
    } else if crate::load::kdelinux::of(v).is_some() {
        Some("KDE Linux".to_string())
    } else if crate::load::gnomeos::of(v).is_some() {
        Some("GNOME OS".to_string())
    } else if id == Some(crate::steamos::OS_ID) {
        Some("SteamOS".to_string())
    } else if crate::load::tinyhat::of(v).is_some() {
        Some("Tiny Hat".to_string())
    } else if crate::load::puppy::of(v).is_some() {
        Some("Puppy Linux".to_string())
    } else if crate::load::zimaos::of(v).is_some() {
        Some("ZimaOS".to_string())
    } else if crate::load::easyos::of(v).is_some() {
        Some("EasyOS".to_string())
    } else {
        crate::store::system(id).map(|st| st.name.to_string())
    };
    other.map(|o| refused("own_tools", None, None, format!("--reformat isn't built for {o}: its fstab and boot configuration come from its own tools, which load's boot stage doesn't rewrite")))
}

/// Why / can't be made another type on layout V for what boots it (WHAT,
/// the --reformat): a LILO or ELILO append= that gives the kernel the
/// root's type or options (rootfstype=, Slackware's init's rootfs=,
/// rootflags=), which load doesn't rewrite in lilo.conf or elilo.conf; or
/// a Slackware initrd that load can't make again for the new type
/// (docs/design/slackware.md): 15.0's mkinitrd is replayed from the
/// source's /boot/initrd-tree/command_line with -f and -m for the new type
/// (commands.rs `mkinitrd_cmd`), and /etc/mkinitrd.conf's ROOTFS and
/// `MODULE_LIST`, which `mkinitrd -F` reads, aren't rewritten; -current's
/// geninitrd is run as its `mkinitrd_command_generator.sh`, which probes the
/// new filesystem itself, and not by mkinitrd.conf or an override script.
fn root_boot_refusal(v: &Value, what: &str) -> Option<String> {
    let mut appends: Vec<(String, String)> = Vec::new();
    let mut take = |conf: String, x: &Value| {
        for k in ["append", "addappend"] {
            if let Some(a) = s(x, k) {
                appends.push((conf.clone(), a));
            }
        }
    };
    if let Some(l) = v.at(&["boot", "lilo"]).filter(|l| !l.is_null()) {
        let conf = s(l, "conf").unwrap_or_else(|| "lilo.conf".into());
        take(conf.clone(), l);
        for i in arr(l, &["images"]) {
            take(conf.clone(), i);
        }
    }
    for c in arr(v, &["boot", "elilo", "configs"]) {
        let conf = s(c, "conf").unwrap_or_else(|| "elilo.conf".into());
        take(conf.clone(), c);
        for i in arr(c, &["images"]) {
            take(conf.clone(), i);
        }
    }
    for (conf, a) in &appends {
        if let Some(w) = a.split_whitespace().find(|w| {
            ["rootfstype=", "rootfs=", "rootflags="]
                .iter()
                .any(|p| w.starts_with(p))
        }) {
            return Some(format!(
                "{what}: {conf}'s append= gives the kernel {w}, for the old type, and bko-holt load doesn't rewrite lilo.conf or elilo.conf; take it out there and back up again"
            ));
        }
    }
    let conf_note = "/etc/mkinitrd.conf, whose ROOTFS and MODULE_LIST name the old type and which bko-holt load doesn't rewrite";
    match v
        .at(&["boot", "initramfs", "generator"])
        .and_then(Value::as_str)
    {
        Some("mkinitrd") => {
            let m = v
                .at(&["boot", "initramfs", "mkinitrd"])
                .cloned()
                .unwrap_or(Value::Null);
            let words: Vec<String> = s(&m, "command_line")
                .map(|c| c.split_whitespace().map(str::to_string).collect())
                .unwrap_or_default();
            let kernels = m
                .get("kernels")
                .and_then(Value::as_array)
                .is_some_and(|k| !k.is_empty());
            if words.is_empty() {
                return Some(format!(
                    "{what}: Slackware's initrd has to be made again for the new type, and there's no /boot/initrd-tree/command_line to make it by: mkinitrd -F would read {conf_note}"
                ));
            }
            if words.first().and_then(|p| p.rsplit('/').next()) != Some("mkinitrd") {
                return Some(format!(
                    "{what}: Slackware's initrd has to be made again for the new type, and /boot/initrd-tree/command_line isn't a mkinitrd command"
                ));
            }
            if words.iter().any(|w| w == "-F") {
                return Some(format!(
                    "{what}: Slackware's initrd has to be made again for the new type, and its command (mkinitrd -F) reads {conf_note}"
                ));
            }
            if !kernels {
                return Some(format!(
                    "{what}: Slackware's initrd has to be made again for the new type, and no kernel has /lib/modules to make it for"
                ));
            }
        }
        Some("geninitrd") => match v
            .at(&["boot", "initramfs", "geninitrd", "runs"])
            .and_then(Value::as_str)
        {
            Some("mkinitrd_command_generator.sh") => {}
            Some("mkinitrd") => {
                return Some(format!(
                    "{what}: geninitrd's initrd images have to be made again for the new type, and its GENERATOR=mkinitrd reads {conf_note}"
                ));
            }
            Some("override") => {
                return Some(format!(
                    "{what}: geninitrd's initrd images have to be made again for the new type, and it runs a GENINITRD_OVERRIDE_SCRIPT, which bko-holt load doesn't run"
                ));
            }
            other => {
                return Some(format!(
                    "{what}: geninitrd's initrd images have to be made again for the new type, and its generator ({}) isn't one bko-holt load runs",
                    other.unwrap_or("unknown")
                ));
            }
        },
        _ => {}
    }
    None
}

/// The filesystem a --reformat names, as the layout has it.
#[derive(Debug)]
struct Named<'a> {
    /// Its fstab entry.
    entry: &'a Value,
    /// Its source device.
    src: String,
    /// The device's content (the filesystem's probe).
    content: &'a Value,
    from: String,
    uuid: String,
    /// Its storage.btrfs entry, null for another type.
    fs: Value,
}

/// The filesystem `--reformat MOUNT=TO` (WHAT) names, or why it can't be
/// reformatted: no fstab entry, no filesystem, a type it doesn't convert or
/// the same one, no UUID, reformatted twice (CHANGES so far), a btrfs on
/// more than one device or whose fsid another btrfs has.
fn validate_entry<'a>(
    v: &'a Value,
    changes: &[Change],
    mount: &str,
    to: &str,
    what: &str,
) -> Result<Named<'a>, Problem> {
    let fstab = arr(v, &["storage", "fstab"]);
    let Some(entry) = fstab.iter().find(|e| {
        s(e, "file").as_deref() == Some(mount) && s(e, "type").as_deref() != Some("swap")
    }) else {
        return Err(refused(
            "other",
            Some(mount),
            Some(to),
            format!("{what}: no fstab entry mounts {mount}"),
        ));
    };
    let Some(src) = s(entry, "resolves_to") else {
        return Err(refused(
            "other",
            Some(mount),
            Some(to),
            format!("{what}: fstab's {mount} isn't on the layout's disks"),
        ));
    };
    let Some(content) = find_device(v, &src)
        .and_then(|d| d.get("content"))
        .filter(|c| !c.is_null())
    else {
        return Err(refused(
            "other",
            Some(mount),
            Some(to),
            format!("{what}: {src} has no filesystem in the layout"),
        ));
    };
    let from = s(content, "type").unwrap_or_default();
    if !TYPES.contains(&from.as_str()) {
        return Err(refused(
            "not_convertible",
            Some(mount),
            Some(to),
            format!("{what}: {mount} is {from} on {src}; --reformat converts ext4, XFS and btrfs"),
        ));
    }
    if from == to {
        return Err(refused(
            "same_type",
            Some(mount),
            Some(to),
            format!("{what}: {mount} is {from} already"),
        ));
    }
    let Some(uuid) = s(content, "uuid") else {
        return Err(refused(
            "no_uuid",
            Some(mount),
            Some(to),
            format!("{what}: {src}'s filesystem has no UUID in the layout"),
        ));
    };
    if changes.iter().any(|c| c.src == src) {
        return Err(refused(
            "twice",
            Some(mount),
            Some(to),
            format!("{what}: {src} is reformatted twice"),
        ));
    }
    let mut same = arr(v, &["storage", "btrfs"])
        .iter()
        .filter(|f| s(f, "uuid").as_deref() == Some(uuid.as_str()));
    let fs = same.next().cloned().unwrap_or(Value::Null);
    // Two filesystems of one fsid (a clone) have an entry each: `apply`
    // takes an entry out by its fsid, so a change would drop both, and with
    // them the plan's refusal of the pair.
    if from == "btrfs" && same.next().is_some() {
        return Err(refused(
            "multi_device",
            Some(mount),
            Some(to),
            format!(
                "{what}: two separate btrfs filesystems have the fsid {uuid}; --reformat takes a btrfs whose fsid is its own"
            ),
        ));
    }
    // (The seeds it is built on with them.)
    let on = arr(&fs, &["devices"]).len() + arr(&fs, &["seeds"]).len();
    if from == "btrfs" && on > 1 {
        return Err(refused(
            "multi_device",
            Some(mount),
            Some(to),
            format!("{what}: btrfs {uuid} is on {on} devices; --reformat takes a btrfs on one"),
        ));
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

/// N's mounts, from one pass over fstab's entries of its device.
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

/// N's mounts (Folds), or None, with a problem pushed for each, when one
/// isn't under MOUNT: every other mount of the same filesystem becomes a
/// directory of this one, so each must be under it.  Nor when the boot stage
/// (`rewrite::fstab`) wouldn't find a mount point's entry by its type.
fn fold_mounts(
    v: &Value,
    n: &Named<'_>,
    mount: &str,
    to: &str,
    what: &str,
    problems: &mut Problems,
) -> Option<Folds> {
    let mut f = Folds {
        folded: Vec::new(),
        mounted_subs: vec![mounted_subvolume(
            &s(n.entry, "options").unwrap_or_default(),
            &n.fs,
        )],
        mounts: Vec::new(),
        fstab_type: String::new(),
        specs: Vec::new(),
    };
    // Each entry's mount point and type, and whether every spec is as fstab
    // has it (not where bytes in it aren't UTF-8): the boot stage goes by
    // them all, where it finds one by `auto`.
    let mut types: Vec<(String, String)> = Vec::new();
    let mut told = true;
    let mut bad = false;
    for e in arr(v, &["storage", "fstab"]).iter().filter(|e| {
        s(e, "resolves_to").as_deref() == Some(n.src.as_str())
            && s(e, "type").as_deref() != Some("swap")
    }) {
        let file = s(e, "file").unwrap_or_default();
        let subvol = mounted_subvolume(&s(e, "options").unwrap_or_default(), &n.fs);
        f.mounts.push(Mount {
            target: file.clone(),
            subvol: subvol.clone(),
        });
        let spec = s(e, "spec").unwrap_or_default();
        types.push((
            file.clone(),
            s(e, "type").unwrap_or_else(|| n.from.clone()),
        ));
        told &= !spec.contains('\u{fffd}');
        f.specs.push(spec);
        if file == mount {
            continue;
        }
        if !under(&file, mount) {
            problems.push(refused("mounted_elsewhere", Some(mount), Some(to), format!("{what}: the same filesystem is mounted at {file} too, which isn't under {mount}; name the mount point that holds the others")));
            bad = true;
            continue;
        }
        f.mounted_subs.push(subvol);
        f.folded.push(file);
    }
    // The type FILE's entry is found by: the old one, else one mount finds
    // it by.  MOUNT's may have the new one already, where there is nothing
    // to fold.
    let found = |file: &str| {
        let of = || types.iter().filter(|(at, _)| at == file);
        of().find(|(_, ty)| *ty == n.from)
            .or_else(|| of().find(|(_, ty)| told && finds(ty, &n.from)))
            .or_else(|| of().find(|(_, ty)| f.folded.is_empty() && ty == to))
            .map(|(_, ty)| ty)
            .ok_or_else(|| of().map(|(_, ty)| ty.as_str()).next().unwrap_or_default())
    };
    for file in std::iter::once(mount).chain(f.folded.iter().map(String::as_str)) {
        if let Err(ty) = found(file) {
            let (src, from) = (&n.src, &n.from);
            problems.push(refused("other", Some(mount), Some(to), format!("{what}: fstab mounts {file} as {ty}, but {src} holds {from}; make that {from} on the source and back up again")));
            bad = true;
        }
    }
    f.fstab_type = found(mount)
        .map(|ty| fstab_type(ty, &n.from, to))
        .unwrap_or_default();
    (!bad).then_some(f)
}

/// The subvolumes of btrfs FS that aren't mounted (`MOUNTED_SUBS)`: (those
/// the backup doesn't hold, those below a mount, which the backup holds
/// there, and the snapshots below a mount, each with where the backup has
/// it, which the restore leaves out).
fn classify_subvolumes(
    fs: &Value,
    mounts: &[Mount],
    others: &[String],
    mounted_subs: &[String],
) -> (Vec<String>, Vec<String>, Vec<(String, String)>) {
    let all: Vec<(String, Option<String>, Option<String>)> = arr(fs, &["subvolumes"])
        .iter()
        .filter_map(|x| {
            Some((
                s(x, "path")?
                    .trim_start_matches("<FS_TREE>/")
                    .trim_matches('/')
                    .to_string(),
                s(x, "uuid"),
                s(x, "parent_uuid"),
            ))
        })
        .collect();
    let (mut unmounted, mut nested, mut snapshots) = (Vec::new(), Vec::new(), Vec::new());
    for (p, _, parent) in &all {
        if mounted_subs.contains(p) {
            continue;
        }
        let Some(b) = shared::backup_path(mounts, others, p) else {
            unmounted.push(p.clone());
            continue;
        };
        let snapshot = shared::snapper_slot(p).is_some()
            || parent
                .as_ref()
                .is_some_and(|pu| all.iter().any(|(_, u, _)| u.as_ref() == Some(pu)));
        if snapshot {
            snapshots.push((p.clone(), b));
        } else {
            nested.push(p.clone());
        }
    }
    (unmounted, nested, snapshots)
}

fn cut_label(label: &str, max: usize) -> String {
    let mut out = String::new();
    for c in label.chars() {
        if out.len() + c.len_utf8() > max {
            break;
        }
        out.push(c);
    }
    out
}

/// The features a new TO filesystem gets, and where they came from, for
/// the oldest installed kernel KV, the source's `TOOL_VERSION` of TO's tools,
/// and whether GRUB READS it; Err, the refusal's text, for a kernel older
/// than mkfs.xfs's oldest profile.
fn features_for(
    to: &str,
    kv: (u32, u32),
    tool_version: Option<(u32, u32)>,
    reads: bool,
    what: &str,
) -> Result<(Vec<String>, String), String> {
    Ok(match to {
        "xfs" => match XFS_PROFILES.iter().rev().find(|(k, _)| *k <= kv) {
            Some(((a, b), f)) => (
                f.iter().map(ToString::to_string).collect(),
                format!(
                    "mkfs.xfs's lts_{a}.{b} profile (the oldest installed kernel is {}.{})",
                    kv.0, kv.1
                ),
            ),
            None => {
                return Err(format!(
                    "{what}: the oldest installed kernel, {}.{}, is older than mkfs.xfs's oldest profile (4.19)",
                    kv.0, kv.1
                ));
            }
        },
        "ext4" => {
            let mut f: Vec<String> = EXT4_BASE.iter().map(ToString::to_string).collect();
            let new = tool_version.is_some_and(|t| t >= (1, 47)) && kv >= (5, 15);
            if new {
                f.push("orphan_file".into());
                // GRUB before 2.12 refuses metadata_csum_seed.
                if !reads {
                    f.push("metadata_csum_seed".into());
                }
            }
            let by = match tool_version {
                Some((a, b)) => format!(
                    "e2fsprogs {a}.{b}'s defaults, for a {}.{} kernel{}",
                    kv.0,
                    kv.1,
                    if reads { ", that GRUB reads" } else { "" }
                ),
                None => format!(
                    "e2fsprogs 1.43's defaults (its version isn't in the layout), for a {}.{} kernel",
                    kv.0, kv.1
                ),
            };
            (f, by)
        }
        _ => (
            vec![
                "extended_iref".to_string(),
                "skinny_metadata".into(),
                "no_holes".into(),
            ],
            format!("mkfs.btrfs's defaults, for a {}.{} kernel", kv.0, kv.1),
        ),
    })
}

/// CONTENT's label cut to TO's limit, with a note when it's cut; None for
/// no label.
/// The new filesystem's label, and the old one when that is cut short.
fn new_label(
    content: &Value,
    to: &str,
    what: &str,
    notes: &mut Notes,
) -> (Option<String>, Option<String>) {
    let Some(l) = s(content, "label").filter(|l| !l.is_empty()) else {
        return (None, None);
    };
    let max = match to {
        "xfs" => 12,
        "ext4" => 16,
        _ => 255,
    };
    let cut = cut_label(&l, max);
    if cut == l {
        return (Some(cut), None);
    }
    notes.push(format!(
        "{what}: the label {l:?} is cut to {cut:?}, {to}'s limit; what names it by its old label (fstab's LABEL= or /dev/disk/by-label/, root=LABEL=, a mount unit's What=) is made to name it by its UUID"
    ));
    (Some(cut), Some(l))
}

/// Whether a swap file under MOUNT refuses it (hibernation into it: the
/// file moves, and `resume_offset`= with it), with a note for one that
/// doesn't.
fn swap_refused(v: &Value, mount: &str, to: &str, what: &str, r: &mut Reformat) -> bool {
    let resume_offset = v
        .at(&["boot", "cmdline", "storage", "resume_offset"])
        .is_some_and(|x| !x.is_null());
    let mut bad = false;
    for sw in arr(v, &["storage", "swaps"]) {
        let Some(file) = s(sw, "file") else { continue };
        if s(sw, "type").as_deref() == Some("file") && under(&file, mount) {
            if resume_offset {
                r.problems.push(refused("hibernation", Some(mount), Some(to), format!("{what}: the system hibernates into the swap file {file} on it, and resume_offset= would no longer match")));
                bad = true;
            } else if to != "btrfs" {
                // (Onto btrfs, change_notes says it's made again.)
                r.notes
                    .push(format!("{what}: the swap file {file} is on it"));
            }
        }
    }
    bad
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
    let what = format!("--reformat {mount}={to}");
    let n = validate_entry(v, &r.changes, mount, to, &what)
        .map_err(|p| r.problems.push(p))
        .ok()?;
    let Folds {
        folded,
        mounted_subs,
        mounts,
        fstab_type,
        specs,
    } = fold_mounts(v, &n, mount, to, &what, &mut r.problems)?;
    // The subvolumes: those mounted (gone into directories), those below
    // a mount (the backup holds them there), and those it doesn't hold.
    // A snapshot below a mount is left out of the restore, as is a
    // mounted subvolume seen again below another mount (shared.rs).
    // Another filesystem mounted at or above a path covers it: the backup
    // holds that one's files there (audit meta-1).
    let others = shared::backup_mount_points(v);
    let (mounts, unread) = super::unlisted::as_read(v, &[&n.src], &mounts, &others);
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
    let (unmounted, nested, snapshots) =
        classify_subvolumes(&n.fs, &mounts, &others, &mounted_subs);
    // Those the backup doesn't hold though they lie below a mount: another
    // covers them there (the plan's note says which).
    let hidden: Vec<shared::Hidden> = unmounted
        .iter()
        .filter_map(|u| shared::hidden(&mounts, &others, u))
        .collect();
    let aliases = if n.from == "btrfs" {
        shared::aliases(&mounts, &others)
    } else {
        Vec::new()
    };
    let reads = loader_reads(v, &n.src);
    if reads && to != "ext4" {
        r.problems.push(refused(
            "grub_reads",
            Some(mount),
            Some(to),
            format!("{what}: GRUB reads /boot from it; under GRUB, --reformat makes ext4 only"),
        ));
        return None;
    }
    match refind_reads(v, &n.src, &n.from, to, &what) {
        Err(text) => {
            r.problems
                .push(refused("refind_reads", Some(mount), Some(to), text));
            return None;
        }
        Ok(Some(note)) => r.notes.push(note),
        Ok(None) => {}
    }
    if mount == "/" {
        if let Some(text) = root_boot_refusal(v, &what) {
            r.problems
                .push(refused("other", Some(mount), Some(to), text));
            return None;
        }
    }
    // The new type's tools on the restored system (its fsck, repair).
    let tool = match to {
        "xfs" => "xfsprogs",
        "btrfs" => "btrfs-progs",
        _ => "e2fsprogs",
    };
    let tool_version = packages
        .and_then(|p| p.get(tool))
        .and_then(Value::as_str)
        .and_then(package_version);
    match packages {
        Some(p) if p.get(tool).is_none_or(Value::is_null) => {
            r.problems.push(refused("no_fsck", Some(mount), Some(to), format!("{what}: the source doesn't have {tool} installed; install it there and back up again, or the restored system has no fsck or repair for {to}")));
            return None;
        }
        None => r.notes.push(format!("{what}: the layout doesn't list the source's packages, so whether it has {tool} isn't known")),
        _ => {}
    }
    let Some(kv) = kernel else {
        r.problems.push(refused("old_kernel", Some(mount), Some(to), format!("{what}: the layout lists no installed kernel, so the {to} features it can mount aren't known")));
        return None;
    };
    let (features, features_from) = features_for(to, kv, tool_version, reads, &what)
        .map_err(|text| {
            r.problems
                .push(refused("old_kernel", Some(mount), Some(to), text));
        })
        .ok()?;
    // free_space_tree is a compat_ro feature, as the dump records it.
    let compat_ro: Vec<String> = if to == "btrfs" && kv >= (4, 5) {
        vec!["free_space_tree".into()]
    } else {
        vec![]
    };
    let (options, dropped) = generic_options(&s(n.entry, "options").unwrap_or_default());
    let passno = if to == "ext4" {
        if mount == "/" { 1 } else { 2 }
    } else {
        0
    };
    let (label, label_was) = new_label(n.content, to, &what, &mut r.notes);
    // Hibernation into a swap file on it: the file moves, resume_offset with it.
    if swap_refused(v, mount, to, &what, r) {
        return None;
    }
    let other_specs = arr(v, &["storage", "fstab"])
        .iter()
        .filter(|e| s(e, "resolves_to").as_deref() != Some(n.src.as_str()))
        .filter_map(|e| s(e, "spec"))
        .collect();
    Some(Change {
        mount: mount.to_string(),
        src: n.src,
        uuid: n.uuid,
        from: n.from,
        to: to.to_string(),
        label,
        label_was,
        folded,
        unmounted,
        hidden,
        nested,
        snapshots,
        aliases,
        features,
        compat_ro,
        features_from,
        fstab_type,
        options,
        dropped,
        passno,
        specs,
        other_specs,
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
