//! bko-holt's plan and status documents (holt-json.md, `bko-holt-plan`,
//! `bko-holt-status`), read into what the Disks, Passphrases, Resume and
//! Review screens show, and the screens' size rule (J5: the 10 % line is
//! bko-rescue's; every figure is bko-holt's).
//!
//! Unknown values fail closed (Principle 6): a `verdict` this doesn't
//! know can't be taken, a `refused` code refuses the disk, an `unlock`
//! kind blocks, a problem code blocks with its text, a `state` counts as
//! not done.  Strings are kept as they came; the screens clean them.

use super::holt_args::Fit;
use crate::json::Value;

/// The schemas these read.
pub const PLAN_SCHEMA: u64 = 1;
pub const STATUS_SCHEMA: u64 = 1;

/// The most of a plan document read (holt-json.md, "Common rules"), and
/// of a status document.
pub const PLAN_MAX: usize = 8 * 1024 * 1024;
pub const STATUS_MAX: usize = 64 * 1024;

/// The plan problems that are the Disks screen's to settle: a mapping, a
/// target, a size (holt-json.md, "Plan problems").
pub const DISK_CODES: &[&str] = &[
    "map_unknown_source",
    "no_such_disk",
    "not_mapped",
    "target_twice",
    "boot_disk",
    "running_root",
    "target_too_small",
    "sector_size",
    "read_only",
    "in_use",
    "use_unknown",
    "held_unreleasable",
    "ours_busy",
    "fitted_other_pct",
    "erase_not_target",
    "duplicate_vg",
    "pool_left_out",
    "wedge_clash",
    "fit_refused",
    "fit_over_pct",
    "data_wont_fit",
    "data_unknown",
    "live_wont_fit",
];

/// Problems the typed serials answer: the Review's `--erase` (holt-json.md,
/// J19).  They never stop the Disks screen.
pub const ERASE_CODES: &[&str] = &["held", "not_blank", "erase_required"];

/// The problems of a disk `--only-disk` leaves alone (holt-json.md,
/// "Plan problems"): a plan that would touch one (`bystander_touched`: a
/// node the layout makes already there on it), map it (`target_bystander`)
/// or erase it (`erase_bystander`).  Review blocks on them with bko-holt's
/// words; the way on is to disconnect that disk and try again, or go back
/// (approved 2026-12-09 by the user).
pub const BYSTANDER_CODES: &[&str] = &["bystander_touched", "target_bystander", "erase_bystander"];

/// A system whose backup is its own tree only (KDE Linux, Tiny Hat, Puppy,
/// EasyOS, Ubuntu Core, ZimaOS, SteamOS) and an old disk that holds none of
/// it: a restore would erase its new disk and leave it empty (holt-json.md,
/// "Plan problems"; audit 2026-12-14 A6).  Its `disks` may be left out
/// (`--leave-out-disk`), on an explicit yes: Disks asks once, and
/// Review's problem offers it.  Of some the backup has a volume's image
/// (`images`), which isn't written then either.
pub const NOT_IN_BACKUP: &str = "disk_not_in_backup";

/// What isn't in the backup, and the restore would erase, leave empty or do
/// without (holt-json.md, "Plan problems"; audit 2026-12-14 A27 and A18).
/// Its `dev` may come back empty (`--accept-empty`), on an explicit yes:
/// Review's problem asks, the focus on No.  Never `/`, which bko-holt can't
/// leave out.
pub const ACCEPT_EMPTY_CODES: &[&str] = &[
    // The only copy of what the backup lacks of a filesystem is on a target
    // this run wipes (`Lack`: why), or it isn't known whether it is
    // (`unread`, `undated`).  Also a disk here (`/dev/sda`) that isn't blank,
    // where the backup names what bko-backup left out (`left_out`, QA 22).
    "only_copy",
    // A filesystem on which bko-holt recognises nothing.
    "fs_unrecognised",
    // An exported pool with the imported pool's name but another GUID, on a
    // target this run's partition stage wipes, or it isn't known whether it
    // is (`unread`): a yes lets it be erased (audit 2026-12-14 list A,
    // entry 6; A14).
    "zfs_stale_pool",
    // A pool that wasn't imported when the dump was made (bko-backup's setup
    // can leave one out): a yes restores without it (QA 2).
    "zfs_not_imported",
    BOOT_AREA_MISSING,
];

/// A boot area the backup has no copy of, as the dump couldn't read it or
/// it was too big to keep (holt-json.md, "Plan problems"; the user's
/// decision, 2026-12-22): an EFI system partition nothing mounted, a boot
/// partition, or the boot code at a disk's start (its `dev` is then the
/// whole old disk).  The restore may go on without it, on an explicit yes:
/// Review's problem asks, the focus on No.
pub const BOOT_AREA_MISSING: &str = "boot_area_missing";

/// A LUKS2 volume bko-holt would make anew whose header metadata the
/// backup couldn't read (holt-json.md, "Plan problems"; the user's
/// decision, 2026-12-22).  Its `dev` may be made with cryptsetup's
/// defaults (`--accept-luks-defaults`), on an explicit yes: Review's
/// problem asks, the focus on No.
pub const LUKS_UNREAD: &str = "luks_unread";

/// The keys' problems, the Passphrases screen's.
pub const KEY_CODES: &[&str] = &[
    "key_needed",
    "kept_header_key_needed",
    "key_file_unrestorable",
];

/// The text at key K, if it is text.
fn st(v: &Value, k: &str) -> Option<String> {
    v.get_str(k).map(str::to_string)
}

/// The texts of the array at key K; anything else in it is skipped.
fn strs(v: &Value, k: &str) -> Vec<String> {
    v.arr_at(&[k])
        .iter()
        .filter_map(Value::as_str)
        .map(str::to_string)
        .collect()
}

/// One of the plan's or the status's `problems`, or of the plan's `notes`.
/// Only `code` and `text` are of every one; each other field says whose it is.
#[derive(Clone, Debug, Default)]
pub struct Problem {
    pub code: String,
    pub text: String,
    /// The source disk it names, if any (`vda`).  `tree_not_targets`': a disk
    /// here that is no target.
    pub disk: Option<String>,
    /// `lv_unread`'s, and `raw_image_missing`'s for a raw volume: the LV, as
    /// `VG/LV`, that `--accept-empty` takes; none for one that load makes
    /// something on, which has no way on.
    pub lv: Option<String>,
    /// The target disk it names (kernel name): a bystander's, for
    /// `BYSTANDER_CODES`.
    pub target: Option<String>,
    /// The key it is about (`key_needed`, `kept_header_key_needed`): a
    /// NAME `--key-file` takes.
    pub name: Option<String>,
    /// `disk_not_in_backup`'s: the old disks, as `--leave-out-disk` takes
    /// them (a `bystanders` note's: the disks left alone).  `only_copy`'s,
    /// with `os` and `images`: those that may be left out instead.
    pub disks: Vec<String>,
    /// `disk_not_in_backup`'s: the system, as bko-holt names it (`Ubuntu
    /// Core`, `SteamOS`).
    pub os: Option<String>,
    /// `disk_not_in_backup`'s: what the backup has images of on `disks`.
    pub images: Vec<Image>,
    /// `ACCEPT_EMPTY_CODES`': the device, as `--accept-empty` takes it (`sda3`,
    /// `VG/LV`; `/dev/sda`, a disk here).  `luks_unread`'s too, as
    /// `--accept-luks-defaults` takes it.
    pub dev: Option<String>,
    /// `luks_unread`'s: false where `--accept-luks-defaults` can't make it.
    pub accept: Option<bool>,
    /// `ACCEPT_EMPTY_CODES`': the mount point (`only_copy`: fstab's, or empty;
    /// `fs_unrecognised`: the first it is named for).
    pub mount: Option<String>,
    /// `ACCEPT_EMPTY_CODES`': the filesystem's type (json `type`).
    pub fstype: Option<String>,
    /// `only_copy`'s: why the backup lacks the files (`Lack::of`).
    /// `BOOT_AREA_MISSING`'s: `unread` or `too_big`.
    pub why: Option<String>,
    /// `only_copy`'s: what to do for the next backup to have the files, words
    /// within a sentence; None: nothing simple.
    pub way: Option<String>,
    /// `only_copy`'s, for a btrfs's seed device: the UUID of the btrfs built
    /// on it, which has its files in the backup; of several, each, with a
    /// space between (`seed_of_several`).
    pub seed_of: Option<String>,
    /// `fs_unrecognised`'s: what names it (`fstab`, `mounted`,
    /// `backup_sources`).
    pub by: Option<String>,
    /// `only_copy`'s for a disk here: what bko-backup left out, in words.
    pub left_out: Option<String>,
    /// `zfs_stale_pool`'s: the pool's name (the imported pool's too).
    /// `zfs_not_imported`'s: the pool's.
    pub pool: Option<String>,
    /// `zfs_stale_pool`'s: the stale pool's GUID.  `zfs_not_imported`'s:
    /// the pool's.
    pub guid: Option<String>,
    /// `zfs_stale_pool`'s: the imported pool's GUID, the one the backup has.
    pub live_guid: Option<String>,
    /// `zfs_stale_pool`'s, for a pool on LUKS or md (review-today P-5):
    /// the container under it whose wipe erases it (`crypto_LUKS`,
    /// `linux_raid_member`) ...
    pub container: Option<String>,
    /// ... and the device of the target disk that holds it now (kernel
    /// name).
    pub container_at: Option<String>,
    /// `only_copy`'s and `zfs_stale_pool`'s: why the target can't be read
    /// where it would be, so it isn't known whether it is still there.
    pub unread: Option<String>,
    /// `only_copy`'s: it can't be told whether what is there is the one the
    /// dump found or one an earlier restore made.
    pub undated: bool,
    /// `only_copy`'s, where it is of several LVs: each one's own, the first
    /// being the one that the other fields are of.
    pub lvs: Vec<Problem>,
    /// `only_copy`'s of an md array: its partitions that nothing mounted, each
    /// with its type, in words (`md0p2 (ext4)`).  The backup may have the others.
    pub partitions: Vec<String>,
    /// `BOOT_AREA_MISSING`'s: `esp`, `boot_code`, `mbr`, `gap` or
    /// `boot_areas`.
    pub what: Option<String>,
    /// `BOOT_AREA_MISSING`'s: whether the system starts without it (`yes`,
    /// `unsure`, `no`).
    pub boots: Option<String>,
    /// `BOOT_AREA_MISSING`'s: the restore puts the system's own boot loader
    /// there.
    pub loader: bool,
    /// `BOOT_AREA_MISSING`'s: what to do about it once the restore is done, in
    /// bko-holt's words.
    pub again: Option<String>,
}

/// One of `disk_not_in_backup`'s `images`: the volume it is of (`VG/LV`), and
/// the old disks that is on.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Image {
    pub name: String,
    pub disks: Vec<String>,
}

impl Problem {
    /// Whether several btrfs are built on this seed device: its `why`, where it
    /// has one, may be of some of them only.
    pub fn seed_of_several(&self) -> bool {
        self.seed_of
            .as_deref()
            .is_some_and(|uuids| uuids.split_whitespace().count() > 1)
    }
}

/// A plan problem from bko-holt's JSON (holt-json.md, "Plan problems").
pub(crate) fn problem(p: &Value) -> Problem {
    // autorewritten
    let disks = strs(p, "disks");
    let image = |i: &Value| {
        let own = strs(i, "disks");
        Image {
            name: st(i, "name").unwrap_or_default(),
            // One that doesn't say which disk it is on is on any of them.
            disks: if own.is_empty() { disks.clone() } else { own },
        }
    };
    let images = p.arr_at(&["images"]).iter().map(image).collect();
    Problem {
        code: st(p, "code").unwrap_or_else(|| "other".into()),
        text: st(p, "text").unwrap_or_default(),
        disk: st(p, "disk"),
        lv: st(p, "lv"),
        target: st(p, "target"),
        name: st(p, "name"),
        disks,
        os: st(p, "os"),
        images,
        dev: st(p, "dev"),
        accept: p.get_bool("accept"),
        mount: st(p, "mount"),
        fstype: st(p, "type"),
        // One that is there but isn't text is a `why` this doesn't know, not
        // a missing one.
        why: p
            .get("why")
            .map(|w| w.as_str().unwrap_or_default().to_string()),
        way: st(p, "way").filter(|w| !w.is_empty()),
        seed_of: st(p, "seed_of"),
        by: st(p, "by"),
        left_out: st(p, "left_out"),
        pool: st(p, "pool"),
        guid: st(p, "guid"),
        live_guid: st(p, "live_guid"),
        container: st(p, "container"),
        container_at: st(p, "container_at"),
        unread: st(p, "unread"),
        undated: p.get_bool("undated") == Some(true),
        lvs: p.arr_at(&["lvs"]).iter().map(problem).collect(),
        partitions: strs(p, "partitions"),
        what: st(p, "what"),
        boots: st(p, "boots"),
        loader: p.get_bool("loader") == Some(true),
        again: st(p, "again"),
    }
}

/// Why the backup has none of the files of an `only_copy` filesystem, or not
/// all: the problem's `why`, by which its words are chosen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lack {
    /// It was mounted nowhere: the backup has none.
    Unmounted,
    /// The same, but mounted it is in no backup either.
    UnmountedApart,
    /// Something mounted over it hid it: the backup has none.
    Hidden,
    /// The same, but the backup has part of its files.
    HiddenPart,
    /// Only directories of it were mounted (binds): the backup has those.
    Part,
    /// It isn't one of the system's own partitions, all that a backup of that
    /// system has.
    OwnTree,
    /// A `why` this doesn't know: the words are true of any.
    Unknown,
}

impl Lack {
    pub fn of(p: &Problem) -> Lack {
        // autorewritten
        match p.why.as_deref() {
            // A bko-holt that says no `why` is from before it refused the others.
            None => Lack::Unmounted,
            // Without a `way`, mounting it wouldn't get it into a backup.
            Some("unmounted") if p.way.is_none() => Lack::UnmountedApart,
            Some("unmounted") => Lack::Unmounted,
            Some("hidden") => Lack::Hidden,
            Some("hidden_part") => Lack::HiddenPart,
            Some("part") => Lack::Part,
            Some("own_tree") => Lack::OwnTree,
            Some(_) => Lack::Unknown,
        }
    }

    /// Whether the restored filesystem is empty for certain: not where the
    /// backup has some of its files, or others for its place.
    pub fn empties(self) -> bool {
        matches!(self, Lack::Unmounted | Lack::UnmountedApart | Lack::OwnTree)
    }
}

/// An old disk's largest partition: the one a change of size is of.
#[derive(Clone, Debug, Default)]
pub struct Largest {
    pub partition: Option<String>,
    pub size_bytes: Option<u64>,
    pub mount: Option<String>,
    pub used_bytes: Option<u64>,
}

/// An old disk, as the backup recorded it.
#[derive(Clone, Debug, Default)]
pub struct Source {
    pub name: String,
    pub size_bytes: u64,
    pub model: Option<String>,
    pub serial: Option<String>,
    pub mounts: Vec<String>,
    /// It held `/`, or part of the system's own backup (false from a bko-holt
    /// before 2026-12-28, which says it by `/` in `mounts` alone).
    pub system: bool,
    pub largest: Option<Largest>,
}

/// Something the probes find on a disk of this computer.
#[derive(Clone, Debug, Default)]
pub struct Content {
    pub dev: String,
    pub kind: Option<String>,
    pub label: Option<String>,
    pub size_bytes: Option<u64>,
    pub used_bytes: Option<u64>,
}

/// A size verdict for one (old disk, candidate) pair.
#[derive(Clone, Debug, Default)]
pub struct Size {
    pub source: String,
    pub verdict: String,
    pub fit_pct: Option<u64>,
    pub change_pct: Option<f64>,
    pub partition: Option<String>,
    pub mount: Option<String>,
    pub old_bytes: Option<u64>,
    pub new_bytes: Option<u64>,
    pub used_bytes: Option<u64>,
    pub needed_bytes: Option<u64>,
    pub most_bytes: Option<u64>,
    pub data_fits: Option<bool>,
    pub reason: Option<String>,
    pub why: Option<String>,
    /// `grow.to_bytes` where it is possible: the largest partition's size with
    /// `--fit SRC=fill` (RT10n).
    pub grow_to: Option<u64>,
    /// `grow.why` where it isn't possible: bko-holt's reason.
    pub grow_why: Option<String>,
    /// `grow.mount_stays` where it is possible: bko-holt's words for why
    /// what is mounted keeps its size and only the partition grows (an
    /// LVM physical volume, a thin pool, a filesystem that didn't fill
    /// its partition).
    pub grow_stays: Option<String>,
    /// `grow.unused_bytes`: what fill still leaves unused (an MBR entry's
    /// reach); 0 where it fills the disk.
    pub grow_unused: u64,
    /// `grow.lv` where fill grows the partition alone and it holds LVM
    /// (holt-json.md's open question 37): what `--fit SRC=fill-lv` would
    /// grow with it.  None from an older bko-holt.
    pub grow_lv: Option<GrowLv>,
    /// `fill`: a shrink past 99 % that only `--fit SRC=fill` takes, the
    /// data fitting (`fit_pct` null).
    pub fill: bool,
}

impl Size {
    /// Whether the data has the room to spare that bko-holt wants.  A btrfs that
    /// its dump measured may shrink without.
    pub fn is_roomy(&self) -> bool {
        match (self.needed_bytes, self.most_bytes) {
            (Some(needed), Some(most)) => needed <= most,
            _ => true,
        }
    }
}

/// A whole disk of this computer.
#[derive(Clone, Debug, Default)]
pub struct Disk {
    pub node: String,
    pub path: String,
    pub by_id: Option<String>,
    pub size_bytes: u64,
    pub model: Option<String>,
    pub serial: Option<String>,
    pub serial_shared: bool,
    pub target_of: Option<String>,
    pub blank: bool,
    /// Why what is on it isn't known: a read error, or it can't be opened.
    pub unread: Option<String>,
    pub contents: Vec<Content>,
    /// The code and text, when it is never a target.
    pub refused: Option<(String, String)>,
    pub sizes: Vec<Size>,
}

impl Disk {
    /// What `--map` and `--erase` name it by: its most stable link, else
    /// its path (holt-json.md, `by_id`).
    pub fn arg(&self) -> String {
        self.by_id.as_ref().unwrap_or(&self.path).clone()
    }

    /// Its verdict for old disk `source`.
    pub fn size_for(&self, source: &str) -> Option<&Size> {
        self.sizes.iter().find(|s| s.source == source)
    }
}

/// An old disk and where it goes in this plan.
#[derive(Clone, Debug, Default)]
pub struct Pair {
    pub source: Source,
    pub target: Option<Target>,
}

/// The disk of this computer an old disk goes to.
#[derive(Clone, Debug, Default)]
pub struct Target {
    pub node: String,
    pub matched_by: String,
    pub same_identity: bool,
    pub will_erase: bool,
    pub writes: Vec<String>,
}

/// A question the Passphrases screen asks: the containers (or encryption
/// roots) that one passphrase or key file opens.
#[derive(Clone, Debug, Default)]
pub struct Key {
    pub group: String,
    pub kind: String,
    pub names: Vec<String>,
    /// The source devices it sits on (the start-up prompts' `device`).
    pub devices: Vec<String>,
    pub holds: Vec<String>,
    pub unlock: String,
    pub new_ok: bool,
    pub min_bytes: u64,
    pub max_bytes: u64,
}

/// A mount point whose filesystem may be made as another type.
#[derive(Clone, Debug, Default)]
pub struct Reformat {
    pub mount: String,
    pub kind: String,
    /// Each type it could become: None (allowed) or bko-holt's refusal.
    pub to: Vec<(String, Option<String>)>,
}

/// `fit[]`: a disk whose partitions this plan changes to fit its target.
#[derive(Clone, Debug, Default)]
pub struct Fitted {
    pub disk: String,
    pub target: String,
    pub sector: u64,
    pub old_sectors: Option<u64>,
    pub new_sectors: Option<u64>,
    /// `fit[].lv`: the LV `--fit SRC=fill-lv` grew with the partition
    /// (`vg/root`), its mount, and its sizes.
    pub lv: Option<FittedLv>,
}

/// `fit[].lv` (holt-json.md's open question 37).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FittedLv {
    pub name: String,
    pub mount: Option<String>,
    pub old_bytes: u64,
    pub new_bytes: u64,
}

/// `sizes[].grow.lv` (holt-json.md's open question 37): the LV
/// `--fit SRC=fill-lv` would grow with the partition, or why it can't.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct GrowLv {
    pub possible: bool,
    /// `vg/root`, and the mount of its filesystem (`/`, or `/home` where
    /// the group holds no `/`).
    pub name: Option<String>,
    pub mount: Option<String>,
    pub old_bytes: Option<u64>,
    pub to_bytes: Option<u64>,
    pub why: Option<String>,
    /// The PV is inside LUKS on the partition.
    pub luks: bool,
}

/// A command of the plan's `open` list (holt-json.md's open question 38):
/// what `--only open` would run, as a stage's commands are given.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PlanCmd {
    pub kind: String,
    pub argv: Vec<String>,
    pub why: Option<String>,
    pub path: Option<String>,
    pub dev: Option<String>,
    pub stdin_bytes: Option<u64>,
}

/// How far a disk may differ before the screens stop offering a change by
/// themselves (rescue-screens.md, open question 3, answered 2026-11-24):
/// up to this, an offer; beyond it, the user's decision (smaller) or the
/// keep-or-grow screen (bigger).  holt-json.md's J5 puts it here.
pub const OFFER_PCT: f64 = 10.0;

/// The verdicts this knows (holt-json.md, "Disks of another size").
pub const VERDICTS: &[&str] = &[
    "same",
    "smaller_slack",
    "smaller",
    "bigger",
    "data_wont_fit",
    "cant_resize",
    "beyond_limit",
];

fn f64_of(v: &Value, k: &str) -> Option<f64> {
    match v.get(k)? {
        Value::Float(f) => Some(*f),
        Value::UInt(u) => Some(*u as f64),
        Value::Int(i) => Some(*i as f64),
        _ => None,
    }
}

#[derive(Clone, Debug, Default)]
pub struct Plan {
    pub ok: bool,
    pub plan_sha256: String,
    pub hostname: Option<String>,
    pub os_name: Option<String>,
    pub family: Option<String>,
    pub reformat_possible: bool,
    pub same_machine: bool,
    pub disks: Vec<Pair>,
    pub candidates: Vec<Disk>,
    pub keys: Vec<Key>,
    /// The tokens a restore can't keep, to enrol again after the first
    /// start: (container, kind: `systemd-tpm2`, `systemd-fido2`, ...).
    pub tokens: Vec<(String, String)>,
    /// This computer was started in UEFI mode and its variables can be
    /// written (`here.efivars`); None when the plan doesn't say.
    pub efivars: Option<bool>,
    /// The mode this computer was started in (`here.boot_mode`: `uefi`,
    /// `bios`), when the plan says.
    pub boot_mode: Option<String>,
    /// The programs the assemble stage runs (the Restore's label for it).
    pub assemble: Vec<String>,
    pub reformat: Vec<Reformat>,
    pub fit: Vec<Fitted>,
    pub problems: Vec<Problem>,
    pub notes: Vec<Problem>,
    pub text: String,
    /// The plan document's `open` (open question 38): what Go on's open
    /// stage runs.  None from a bko-holt before it, which doesn't list
    /// them: not known, which isn't the same as none (an empty list).
    pub open: Option<Vec<PlanCmd>>,
}

impl Plan {
    pub fn candidate(&self, node: &str) -> Option<&Disk> {
        self.candidates.iter().find(|c| c.node == node)
    }

    /// The disk this plan puts old disk `source` on.
    pub fn target_of(&self, source: &str) -> Option<&Disk> {
        let node = self
            .disks
            .iter()
            .find(|p| p.source.name == source)?
            .target
            .as_ref()?
            .node
            .clone();
        self.candidate(&node)
    }

    /// `NOT_IN_BACKUP`'s problem, when it names a disk.
    pub fn not_in_backup(&self) -> Option<&Problem> {
        self.problems
            .iter()
            .find(|p| p.code == NOT_IN_BACKUP && !p.disks.is_empty())
    }

    /// What the plan says of a restore that may run out of room: first of the live
    /// system, then of its snapshots.
    pub fn room_notes(&self) -> impl Iterator<Item = &Problem> {
        ["live_may_not_fit", "snapshots_may_not_fit"]
            .into_iter()
            .flat_map(|c| self.notes.iter().filter(move |n| n.code == c))
    }

    /// The problems of these codes.
    pub fn problems_in<'a>(&'a self, codes: &'a [&str]) -> impl Iterator<Item = &'a Problem> + 'a {
        self.problems
            .iter()
            .filter(move |p| codes.contains(&p.code.as_str()))
    }
}

/// The plan document, once it is one this reads.
pub fn read_plan(v: &Value) -> Result<Plan, String> {
    if v.get_u64("schema") != Some(PLAN_SCHEMA) {
        return Err(format!(
            "a plan of schema {:?}",
            v.get("schema").map(Value::compact)
        ));
    }
    let size = |x: &Value| -> Size {
        Size {
            source: st(x, "source").unwrap_or_default(),
            verdict: st(x, "verdict").unwrap_or_default(),
            fit_pct: x.get_u64("fit_pct"),
            change_pct: f64_of(x, "change_pct"),
            partition: st(x, "partition"),
            mount: st(x, "mount"),
            old_bytes: x.get_u64("old_bytes"),
            new_bytes: x.get_u64("new_bytes"),
            used_bytes: x.get_u64("used_bytes"),
            needed_bytes: x.get_u64("needed_bytes"),
            most_bytes: x.get_u64("most_bytes"),
            data_fits: x.get_bool("data_fits"),
            reason: st(x, "reason"),
            why: st(x, "why"),
            grow_to: x
                .get("grow")
                .filter(|g| g.get_bool("possible") == Some(true))
                .and_then(|g| g.get_u64("to_bytes")),
            grow_why: x
                .get("grow")
                .filter(|g| g.get_bool("possible") == Some(false))
                .and_then(|g| st(g, "why")),
            grow_stays: x
                .get("grow")
                .filter(|g| g.get_bool("possible") == Some(true))
                .and_then(|g| st(g, "mount_stays")),
            grow_unused: x
                .get("grow")
                .filter(|g| g.get_bool("possible") == Some(true))
                .and_then(|g| g.get_u64("unused_bytes"))
                .unwrap_or(0),
            grow_lv: x
                .get("grow")
                .filter(|g| g.get_bool("possible") == Some(true))
                .and_then(|g| g.get("lv"))
                .filter(|l| l.as_object().is_some())
                .map(|l| GrowLv {
                    possible: l.get_bool("possible") == Some(true),
                    name: st(l, "name"),
                    mount: st(l, "mount"),
                    old_bytes: l.get_u64("old_bytes"),
                    to_bytes: l.get_u64("to_bytes"),
                    why: st(l, "why"),
                    luks: l.get_bool("luks") == Some(true),
                }),
            fill: x.get_bool("fill") == Some(true),
        }
    };
    let disk = |x: &Value| -> Result<Disk, String> {
        let node = st(x, "node")
            .filter(|n| !n.is_empty())
            .ok_or("a disk with no node")?;
        Ok(Disk {
            path: st(x, "path").unwrap_or_else(|| format!("/dev/{node}")),
            node,
            by_id: st(x, "by_id"),
            size_bytes: x.get_u64("size_bytes").unwrap_or(0),
            model: st(x, "model"),
            serial: st(x, "serial").filter(|s| !s.trim().is_empty()),
            serial_shared: x.get_bool("serial_shared") == Some(true),
            target_of: st(x, "target_of"),
            blank: x.get_bool("blank") == Some(true),
            unread: st(x, "unread"),
            contents: x
                .arr_at(&["contents"])
                .iter()
                .map(|c| Content {
                    dev: st(c, "dev").unwrap_or_default(),
                    kind: st(c, "type"),
                    label: st(c, "label"),
                    size_bytes: c.get_u64("size_bytes"),
                    used_bytes: c.get_u64("used_bytes"),
                })
                .collect(),
            // A refusal whose shape isn't known refuses all the same.
            refused: match x.get("refused") {
                None | Some(Value::Null) => None,
                Some(r) => Some((
                    st(r, "code").unwrap_or_else(|| "unknown".into()),
                    st(r, "text").unwrap_or_default(),
                )),
            },
            sizes: x.arr_at(&["sizes"]).iter().map(size).collect(),
        })
    };
    let mut disks = Vec::new();
    for p in v.arr_at(&["disks"]) {
        let s = p.get("source").ok_or("a disk with no source")?;
        let largest = s
            .get("largest")
            .filter(|l| !matches!(l, Value::Null))
            .map(|l| Largest {
                partition: st(l, "partition"),
                size_bytes: l.get_u64("size_bytes"),
                mount: st(l, "mount"),
                used_bytes: l.get_u64("used_bytes"),
            });
        let source = Source {
            name: st(s, "name")
                .filter(|n| !n.is_empty())
                .ok_or("an old disk with no name")?,
            size_bytes: s.get_u64("size_bytes").unwrap_or(0),
            model: st(s, "model"),
            serial: st(s, "serial").filter(|x| !x.trim().is_empty()),
            mounts: strs(s, "mounts"),
            system: s.get_bool("system").unwrap_or(false),
            largest,
        };
        let target = match p.get("target") {
            None | Some(Value::Null) => None,
            Some(t) => Some(Target {
                node: st(t, "node").ok_or("a target with no node")?,
                matched_by: st(t, "matched_by").unwrap_or_default(),
                same_identity: t.get_bool("same_identity") == Some(true),
                // Missing is written: the serials are asked for it.
                will_erase: t.get_bool("will_erase") != Some(false),
                writes: strs(t, "writes"),
            }),
        };
        disks.push(Pair { source, target });
    }
    let candidates = v
        .arr_at(&["candidates"])
        .iter()
        .map(disk)
        .collect::<Result<Vec<_>, _>>()?;
    let keys = v
        .arr_at(&["keys"])
        .iter()
        .map(|k| Key {
            group: st(k, "group").unwrap_or_default(),
            kind: st(k, "kind").unwrap_or_default(),
            names: strs(k, "names"),
            devices: strs(k, "devices"),
            holds: strs(k, "holds"),
            unlock: st(k, "unlock").unwrap_or_default(),
            new_ok: k.get_bool("new_ok") == Some(true),
            min_bytes: k.get_u64("min_bytes").unwrap_or(1),
            max_bytes: k.get_u64("max_bytes").unwrap_or(512),
        })
        .collect();
    let reformat = v
        .arr_at(&["reformat"])
        .iter()
        .map(|r| Reformat {
            mount: st(r, "mount").unwrap_or_default(),
            kind: st(r, "type").unwrap_or_default(),
            to: match r.get("to") {
                Some(Value::Obj(kv)) => kv
                    .iter()
                    .map(|(t, why)| match why {
                        Value::Null => (t.clone(), None),
                        w => (
                            t.clone(),
                            Some(st(w, "text").unwrap_or_else(|| "bko-holt refuses it".into())),
                        ),
                    })
                    .collect(),
                _ => Vec::new(),
            },
        })
        .collect();
    let fit = v
        .arr_at(&["fit"])
        .iter()
        .map(|f| {
            let part = f.get("partition").filter(|p| !matches!(p, Value::Null));
            Fitted {
                disk: st(f, "disk").unwrap_or_default(),
                target: st(f, "target").unwrap_or_default(),
                sector: f.get_u64("sector").unwrap_or(512),
                old_sectors: part.and_then(|p| p.get_u64("old_sectors")),
                new_sectors: part.and_then(|p| p.get_u64("new_sectors")),
                lv: f
                    .get("lv")
                    .filter(|l| l.as_object().is_some())
                    .and_then(|l| {
                        Some(FittedLv {
                            name: st(l, "name")?,
                            mount: st(l, "mount"),
                            old_bytes: l.get_u64("old_bytes")?,
                            new_bytes: l.get_u64("new_bytes")?,
                        })
                    }),
            }
        })
        .collect();
    let coded = |k: &str| -> Vec<Problem> { v.arr_at(&[k]).iter().map(problem).collect() };
    let source = v.get("source");
    Ok(Plan {
        ok: v.get_bool("ok") == Some(true),
        plan_sha256: st(v, "plan_sha256")
            .filter(|h| h.len() == 64 && h.bytes().all(|b| b.is_ascii_hexdigit()))
            .ok_or("no plan_sha256")?,
        hostname: source.and_then(|s| st(s, "hostname")),
        os_name: source.and_then(|s| {
            s.at(&["os", "name"])
                .and_then(Value::as_str)
                .map(str::to_string)
        }),
        family: source.and_then(|s| st(s, "family")),
        reformat_possible: source.and_then(|s| s.get_bool("reformat_possible")) == Some(true),
        same_machine: v.at(&["here", "same_machine"]).and_then(Value::as_bool) == Some(true),
        disks,
        candidates,
        keys,
        tokens: v
            .arr_at(&["tokens"])
            .iter()
            .map(|t| {
                (
                    st(t, "container").unwrap_or_default(),
                    st(t, "kind").unwrap_or_default(),
                )
            })
            .collect(),
        efivars: v.at(&["here", "efivars"]).and_then(Value::as_bool),
        boot_mode: v
            .at(&["here", "boot_mode"])
            .and_then(Value::as_str)
            .map(str::to_string),
        assemble: v
            .arr_at(&["stages"])
            .iter()
            .filter(|x| x.get_str("name") == Some("assemble"))
            .flat_map(|x| x.arr_at(&["commands"]).iter())
            .filter_map(|c| {
                c.arr_at(&["argv"])
                    .first()
                    .and_then(Value::as_str)
                    .map(|p| p.rsplit('/').next().unwrap_or(p).to_string())
            })
            .collect(),
        reformat,
        fit,
        problems: coded("problems"),
        notes: coded("notes"),
        text: st(v, "text").unwrap_or_default(),
        open: match v.get("open") {
            Some(Value::Arr(a)) => Some(
                a.iter()
                    .map(|c| PlanCmd {
                        kind: st(c, "kind").unwrap_or_default(),
                        argv: strs(c, "argv"),
                        why: st(c, "why"),
                        path: st(c, "path"),
                        dev: st(c, "dev"),
                        stdin_bytes: c.get_u64("stdin_bytes"),
                    })
                    .collect(),
            ),
            _ => None,
        },
    })
}

/// What a candidate is for one old disk, by the screens' rule.
#[derive(Clone, Debug, PartialEq)]
pub enum Fits {
    /// As it is: the same size.
    Same,
    /// Up to OFFER_PCT smaller (or only free space lost), the data
    /// fitting: the offer, with `--fit SRC=PCT`.
    LittleSmaller(u64),
    /// More than OFFER_PCT smaller, the data fitting: the user decides,
    /// with `--fit SRC=PCT` up to 99 % and `--fit SRC=fill` past it (the
    /// data deciding).
    MuchSmaller(Fit),
    /// An older bko-holt's `beyond_limit`: the data fits, but the shrink
    /// is more than its `--fit` took.  This bko-holt says `smaller` with
    /// `fill` instead.
    BeyondLimit,
    /// Up to OFFER_PCT bigger: the grow offer, with PCT.
    LittleBigger(u64),
    /// More bigger, or no percentage fills it: keep the old sizes, or
    /// grow to fill (`--fit SRC=fill`) where `grow_to` says it can.
    MuchBigger,
    /// Can't be taken, and why: the figures, or bko-holt's reason.
    Refused,
}

pub fn fits(s: Option<&Size>) -> Fits {
    let Some(s) = s else { return Fits::Same };
    let pct = s.change_pct.unwrap_or(f64::MAX);
    match s.verdict.as_str() {
        "same" => Fits::Same,
        "smaller_slack" => s.fit_pct.map_or(Fits::Refused, Fits::LittleSmaller),
        "smaller" if s.data_fits == Some(true) => match s.fit_pct {
            // DECISION(size-offer-limit): up to 10 % smaller, a change of size is offered; beyond
            // that, the user decides on a screen of its own. Alternative: another limit, or always
            // ask. User, 2026-11-24.
            Some(p) if pct <= OFFER_PCT => Fits::LittleSmaller(p),
            Some(p) => Fits::MuchSmaller(Fit::Pct(p)),
            None if s.fill => Fits::MuchSmaller(Fit::Fill),
            None => Fits::Refused,
        },
        "beyond_limit" if s.data_fits == Some(true) => Fits::BeyondLimit,
        "bigger" => match s.fit_pct {
            Some(p) if pct <= OFFER_PCT => Fits::LittleBigger(p),
            _ => Fits::MuchBigger,
        },
        // data_wont_fit, cant_resize, and any verdict this doesn't know.
        _ => Fits::Refused,
    }
}

#[derive(Clone, Debug, Default)]
pub struct StageRow {
    pub name: String,
    pub state: String,
    pub why: String,
}

#[derive(Clone, Debug, Default)]
pub struct Status {
    pub stages: Vec<StageRow>,
    pub next: Option<String>,
    pub all_done: bool,
    pub partitioned: Vec<String>,
    pub restore_started: bool,
    pub restore_complete: bool,
    /// The boot stage ran to its end on this session's copy.
    pub booted: bool,
    /// The backup this session's copy there is of, as `--snapshot` named
    /// it; None when bko-holt can't say (a reboot forgot it).
    pub snapshot: Option<String>,
    pub recorded: Vec<String>,
    pub go_on: bool,
    pub why_not: Vec<String>,
    /// What Go on runs, each `--only STAGE --commit` (status's
    /// `resume.stages`, RT10o): empty from a bko-holt before it, or
    /// without Go on.  `open` first after a reboot (J14).
    pub resume_stages: Vec<String>,
    /// The targets that hold an earlier restore of the layout with no
    /// record of this session (`ours`, not the source's own disk:
    /// `same_identity` false, `recorded` false): a reboot forgot them.
    pub earlier: Vec<String>,
    /// Something of the layout is open here (containers, pools, mounts
    /// under the target), or status doesn't say: Start again closes
    /// first (J14).
    pub open: bool,
    /// Each thing open, by its name or path; None when status doesn't say.
    pub open_what: Option<Vec<String>>,
    /// The targets whose table or file systems are the layout's (`ours`).
    pub ours: Vec<String>,
    pub problems: Vec<Problem>,
}

/// The stages load runs, in order: the only words status's `next` may
/// be, as `--only` takes them.
pub const STAGES: &[&str] = &[
    "partition",
    "assemble",
    "format",
    "mount",
    "restore",
    "boot",
    "close",
];

/// The stages Go on may run (status's `resume.stages`): load's writing
/// ones and `open` (J14, RT10o), which opens what an earlier session's
/// assemble made, making nothing.
pub const GO_ON_STAGES: &[&str] = &[
    "open",
    "partition",
    "assemble",
    "format",
    "mount",
    "restore",
    "boot",
    "close",
];

impl Status {
    /// bko-holt's work is on these disks (rescue-screens.md, "7. Resume
    /// offer"): what this session recorded.  The source's own disk is
    /// "ours" too, so `ours` alone is no evidence (J19).
    pub fn work_found(&self) -> bool {
        !self.recorded.is_empty()
            || !self.partitioned.is_empty()
            || self.restore_started
            || self.found_earlier()
    }

    /// A target holds an earlier restore this session has no record of (a
    /// reboot forgot it): `earlier`, on tables that are the layout's
    /// (partition's row done), as bko-holt's open gate takes them.
    pub fn found_earlier(&self) -> bool {
        !self.earlier.is_empty() && self.done("partition")
    }

    /// Go on makes the file systems anew, so no file copied before is left
    /// on them.
    pub fn makes_anew(&self) -> bool {
        self.resume_stages
            .first()
            .or(self.next.as_ref())
            .is_some_and(|x| ["partition", "assemble", "format"].contains(&x.as_str()))
    }

    /// Go on opens first: an earlier session's work, after a reboot (J14).
    pub fn opens(&self) -> bool {
        self.resume_stages.first().is_some_and(|x| x == "open")
    }

    /// And none of its runs wipes a disk or makes anything on one.
    pub fn only_opens(&self) -> bool {
        let makes = |x: &String| ["partition", "assemble", "format"].contains(&x.as_str());
        self.opens() && !self.resume_stages.iter().any(makes)
    }

    /// A stage is done only when status says `done` (any other word,
    /// known or not, isn't).
    pub fn done(&self, stage: &str) -> bool {
        self.stages
            .iter()
            .any(|r| r.name == stage && r.state == "done")
    }
}

pub fn read_status(v: &Value) -> Result<Status, String> {
    if v.get_u64("schema") != Some(STATUS_SCHEMA) {
        return Err(format!(
            "a status of schema {:?}",
            v.get("schema").map(Value::compact)
        ));
    }
    let resume_stages: Vec<String> = v
        .arr_at(&["resume", "stages"])
        .iter()
        .filter_map(Value::as_str)
        .map(str::to_string)
        .collect();
    // Fail closed: a stage this doesn't run is no Go on.
    let unknown: Vec<&String> = resume_stages
        .iter()
        .filter(|x| !GO_ON_STAGES.contains(&x.as_str()))
        .collect();
    let mut why_not: Vec<String> = v
        .at(&["resume", "why"])
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    if let Some(x) = unknown.first() {
        why_not.push(format!(
            "bko-holt's Go on runs a stage this bko-rescue doesn't know ({x})"
        ));
    }
    Ok(Status {
        stages: v
            .arr_at(&["stages"])
            .iter()
            .map(|r| StageRow {
                name: st(r, "name").unwrap_or_default(),
                state: st(r, "state").unwrap_or_default(),
                why: st(r, "why").unwrap_or_default(),
            })
            .collect(),
        // A stage this doesn't know is no stage to run.
        next: st(v, "next").filter(|n| STAGES.contains(&n.as_str())),
        all_done: v.get_bool("all_done") == Some(true),
        partitioned: v
            .at(&["marks", "partitioned"])
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default(),
        restore_started: v.at(&["marks", "restore_started"]).and_then(Value::as_bool) == Some(true),
        restore_complete: v
            .at(&["marks", "restore_complete"])
            .and_then(Value::as_bool)
            == Some(true),
        booted: v.at(&["marks", "boot"]).and_then(Value::as_bool) == Some(true),
        snapshot: v
            .at(&["marks", "snapshot"])
            .and_then(Value::as_str)
            .map(str::to_string),
        recorded: v
            .arr_at(&["targets"])
            .iter()
            .filter(|t| t.get_bool("recorded") == Some(true))
            .filter_map(|t| st(t, "node"))
            .collect(),
        // Fail closed: Go on only when bko-holt says it is safe.
        go_on: v.at(&["resume", "go_on"]).and_then(Value::as_bool) == Some(true)
            && unknown.is_empty(),
        why_not,
        resume_stages: if unknown.is_empty() {
            resume_stages.clone()
        } else {
            Vec::new()
        },
        earlier: v
            .arr_at(&["targets"])
            .iter()
            // Fail closed: only a disk bko-holt says open may take (`resumable`:
            // known to be another disk than the source's own); a bko-holt
            // that doesn't say gives none.
            .filter(|t| {
                t.get_bool("ours") == Some(true)
                    && t.get_bool("same_identity") == Some(false)
                    && t.get_bool("recorded") == Some(false)
                    && t.get_bool("resumable") == Some(true)
            })
            .filter_map(|t| st(t, "node"))
            .collect(),
        // Fail closed: what isn't said is taken as open.
        open: v.get("open").is_none_or(|o| {
            ["containers", "pools", "mounted"].iter().any(|k| {
                o.get(k)
                    .and_then(Value::as_array)
                    .is_none_or(|a| !a.is_empty())
            })
        }),
        open_what: v.get("open").and_then(|o| {
            let mut all = Vec::new();
            for k in ["containers", "pools", "mounted"] {
                all.extend(
                    o.get(k)?
                        .as_array()?
                        .iter()
                        .map(|x| format!("{k} {}", x.compact())),
                );
            }
            Some(all)
        }),
        ours: v
            .arr_at(&["targets"])
            .iter()
            .filter(|t| t.get_bool("ours") == Some(true))
            .filter_map(|t| st(t, "node"))
            .collect(),
        problems: v.arr_at(&["problems"]).iter().map(problem).collect(),
    })
}

/// Bytes as disks are sold: decimal GB or TB, three significant figures
/// (rescue-screens.md, "Conventions").
pub fn gb(n: u64) -> String {
    if n < 1_000_000_000 {
        let mb = n as f64 / 1e6;
        return if mb >= 100.0 {
            format!("{mb:.0} MB")
        } else if mb >= 10.0 {
            format!("{mb:.1} MB")
        } else {
            format!("{mb:.2} MB")
        };
    }
    crate::demo::size(n)
}

/// A percentage to one decimal, as bko-holt gives it: `4.3`.
pub fn pct(p: f64) -> String {
    format!("{p:.1}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::json;

    fn size(verdict: &str, fit: Option<u64>, change: Option<f64>, data: Option<bool>) -> Size {
        Size {
            verdict: verdict.into(),
            fit_pct: fit,
            change_pct: change,
            data_fits: data,
            ..Size::default()
        }
    }

    /// A btrfs that may shrink though it may not fit: no word of room to spare.
    #[test]
    fn a_shrink_without_room_to_spare_isnt_called_roomy() {
        use crate::app::strings::{decide_sizes, shrink_text};
        let of = |need, most| {
            Size {
                needed_bytes: need,
                most_bytes: most,
                ..size("smaller", Some(9), None, Some(true))
            }
            .is_roomy()
        };
        assert!(of(Some(7), Some(7)) && of(None, Some(7)) && !of(Some(8), Some(7)));
        for roomy in [true, false] {
            let a = shrink_text(true, "/", "9 GB", "8 GB", "9", Some("7 GB"), roomy);
            let b = decide_sizes("/", "9", "9 GB", "8 GB", "7 GB", true, roomy);
            for t in [a, b] {
                assert_eq!(
                    (
                        t.contains("fits with room to spare, not counting any snapshots"),
                        t.contains("may not fit.  The Review screen will tell")
                    ),
                    (roomy, !roomy),
                    "{t}"
                );
            }
        }
    }

    #[test]
    fn status_says_what_is_open_and_which_stage_is_next() {
        let doc = |open: &str, next: &str| {
            json::parse(&format!(
                r#"{{"schema": 1, "next": {next}, {open} "stages": []}}"#
            ))
            .unwrap()
        };
        let st = read_status(&doc(
            r#""open": {"containers": [], "pools": [], "mounted": []},"#,
            r#""assemble""#,
        ))
        .unwrap();
        assert!(!st.open);
        assert_eq!(st.next.as_deref(), Some("assemble"));
        let st = read_status(&doc(r#""open": {"containers": [{"source": "md1", "node": "/dev/mapper/md1_crypt"}], "pools": [], "mounted": []},"#, "null")).unwrap();
        assert!(st.open && st.next.is_none());
        // Fail closed: not said, or said oddly, is open.
        assert!(read_status(&doc("", r#""close""#)).unwrap().open);
        assert!(
            read_status(&doc(r#""open": {"containers": []},"#, r#""close""#))
                .unwrap()
                .open
        );
        // A stage this doesn't know never reaches --only.
        assert_eq!(read_status(&doc("", r#""--commit""#)).unwrap().next, None);
        assert_eq!(
            read_status(&doc("", r#""open""#)).unwrap().next,
            None,
            "status's next is never open: Go on's stages say it"
        );
    }

    /// After a reboot (J14, RT10o): Go on's stages begin with open, and a
    /// target that is ours, not the source's own disk and unrecorded is
    /// work found; a stage this doesn't know is no Go on.
    #[test]
    fn go_on_after_a_reboot_opens() {
        let doc = |stages: &str, targets: &str| {
            json::parse(&format!(r#"{{"schema": 1, "next": null, "stages": [{{"name": "partition", "state": "done", "why": ""}}], "targets": {targets}, "resume": {{"go_on": true, "why": [], "stages": {stages}}}}}"#)).unwrap()
        };
        let t = r#"[{"source": "vda", "node": "vdb", "ours": true, "same_identity": false, "recorded": false, "resumable": true}]"#;
        let st = read_status(&doc(r#"["open", "mount", "restore", "boot", "close"]"#, t)).unwrap();
        assert!(st.go_on && st.opens() && st.work_found(), "{st:?}");
        assert_eq!(st.earlier, ["vdb"]);
        assert_eq!(
            st.resume_stages,
            ["open", "mount", "restore", "boot", "close"]
        );
        assert!(st.only_opens());
        for x in ["partition", "assemble", "format"] {
            let st = read_status(&doc(&format!(r#"["open", "{x}", "close"]"#), t)).unwrap();
            assert!(st.opens() && !st.only_opens(), "{x}");
        }
        // The source's own disk is no evidence (J19), nor a disk without
        // the layout's table.
        let same = r#"[{"source": "vda", "node": "vdb", "ours": true, "same_identity": true, "recorded": false}]"#;
        assert!(!read_status(&doc("[]", same)).unwrap().work_found());
        // Nor one bko-holt can't tell from it (no serial or WWID to
        // compare: `resumable` false), nor one it says nothing of.
        for r in [r#", "resumable": false"#, ""] {
            let unknown = format!(
                r#"[{{"source": "vda", "node": "vdb", "ours": true, "same_identity": false, "recorded": false{r}}}]"#
            );
            let st = read_status(&doc("[]", &unknown)).unwrap();
            assert!(st.earlier.is_empty() && !st.work_found(), "{unknown}");
        }
        let mut fresh = read_status(&doc("[]", t)).unwrap();
        fresh.stages[0].state = "not_done".into();
        assert!(!fresh.work_found());
        // From a bko-holt before RT10o: no stages, next's way.
        let old = json::parse(
            r#"{"schema": 1, "next": "mount", "stages": [], "resume": {"go_on": true, "why": []}}"#,
        )
        .unwrap();
        let st = read_status(&old).unwrap();
        assert!(st.go_on && !st.opens() && !st.only_opens() && st.resume_stages.is_empty());
        // A stage this doesn't run: no Go on, and why.
        let st = read_status(&doc(r#"["open", "unlock", "close"]"#, t)).unwrap();
        assert!(
            !st.go_on && st.resume_stages.is_empty() && st.why_not[0].contains("(unlock)"),
            "{st:?}"
        );
    }

    #[test]
    fn the_size_rule_is_the_screens() {
        assert_eq!(fits(None), Fits::Same);
        assert_eq!(
            fits(Some(&size("smaller", Some(5), Some(4.3), Some(true)))),
            Fits::LittleSmaller(5)
        );
        assert_eq!(
            fits(Some(&size("smaller", Some(10), Some(10.0), Some(true)))),
            Fits::LittleSmaller(10),
            "10 % is still the offer"
        );
        assert_eq!(
            fits(Some(&size("smaller", Some(39), Some(38.7), Some(true)))),
            Fits::MuchSmaller(Fit::Pct(39))
        );
        assert_eq!(
            fits(Some(&size("smaller", Some(99), Some(98.6), Some(true)))),
            Fits::MuchSmaller(Fit::Pct(99))
        );
        // Past 99 %: fill's, the data deciding.
        let mut past = size("smaller", None, Some(99.4), Some(true));
        past.fill = true;
        assert_eq!(fits(Some(&past)), Fits::MuchSmaller(Fit::Fill));
        past.fill = false;
        assert_eq!(
            fits(Some(&past)),
            Fits::Refused,
            "no percentage and no fill: not taken"
        );
        assert_eq!(
            fits(Some(&size("smaller", Some(39), Some(38.7), None))),
            Fits::Refused,
            "no word on the data: not taken"
        );
        assert_eq!(
            fits(Some(&size("smaller_slack", Some(1), Some(0.0), Some(true)))),
            Fits::LittleSmaller(1)
        );
        assert_eq!(
            fits(Some(&size("beyond_limit", None, Some(60.2), Some(true)))),
            Fits::BeyondLimit
        );
        assert_eq!(
            fits(Some(&size("data_wont_fit", None, None, Some(false)))),
            Fits::Refused
        );
        assert_eq!(
            fits(Some(&size("cant_resize", None, None, None))),
            Fits::Refused
        );
        assert_eq!(
            fits(Some(&size("bigger", Some(5), Some(4.9), Some(true)))),
            Fits::LittleBigger(5)
        );
        assert_eq!(
            fits(Some(&size("bigger", None, None, Some(true)))),
            Fits::MuchBigger
        );
        assert_eq!(
            fits(Some(&size("bigger", Some(50), Some(50.0), Some(true)))),
            Fits::MuchBigger
        );
        assert_eq!(
            fits(Some(&size(
                "smaller_by_magic",
                Some(1),
                Some(0.1),
                Some(true)
            ))),
            Fits::Refused,
            "a verdict this doesn't know"
        );
    }

    #[test]
    fn sizes_as_disks_are_sold() {
        assert_eq!(gb(500_107_862_016), "500 GB");
        assert_eq!(gb(1_000_204_886_016), "1.00 TB");
        assert_eq!(gb(41_700_000_000), "41.7 GB");
        assert_eq!(gb(12_884_901_888), "12.9 GB");
        assert_eq!(gb(691_236_864), "691 MB");
    }

    /// `raw_image_missing`, as bko-holt writes it for a raw volume and for a
    /// raw partition (holt-json.md, "Plan problems").
    #[test]
    fn a_missing_raw_image_names_its_volume() {
        let of = |more: &str| {
            problem(&json::parse(&format!(r#"{{"code": "raw_image_missing", "text": "x", "path": "/.bko-holt/raw/pve/x.img", "why": "missing"{more}}}"#)).unwrap())
        };
        for (more, lv, mount) in [
            ("", None, None),
            (r#", "lv": "pve/x", "mount": null"#, Some("pve/x"), None),
            (
                r#", "lv": "pve/x", "mount": "/data""#,
                Some("pve/x"),
                Some("/data"),
            ),
        ] {
            let x = of(more);
            assert_eq!((x.lv.as_deref(), x.mount.as_deref()), (lv, mount), "{more}");
        }
    }

    #[test]
    fn a_recorded_plan_reads() {
        let p = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../testvm/rescue/scenarios/rec-debian13-stack/04-plan/stdout"
        );
        let v = json::parse(&std::fs::read_to_string(p).unwrap()).unwrap();
        let plan = read_plan(&v).unwrap();
        assert_eq!(plan.disks.len(), 2);
        assert_eq!(plan.candidates.len(), 4);
        assert_eq!(
            plan.candidates[0].refused.as_ref().map(|r| r.0.as_str()),
            Some("running_root")
        );
        assert_eq!(plan.keys[0].unlock, "passphrase");
        assert!(plan.reformat_possible && plan.ok);
        assert!(plan.text.starts_with("# bko-holt load plan"));
        let s = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../testvm/rescue/scenarios/rec-debian13-stack/08-status-after-partition/stdout"
        );
        let st = read_status(&json::parse(&std::fs::read_to_string(s).unwrap()).unwrap()).unwrap();
        assert!(st.done("partition") && !st.done("assemble"));
        assert!(st.work_found());
    }
}
