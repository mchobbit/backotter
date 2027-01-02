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

/// The note of a volume group that `--leave-out-vg` left out (holt-json.md):
/// what the restored system comes back without (`Problem::missing`).
pub const VG_LEFT_OUT: &str = "vg_left_out";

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
    /// `only_copy`'s: bko-holt doesn't know what is there but by its name
    /// (BitLocker, ReiserFS), so the restore makes nothing in its place.
    pub unrecognised: bool,
    /// `only_copy`'s: an NTFS or exFAT, which the restore doesn't make either.
    pub left_empty: bool,
    /// `only_copy`'s, where it is of several LVs: each one's own, the first
    /// being the one that the other fields are of.
    pub lvs: Vec<Problem>,
    /// `only_copy`'s of an md array: its partitions that nothing mounted, each
    /// with its type, in words (`md0p2 (ext4)`).  The backup may have the others.
    pub partitions: Vec<String>,
    /// `only_copy`'s of an imported ZFS pool (`pool`): its volumes, and its
    /// datasets that nothing mounted, by name.  No backup has them.  With a
    /// volume there is no `way`.
    pub datasets: Vec<String>,
    /// Whether another mount hid one of those datasets.
    pub hides: bool,
    /// Whether the rescue stick made the backup, and hadn't opened that pool.
    pub beside: bool,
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
    /// `unsupported`'s for a volume group that LVM can't make or activate again:
    /// its name.  `only_copy`'s where that group is left out: the one on `dev`.
    pub vg: Option<String>,
    /// The same one's UUID, where the problem is that `--leave-out-vg` isn't for
    /// it.
    pub uuid: Option<String>,
    /// That `unsupported`'s: why LVM can't, a sentence of bko-holt's.
    pub says: Option<String>,
    /// Its ways to restore everything else: one, or one for each of two groups
    /// with one name.  Empty: the system needs them (`vg_needed`).
    pub leave_out_vg: Vec<VgWay>,
    /// Those groups that can't be left out, each with the reason (`why`).
    pub vg_needed: Vec<Vg>,
    /// `VG_LEFT_OUT`'s: what is missing, each a clause.
    pub missing: Vec<String>,
    /// The volumes that are missing with a group; `only_copy`'s: those that the
    /// backup has nothing of.
    pub volumes: Vec<String>,
}

/// A volume group of the source, as a person tells it from another.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Vg {
    pub name: String,
    pub uuid: String,
    /// The devices that it is on (`sda3`).
    pub on: Vec<String>,
    /// Why it can't be left out, words within a sentence.
    pub why: Option<String>,
}

/// A way to restore everything but one or more volume groups.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct VgWay {
    /// What `--leave-out-vg` takes, one for each group.
    pub vgs: Vec<String>,
    pub groups: Vec<Vg>,
    /// Where something of them was mounted, or is by fstab.
    pub mounts: Vec<String>,
    /// What is missing then, each a clause.
    pub missing: Vec<String>,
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

    /// Whether it is an `only_copy` of what the restore makes nothing in place of.
    pub fn is_unmade(&self) -> bool {
        self.code == "only_copy" && (self.unrecognised || self.left_empty) && self.seed_of.is_none()
    }
}

fn vg(v: &Value) -> Vg {
    Vg {
        name: st(v, "name").unwrap_or_default(),
        uuid: st(v, "uuid").unwrap_or_default(),
        on: strs(v, "on"),
        why: st(v, "why"),
    }
}

fn vg_way(v: &Value) -> VgWay {
    VgWay {
        vgs: strs(v, "vgs"),
        groups: v.arr_at(&["groups"]).iter().map(vg).collect(),
        mounts: strs(v, "mounts"),
        missing: strs(v, "missing"),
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
    let datasets = p.arr_at(&["datasets"]);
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
        unrecognised: p.get_bool("unrecognised") == Some(true),
        left_empty: p.get_bool("left_empty") == Some(true),
        lvs: p.arr_at(&["lvs"]).iter().map(problem).collect(),
        partitions: strs(p, "partitions"),
        datasets: datasets.iter().filter_map(|d| st(d, "name")).collect(),
        hides: datasets.iter().any(|d| d.get_bool("hidden") == Some(true)),
        beside: p.get_bool("beside") == Some(true),
        what: st(p, "what"),
        boots: st(p, "boots"),
        loader: p.get_bool("loader") == Some(true),
        again: st(p, "again"),
        vg: st(p, "vg"),
        uuid: st(p, "uuid"),
        says: st(p, "says"),
        // (One that says nothing of what is missing, or what to type, is no
        // way to offer.)
        leave_out_vg: p
            .arr_at(&["leave_out_vg"])
            .iter()
            .map(vg_way)
            .filter(|w| !w.vgs.is_empty() && !w.groups.is_empty() && !w.missing.is_empty())
            .collect(),
        vg_needed: p.arr_at(&["needed"]).iter().map(vg).collect(),
        missing: strs(p, "missing"),
        volumes: strs(p, "volumes"),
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
    /// Something was mounted by FUSE on `FreeBSD`, which doesn't say from which
    /// device: the backup has its files if it was this.
    Fuse,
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
            Some("fuse") => Lack::Fuse,
            Some(_) => Lack::Unknown,
        }
    }

    /// Whether the restored filesystem is empty for certain: not where the
    /// backup has some of its files, or others for its place.
    pub fn empties(self) -> bool {
        matches!(self, Lack::Unmounted | Lack::UnmountedApart | Lack::OwnTree | Lack::Fuse)
    }

    /// Whether no backup of the system ever has it, mounted or not.
    pub fn apart(self) -> bool {
        matches!(self, Lack::UnmountedApart | Lack::OwnTree)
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

/// What the screens show of a plan document.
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
    /// This computer's disk of that kernel name.
    pub fn candidate(&self, node: &str) -> Option<&Disk> {
        self.candidates.iter().find(|c| c.node == node)
    }

    /// The disk this plan puts old disk `source` on.
    pub fn target_of(&self, source: &str) -> Option<&Disk> {
        let pair = self.disks.iter().find(|p| p.source.name == source)?;
        self.candidate(&pair.target.as_ref()?.node)
    }

    /// `NOT_IN_BACKUP`'s problem, when it names a disk.
    pub fn not_in_backup(&self) -> Option<&Problem> {
        self.problems
            .iter()
            .find(|p| p.code == NOT_IN_BACKUP && !p.disks.is_empty())
    }

    /// The problem of volume groups that LVM can't make or activate again, where
    /// everything else can be restored.
    pub fn vg_to_leave_out(&self) -> Option<&Problem> {
        self.problems.iter().find(|p| !p.leave_out_vg.is_empty())
    }

    /// What the plan says is missing with each volume group left out.
    pub fn vgs_left_out(&self) -> impl Iterator<Item = &Problem> {
        self.notes.iter().filter(|n| n.code == VG_LEFT_OUT)
    }

    /// What the plan says of a restore that may run out of room: first of the live
    /// system, then of its snapshots.
    pub fn room_notes(&self) -> impl Iterator<Item = &Problem> {
        ["live_may_not_fit", "snapshots_may_not_fit"]
            .into_iter()
            .flat_map(|code| self.notes.iter().filter(move |n| n.code == code))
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
    // autorewritten
    // Of several errors the first is given, so these four stay in this order.
    if v.get_u64("schema") != Some(PLAN_SCHEMA) {
        let schema = v.get("schema").map(Value::compact);
        return Err(format!("a plan of schema {schema:?}"));
    }
    let disks = each(v, "disks", pair)?;
    let candidates = each(v, "candidates", disk)?;
    let plan_sha256 = st(v, "plan_sha256")
        .filter(|h| h.len() == 64 && h.bytes().all(|b| b.is_ascii_hexdigit()))
        .ok_or("no plan_sha256")?;

    let source = v.get("source").unwrap_or(&Value::Null);
    let here = v.get("here").unwrap_or(&Value::Null);
    Ok(Plan {
        ok: v.get_bool("ok") == Some(true),
        plan_sha256,
        hostname: st(source, "hostname"),
        os_name: source.str_at(&["os", "name"]).map(str::to_string),
        family: st(source, "family"),
        reformat_possible: source.get_bool("reformat_possible") == Some(true),
        same_machine: here.get_bool("same_machine") == Some(true),
        disks,
        candidates,
        keys: all(v, "keys", key),
        tokens: all(v, "tokens", |t| {
            let of = |k| st(t, k).unwrap_or_default();
            (of("container"), of("kind"))
        }),
        efivars: here.get_bool("efivars"),
        boot_mode: st(here, "boot_mode"),
        assemble: v
            .arr_at(&["stages"])
            .iter()
            .filter(|stage| stage.get_str("name") == Some("assemble"))
            .flat_map(|stage| stage.arr_at(&["commands"]))
            .filter_map(program)
            .collect(),
        reformat: all(v, "reformat", reformat),
        fit: all(v, "fit", fitted),
        problems: all(v, "problems", problem),
        notes: all(v, "notes", problem),
        text: st(v, "text").unwrap_or_default(),
        open: v
            .get_arr("open")
            .map(|commands| commands.iter().map(plan_cmd).collect()),
    })
}

/// The array at key K, each entry as OF reads it; none where there is no array.
fn all<T>(v: &Value, k: &str, of: impl Fn(&Value) -> T) -> Vec<T> {
    v.arr_at(&[k]).iter().map(of).collect()
}

/// `all`, up to the first entry that can't be taken: its error.
fn each<T>(v: &Value, k: &str, of: impl Fn(&Value) -> Result<T, String>) -> Result<Vec<T>, String> {
    v.arr_at(&[k]).iter().map(of).collect()
}

/// What is at key K, whatever its kind; null is as good as missing.
fn given<'a>(v: &'a Value, k: &str) -> Option<&'a Value> {
    v.get(k).filter(|x| !x.is_null())
}

/// The number at key K, whole or not.
fn f64_of(v: &Value, k: &str) -> Option<f64> {
    match *v.get(k)? {
        Value::Float(f) => Some(f),
        Value::UInt(u) => Some(u as f64),
        Value::Int(i) => Some(i as f64),
        _ => None,
    }
}

/// A disk's serial number; one of spaces alone is none.
fn serial(disk: &Value) -> Option<String> {
    st(disk, "serial").filter(|s| !s.trim().is_empty())
}

fn pair(p: &Value) -> Result<Pair, String> {
    Ok(Pair {
        source: source(p.get("source").ok_or("a disk with no source")?)?,
        target: given(p, "target").map(target).transpose()?,
    })
}

fn source(s: &Value) -> Result<Source, String> {
    // autorewritten
    Ok(Source {
        name: st(s, "name")
            .filter(|n| !n.is_empty())
            .ok_or("an old disk with no name")?,
        size_bytes: s.get_u64("size_bytes").unwrap_or(0),
        model: st(s, "model"),
        serial: serial(s),
        mounts: strs(s, "mounts"),
        system: s.get_bool("system") == Some(true),
        largest: given(s, "largest").map(|l| Largest {
            partition: st(l, "partition"),
            size_bytes: l.get_u64("size_bytes"),
            mount: st(l, "mount"),
            used_bytes: l.get_u64("used_bytes"),
        }),
    })
}

fn target(t: &Value) -> Result<Target, String> {
    Ok(Target {
        node: st(t, "node").ok_or("a target with no node")?,
        matched_by: st(t, "matched_by").unwrap_or_default(),
        same_identity: t.get_bool("same_identity") == Some(true),
        // Missing is written: the serials are asked for it.
        will_erase: t.get_bool("will_erase") != Some(false),
        writes: strs(t, "writes"),
    })
}

fn disk(d: &Value) -> Result<Disk, String> {
    // autorewritten
    let node = st(d, "node")
        .filter(|n| !n.is_empty())
        .ok_or("a disk with no node")?;
    Ok(Disk {
        path: st(d, "path").unwrap_or_else(|| format!("/dev/{node}")),
        node,
        by_id: st(d, "by_id"),
        size_bytes: d.get_u64("size_bytes").unwrap_or(0),
        model: st(d, "model"),
        serial: serial(d),
        serial_shared: d.get_bool("serial_shared") == Some(true),
        target_of: st(d, "target_of"),
        blank: d.get_bool("blank") == Some(true),
        unread: st(d, "unread"),
        contents: all(d, "contents", |c| Content {
            dev: st(c, "dev").unwrap_or_default(),
            kind: st(c, "type"),
            label: st(c, "label"),
            size_bytes: c.get_u64("size_bytes"),
            used_bytes: c.get_u64("used_bytes"),
        }),
        // A refusal whose shape isn't known refuses all the same.
        refused: given(d, "refused").map(|r| {
            let code = st(r, "code").unwrap_or_else(|| "unknown".into());
            (code, st(r, "text").unwrap_or_default())
        }),
        sizes: all(d, "sizes", size),
    })
}

fn size(s: &Value) -> Size {
    // autorewritten
    // Where `grow` doesn't say whether it is possible, nothing of it is taken.
    let grow_where = |possible| {
        s.get("grow")
            .filter(|g| g.get_bool("possible") == Some(possible))
            .unwrap_or(&Value::Null)
    };
    let (grows, stuck) = (grow_where(true), grow_where(false));
    Size {
        source: st(s, "source").unwrap_or_default(),
        verdict: st(s, "verdict").unwrap_or_default(),
        fit_pct: s.get_u64("fit_pct"),
        change_pct: f64_of(s, "change_pct"),
        partition: st(s, "partition"),
        mount: st(s, "mount"),
        old_bytes: s.get_u64("old_bytes"),
        new_bytes: s.get_u64("new_bytes"),
        used_bytes: s.get_u64("used_bytes"),
        needed_bytes: s.get_u64("needed_bytes"),
        most_bytes: s.get_u64("most_bytes"),
        data_fits: s.get_bool("data_fits"),
        reason: st(s, "reason"),
        why: st(s, "why"),
        grow_to: grows.get_u64("to_bytes"),
        grow_why: st(stuck, "why"),
        grow_stays: st(grows, "mount_stays"),
        grow_unused: grows.get_u64("unused_bytes").unwrap_or(0),
        grow_lv: grows
            .get("lv")
            .filter(|lv| lv.as_object().is_some())
            .map(grow_lv),
        fill: s.get_bool("fill") == Some(true),
    }
}

fn grow_lv(lv: &Value) -> GrowLv {
    // autorewritten
    GrowLv {
        possible: lv.get_bool("possible") == Some(true),
        name: st(lv, "name"),
        mount: st(lv, "mount"),
        old_bytes: lv.get_u64("old_bytes"),
        to_bytes: lv.get_u64("to_bytes"),
        why: st(lv, "why"),
        luks: lv.get_bool("luks") == Some(true),
    }
}

fn key(k: &Value) -> Key {
    // autorewritten
    Key {
        group: st(k, "group").unwrap_or_default(),
        kind: st(k, "kind").unwrap_or_default(),
        names: strs(k, "names"),
        devices: strs(k, "devices"),
        holds: strs(k, "holds"),
        unlock: st(k, "unlock").unwrap_or_default(),
        new_ok: k.get_bool("new_ok") == Some(true),
        min_bytes: k.get_u64("min_bytes").unwrap_or(1),
        max_bytes: k.get_u64("max_bytes").unwrap_or(512),
    }
}

fn reformat(r: &Value) -> Reformat {
    // autorewritten
    let refusal = |no: &Value| st(no, "text").unwrap_or_else(|| "bko-holt refuses it".into());
    let types = r.get("to").and_then(Value::as_object);
    Reformat {
        mount: st(r, "mount").unwrap_or_default(),
        kind: st(r, "type").unwrap_or_default(),
        to: types
            .into_iter()
            .flatten()
            .map(|(kind, no)| (kind.clone(), (!no.is_null()).then(|| refusal(no))))
            .collect(),
    }
}

fn fitted(f: &Value) -> Fitted {
    Fitted {
        disk: st(f, "disk").unwrap_or_default(),
        target: st(f, "target").unwrap_or_default(),
        sector: f.get_u64("sector").unwrap_or(512),
        old_sectors: f.u64_at(&["partition", "old_sectors"]),
        new_sectors: f.u64_at(&["partition", "new_sectors"]),
        lv: f.get("lv").and_then(fitted_lv),
    }
}

/// The LV that grew too; one without its name or a size is none.
fn fitted_lv(lv: &Value) -> Option<FittedLv> {
    Some(FittedLv {
        name: st(lv, "name")?,
        mount: st(lv, "mount"),
        old_bytes: lv.get_u64("old_bytes")?,
        new_bytes: lv.get_u64("new_bytes")?,
    })
}

/// The program a stage's command runs, without its directory.
fn program(command: &Value) -> Option<String> {
    let path = command.arr_at(&["argv"]).first()?.as_str()?;
    path.rsplit('/').next().map(str::to_string)
}

fn plan_cmd(c: &Value) -> PlanCmd {
    PlanCmd {
        kind: st(c, "kind").unwrap_or_default(),
        argv: strs(c, "argv"),
        why: st(c, "why"),
        path: st(c, "path"),
        dev: st(c, "dev"),
        stdin_bytes: c.get_u64("stdin_bytes"),
    }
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

/// The rule, from the plan's verdict; no verdict for the pair is the same size.
pub fn fits(s: Option<&Size>) -> Fits {
    // autorewritten
    let Some(s) = s else { return Fits::Same };
    // `smaller` or `bigger` without a figure counts as past OFFER_PCT.
    let pct = s.change_pct.unwrap_or(f64::MAX);
    let data_fits = s.data_fits == Some(true);
    match s.verdict.as_str() {
        "same" => Fits::Same,
        "smaller_slack" => s.fit_pct.map_or(Fits::Refused, Fits::LittleSmaller),
        "smaller" if data_fits => match s.fit_pct {
            // DECISION(size-offer-limit): up to 10 % smaller, a change of size is offered; beyond
            // that, the user decides on a screen of its own. Alternative: another limit, or always
            // ask. User, 2026-11-24.
            Some(p) if pct <= OFFER_PCT => Fits::LittleSmaller(p),
            Some(p) => Fits::MuchSmaller(Fit::Pct(p)),
            None if s.fill => Fits::MuchSmaller(Fit::Fill),
            None => Fits::Refused,
        },
        "beyond_limit" if data_fits => Fits::BeyondLimit,
        "bigger" => match s.fit_pct {
            Some(p) if pct <= OFFER_PCT => Fits::LittleBigger(p),
            _ => Fits::MuchBigger,
        },
        // data_wont_fit, cant_resize, data that isn't said to fit, and any
        // verdict this doesn't know.
        _ => Fits::Refused,
    }
}

/// Bytes as disks are sold: decimal GB or TB, three significant figures
/// (rescue-screens.md, "Conventions"); MB below 1 GB.
pub fn gb(n: u64) -> String {
    // autorewritten
    if n >= 1_000_000_000 {
        return crate::demo::size(n);
    }
    let mb = n as f64 / 1e6;
    let decimals = match mb {
        100.0.. => 0,
        10.0.. => 1,
        _ => 2,
    };
    format!("{mb:.decimals$} MB")
}

/// A percentage to one decimal, as bko-holt gives it: `4.3`.
pub fn pct(p: f64) -> String {
    format!("{p:.1}")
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
    /// bko-holt's next stage is `open`, which `next` leaves out: only Go on runs it.
    pub next_opens: bool,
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
    /// More than those stages may be left: which, status says once they ran
    /// (`resume.ask_again`: after a reboot, what tells it is in a closed
    /// container).
    pub ask_again: bool,
    /// The targets that hold an earlier restore of the layout with no
    /// record of this session (`ours`, not the source's own disk:
    /// `same_identity` false, `recorded` false): a reboot forgot them.
    pub earlier: Vec<String>,
    /// Something of the layout is open here (containers, pools, mounts
    /// under the target), or status doesn't say: Start again closes
    /// first (J14).
    pub open: bool,
    /// Each thing open, as its kind and its JSON (`mounted "/mnt"`); None when
    /// status doesn't say.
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
    SNAPSHOTS,
    "close",
];

/// The stage that makes the btrfs snapshots the system starts without
/// (docs/design/live-first.md).  Only a plan with such snapshots has it, and
/// a bko-holt before it doesn't know it.
pub const SNAPSHOTS: &str = "snapshots";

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
    SNAPSHOTS,
    "close",
];

impl Status {
    /// Whether the plan has the stage `snapshots`: only then it has a row.
    pub fn has_snapshots(&self) -> bool {
        self.stages.iter().any(|r| r.name == SNAPSHOTS)
    }

    /// The stages load runs for this plan, in order.
    pub fn plan_stages(&self) -> impl Iterator<Item = &'static str> {
        stages_of(self.has_snapshots())
    }

    /// Go on makes the other snapshots, and leaves the system as it is.
    pub fn only_snapshots(&self) -> bool {
        let runs = |stage| self.resume_stages.iter().any(|x| x == stage);
        runs(SNAPSHOTS) && !runs("restore") && !runs("boot")
    }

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
    /// on them.  It begins with `next` where a bko-holt before RT10o lists no
    /// stages.
    pub fn makes_anew(&self) -> bool {
        let first = self.resume_stages.first().or(self.next.as_ref());
        first.is_some_and(|stage| makes_or_wipes(stage))
    }

    /// Go on opens first: an earlier session's work, after a reboot (J14).
    pub fn opens(&self) -> bool {
        self.resume_stages
            .first()
            .is_some_and(|stage| stage == "open")
    }

    /// And none of its runs wipes a disk or makes anything on one.
    pub fn only_opens(&self) -> bool {
        self.opens() && !self.resume_stages.iter().any(|stage| makes_or_wipes(stage))
    }

    /// A stage is done only when status says `done` (any other word,
    /// known or not, isn't).
    pub fn done(&self, stage: &str) -> bool {
        self.stages
            .iter()
            .any(|r| r.name == stage && r.state == "done")
    }
}

/// The stages load runs, in order, with `snapshots` or without.
pub fn stages_of(snapshots: bool) -> impl Iterator<Item = &'static str> {
    let all = STAGES.iter().copied();
    all.filter(move |stage| snapshots || *stage != SNAPSHOTS)
}

/// Whether this stage wipes a disk or makes anything on one.
pub fn makes_or_wipes(stage: &str) -> bool {
    ["partition", "assemble", "format"].contains(&stage)
}

/// The status document, once it is one this reads.
pub fn read_status(v: &Value) -> Result<Status, String> {
    // autorewritten
    if v.get_u64("schema") != Some(STATUS_SCHEMA) {
        return Err(format!(
            "a status of schema {:?}",
            v.get("schema").map(Value::compact)
        ));
    }
    // One that is missing says nothing.
    let part = |k| v.get(k).unwrap_or(&Value::Null);
    let (marks, resume) = (part("marks"), part("resume"));

    // Fail closed: Go on only when bko-holt says it is safe.
    let mut go_on = resume.get_bool("go_on") == Some(true);
    let mut why_not = strs(resume, "why");
    let mut resume_stages = strs(resume, "stages");
    // Fail closed: a stage this doesn't run is no Go on.
    let unknown = |stage: &&String| !GO_ON_STAGES.contains(&stage.as_str());
    if let Some(x) = resume_stages.iter().find(unknown) {
        why_not.push(format!(
            "bko-holt's Go on runs a stage this bko-rescue doesn't know ({x})"
        ));
        go_on = false;
        resume_stages.clear();
    }

    // The targets that say each of these flags, in just that way.
    let targets = |flags: &[(&str, bool)]| -> Vec<String> {
        v.arr_at(&["targets"])
            .iter()
            .filter(|t| flags.iter().all(|&(k, is)| t.get_bool(k) == Some(is)))
            .filter_map(|t| st(t, "node"))
            .collect()
    };
    let open_what = open_things(v);
    Ok(Status {
        stages: v.arr_at(&["stages"]).iter().map(stage_row).collect(),
        // A stage this doesn't know is no stage to run.  Nor is `open` (from
        // 2027-01-01): Go on's stages have it, where they may run.
        next: st(v, "next").filter(|n| STAGES.contains(&n.as_str())),
        next_opens: v.get_str("next") == Some("open"),
        all_done: v.get_bool("all_done") == Some(true),
        partitioned: strs(marks, "partitioned"),
        restore_started: marks.get_bool("restore_started") == Some(true),
        restore_complete: marks.get_bool("restore_complete") == Some(true),
        booted: marks.get_bool("boot") == Some(true),
        snapshot: st(marks, "snapshot"),
        recorded: targets(&[("recorded", true)]),
        go_on,
        why_not,
        resume_stages,
        ask_again: go_on && resume.get_bool("ask_again") == Some(true),
        // Fail closed: only a disk bko-holt says open may take (`resumable`:
        // known to be another disk than the source's own); a bko-holt
        // that doesn't say gives none.
        earlier: targets(&[
            ("ours", true),
            ("same_identity", false),
            ("recorded", false),
            ("resumable", true),
        ]),
        // Fail closed: what isn't said is taken as open.
        open: open_what.as_ref().is_none_or(|all| !all.is_empty()),
        open_what,
        ours: targets(&[("ours", true)]),
        problems: v.arr_at(&["problems"]).iter().map(problem).collect(),
    })
}

fn stage_row(r: &Value) -> StageRow {
    StageRow {
        name: st(r, "name").unwrap_or_default(),
        state: st(r, "state").unwrap_or_default(),
        why: st(r, "why").unwrap_or_default(),
    }
}

/// `Status::open_what`: None unless status lists all three kinds.
fn open_things(status: &Value) -> Option<Vec<String>> {
    let open = status.get("open")?;
    let mut all = Vec::new();
    for kind in ["containers", "pools", "mounted"] {
        let things = open.get_arr(kind)?;
        all.extend(things.iter().map(|x| format!("{kind} {}", x.compact())));
    }
    Some(all)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::json;

    const SHA: &str = "0123456789abcdefABCDEF0123456789abcdef0123456789abcdef0123456789";

    fn plan_of(json: &str) -> Result<Plan, String> {
        read_plan(&json::parse(json).unwrap())
    }

    /// A plan this reads, with these keys too.
    fn plan_with(keys: &str) -> Plan {
        plan_of(&format!(
            r#"{{"schema": 1, "plan_sha256": "{SHA}", {keys}}}"#
        ))
        .unwrap()
    }

    fn status_of(json: &str) -> Result<Status, String> {
        read_status(&json::parse(json).unwrap())
    }

    fn status_with(keys: &str) -> Status {
        status_of(&format!(r#"{{"schema": 1, {keys}}}"#)).unwrap()
    }

    fn problem_of(json: &str) -> Problem {
        problem(&json::parse(json).unwrap())
    }

    /// A document that a real bko-holt wrote, from its recorded scenario.
    fn recorded(dir: &str) -> Value {
        let path = format!(
            "{}/../testvm/rescue/scenarios/rec-debian13-stack/{dir}/stdout",
            env!("CARGO_MANIFEST_DIR")
        );
        json::parse(&std::fs::read_to_string(path).unwrap()).unwrap()
    }

    fn size(verdict: &str, fit: Option<u64>, change: Option<f64>, data: Option<bool>) -> Size {
        Size {
            verdict: verdict.into(),
            fit_pct: fit,
            change_pct: change,
            data_fits: data,
            ..Size::default()
        }
    }

    // ---- The plan document

    #[test]
    fn a_recorded_plan_reads() {
        // autorewritten
        let plan = read_plan(&recorded("04-plan")).unwrap();
        assert_eq!(plan.disks.len(), 2);
        assert_eq!(plan.candidates.len(), 4);
        let refused = plan.candidates[0].refused.as_ref();
        assert_eq!(refused.map(|r| r.0.as_str()), Some("running_root"));
        assert_eq!(plan.keys[0].unlock, "passphrase");
        assert!(plan.reformat_possible && plan.ok);
        assert!(plan.text.starts_with("# bko-holt load plan"));

        let st = read_status(&recorded("08-status-after-partition")).unwrap();
        assert!(st.done("partition") && !st.done("assemble"));
        assert!(st.work_found());
    }

    /// Mended one error at a time, a document with all of them gives each in
    /// its turn, the first disk's before the second's.
    #[test]
    fn of_several_errors_the_first_is_given() {
        // autorewritten
        let mut doc = String::from(
            r#"{"schema": 2, "disks": [{"source": {}, "target": {}}, {}], "candidates": [{}]}"#,
        );
        for (error, bad, mended) in [
            (
                r#"a plan of schema Some("2")"#,
                r#"schema": 2"#,
                r#"schema": 1"#,
            ),
            (
                "an old disk with no name",
                r#"source": {}"#,
                r#"source": {"name": "a"}"#,
            ),
            (
                "a target with no node",
                r#"target": {}"#,
                r#"target": {"node": "b"}"#,
            ),
            ("a disk with no source", ", {}]", "]"),
            ("a disk with no node", "[{}]", "[]"),
            ("no plan_sha256", "", ""),
        ] {
            assert_eq!(plan_of(&doc).unwrap_err(), error);
            doc = doc.replace(bad, mended);
        }
    }

    #[test]
    fn only_schema_1_is_read() {
        // autorewritten
        for (doc, schema) in [
            ("{}", "None"),
            ("[1]", "None"),
            ("null", "None"),
            (r#"{"schema": null}"#, r#"Some("null")"#),
            (r#"{"schema": 1.0}"#, r#"Some("1.0")"#),
            (r#"{"schema": "1"}"#, r#"Some("\"1\"")"#),
            (r#"{"schema": 0}"#, r#"Some("0")"#),
        ] {
            let plan = plan_of(doc).unwrap_err();
            assert_eq!(plan, format!("a plan of schema {schema}"));
            let status = status_of(doc).unwrap_err();
            assert_eq!(status, format!("a status of schema {schema}"));
        }
    }

    #[test]
    fn what_a_plan_cant_do_without() {
        // autorewritten
        let error = |key: &str, entry: &str| {
            plan_of(&format!(
                r#"{{"schema": 1, "plan_sha256": "{SHA}", "{key}": [{entry}]}}"#
            ))
            .err()
            .unwrap_or_default()
        };
        for source in ["null", "5", "{}", r#"{"name": ""}"#] {
            let e = error("disks", &format!(r#"{{"source": {source}}}"#));
            assert_eq!(e, "an old disk with no name", "{source}");
        }
        let target = |target: &str| {
            let disk = format!(r#"{{"source": {{"name": "a"}}, "target": {target}}}"#);
            error("disks", &disk)
        };
        assert_eq!(target("5"), "a target with no node");
        assert_eq!(target(r#"{"node": null}"#), "a target with no node");
        assert_eq!(target(r#"{"node": ""}"#), "");
        assert_eq!(target("null"), "", "an old disk that goes nowhere");
        for disk in ["5", r#"{"node": 5}"#, r#"{"node": ""}"#] {
            assert_eq!(error("candidates", disk), "a disk with no node", "{disk}");
        }
        assert_eq!(error("candidates", r#"{"node": " "}"#), "");

        for sha in [
            "",
            &SHA[1..],
            &format!("{SHA}0"),
            &format!(" {}", &SHA[1..]),
            &format!("g{}", &SHA[1..]),
        ] {
            let doc = format!(r#"{{"schema": 1, "plan_sha256": "{sha}"}}"#);
            assert_eq!(plan_of(&doc).unwrap_err(), "no plan_sha256", "{sha:?}");
        }
    }

    /// Every key into its own field.
    #[test]
    fn each_figure_of_a_plan_is_its_own() {
        // autorewritten
        let p = plan_with(
            r#""ok": true, "text": "t",
            "source": {"hostname": "h", "os": {"name": "Debian"}, "family": "linux", "reformat_possible": true},
            "here": {"same_machine": true, "efivars": false, "boot_mode": "uefi"},
            "tokens": [{"container": "c", "kind": "systemd-tpm2"}],
            "notes": [{"code": "n"}], "problems": [{"code": "p"}]"#,
        );
        assert_eq!(p.plan_sha256, SHA);
        assert!(p.ok && p.reformat_possible && p.same_machine);
        assert_eq!(p.hostname.as_deref(), Some("h"));
        assert_eq!(p.os_name.as_deref(), Some("Debian"));
        assert_eq!(p.family.as_deref(), Some("linux"));
        assert_eq!(p.efivars, Some(false));
        assert_eq!(p.boot_mode.as_deref(), Some("uefi"));
        assert_eq!(p.tokens, [("c".into(), "systemd-tpm2".into())]);
        assert_eq!((p.notes[0].code.as_str(), p.notes.len()), ("n", 1));
        assert_eq!((p.problems[0].code.as_str(), p.problems.len()), ("p", 1));
        assert_eq!(p.text, "t");

        let p = plan_with(
            r#""disks": [{
                "source": {"name": "sda", "size_bytes": 1, "model": "m", "serial": "s", "mounts": ["/", 5, "/b"], "system": true,
                           "largest": {"partition": "sda2", "size_bytes": 2, "mount": "/", "used_bytes": 3}},
                "target": {"node": "vdb", "matched_by": "wwid", "same_identity": true, "will_erase": false, "writes": ["format"]}}],
            "keys": [{"group": "g", "kind": "luks", "names": ["n"], "devices": ["d"], "holds": ["/"], "unlock": "u", "new_ok": true, "min_bytes": 8, "max_bytes": 9}],
            "fit": [{"disk": "sda", "target": "vdb", "sector": 4096, "partition": {"old_sectors": 1, "new_sectors": 2},
                     "lv": {"name": "vg/root", "mount": "/", "old_bytes": 3, "new_bytes": 4}}],
            "open": [{"kind": "run", "argv": ["a", "b"], "why": "w", "path": "p", "dev": "d", "stdin_bytes": 5}]"#,
        );
        assert_eq!(
            format!("{:?}", p.disks[0].source),
            r#"Source { name: "sda", size_bytes: 1, model: Some("m"), serial: Some("s"), mounts: ["/", "/b"], system: true, largest: Some(Largest { partition: Some("sda2"), size_bytes: Some(2), mount: Some("/"), used_bytes: Some(3) }) }"#
        );
        assert_eq!(
            format!("{:?}", p.disks[0].target),
            r#"Some(Target { node: "vdb", matched_by: "wwid", same_identity: true, will_erase: false, writes: ["format"] })"#
        );
        assert_eq!(
            format!("{:?}", p.keys),
            r#"[Key { group: "g", kind: "luks", names: ["n"], devices: ["d"], holds: ["/"], unlock: "u", new_ok: true, min_bytes: 8, max_bytes: 9 }]"#
        );
        assert_eq!(
            format!("{:?}", p.fit),
            r#"[Fitted { disk: "sda", target: "vdb", sector: 4096, old_sectors: Some(1), new_sectors: Some(2), lv: Some(FittedLv { name: "vg/root", mount: Some("/"), old_bytes: 3, new_bytes: 4 }) }]"#
        );
        assert_eq!(
            format!("{:?}", p.open),
            r#"Some([PlanCmd { kind: "run", argv: ["a", "b"], why: Some("w"), path: Some("p"), dev: Some("d"), stdin_bytes: Some(5) }])"#
        );
    }

    #[test]
    fn each_figure_of_a_candidate_is_its_own() {
        // autorewritten
        let p = plan_with(
            r#""candidates": [{"node": "vdb", "path": "/dev/x", "by_id": "i", "size_bytes": 1, "model": "m", "serial": "s", "serial_shared": true, "target_of": "sda", "blank": true, "unread": "io",
                "contents": [{"dev": "vdb1", "type": "ext4", "label": "l", "size_bytes": 2, "used_bytes": 3}],
                "refused": {"code": "boot_disk", "text": "no"}},
            {"node": "vdc", "sizes": [{"source": "sda", "verdict": "bigger", "fit_pct": 1, "change_pct": 1.5, "partition": "sda2", "mount": "/",
                "old_bytes": 2, "new_bytes": 3, "used_bytes": 4, "needed_bytes": 5, "most_bytes": 6, "data_fits": true, "reason": "r", "why": "w", "fill": true}]}]"#,
        );
        assert_eq!(
            format!("{:?}", p.candidates[0]),
            r#"Disk { node: "vdb", path: "/dev/x", by_id: Some("i"), size_bytes: 1, model: Some("m"), serial: Some("s"), serial_shared: true, target_of: Some("sda"), blank: true, unread: Some("io"), contents: [Content { dev: "vdb1", kind: Some("ext4"), label: Some("l"), size_bytes: Some(2), used_bytes: Some(3) }], refused: Some(("boot_disk", "no")), sizes: [] }"#
        );
        assert_eq!(
            format!("{:?}", p.candidates[1].sizes),
            r#"[Size { source: "sda", verdict: "bigger", fit_pct: Some(1), change_pct: Some(1.5), partition: Some("sda2"), mount: Some("/"), old_bytes: Some(2), new_bytes: Some(3), used_bytes: Some(4), needed_bytes: Some(5), most_bytes: Some(6), data_fits: Some(true), reason: Some("r"), why: Some("w"), grow_to: None, grow_why: None, grow_stays: None, grow_unused: 0, grow_lv: None, fill: true }]"#
        );
    }

    /// Missing or of a wrong kind, a value is none, empty or false, but for
    /// these.
    #[test]
    fn what_a_plan_doesnt_say() {
        // autorewritten
        let p = plan_with(
            r#""candidates": [{"node": "vdb"}], "keys": [{}], "fit": [{}],
            "disks": [{"source": {"name": "a"}, "target": {"node": "vdb"}},
                      {"source": {"name": "b"}, "target": {"node": "vdb", "will_erase": "no"}}]"#,
        );
        assert_eq!(p.candidates[0].path, "/dev/vdb");
        assert_eq!(p.candidates[0].size_bytes, 0);
        assert_eq!(p.disks[0].source.size_bytes, 0);
        assert_eq!((p.keys[0].min_bytes, p.keys[0].max_bytes), (1, 512));
        assert_eq!(p.fit[0].sector, 512);
        for d in &p.disks {
            let target = d.target.as_ref().unwrap();
            assert!(target.will_erase, "the serials are asked for it");
            assert!(!target.same_identity);
        }
        assert!(!p.ok && !p.reformat_possible && !p.same_machine);
        assert_eq!((p.efivars, p.boot_mode), (None, None));

        let odd = plan_with(
            r#""ok": "true", "keys": [{"new_ok": 1, "min_bytes": -1}],
            "source": {"reformat_possible": 1}, "here": {"same_machine": "yes", "efivars": 1}"#,
        );
        assert!(!odd.ok && !odd.reformat_possible && !odd.same_machine);
        assert_eq!(odd.efivars, None);
        assert_eq!((odd.keys[0].new_ok, odd.keys[0].min_bytes), (false, 1));
    }

    #[test]
    fn a_serial_of_spaces_is_none() {
        // autorewritten
        for (serial, want) in [
            ("  ", None),
            ("\u{a0}", None),
            ("", None),
            (" x ", Some(" x ")),
        ] {
            let p = plan_with(&format!(
                r#""candidates": [{{"node": "vdb", "serial": "{serial}"}}], "disks": [{{"source": {{"name": "sda", "serial": "{serial}"}}}}]"#
            ));
            assert_eq!(p.candidates[0].serial.as_deref(), want, "{serial:?}");
            assert_eq!(p.disks[0].source.serial.as_deref(), want, "{serial:?}");
        }
    }

    /// Fail closed: a refusal whose shape isn't known refuses all the same.
    #[test]
    fn a_refused_disk_stays_refused() {
        // autorewritten
        for (refused, want) in [
            ("null", None),
            ("false", Some(("unknown", ""))),
            ("{}", Some(("unknown", ""))),
            (r#"{"text": "no"}"#, Some(("unknown", "no"))),
            (r#"{"code": "in_use"}"#, Some(("in_use", ""))),
        ] {
            let p = plan_with(&format!(
                r#""candidates": [{{"node": "vdb", "refused": {refused}}}]"#
            ));
            let got = p.candidates[0].refused.as_ref();
            let got = got.map(|(code, text)| (code.as_str(), text.as_str()));
            assert_eq!(got, want, "{refused}");
        }
    }

    /// What fill would do is told only where it can, and why it can't only
    /// where it can't.
    #[test]
    fn grow_goes_by_whether_it_is_possible() {
        // autorewritten
        let sized = |more: &str| {
            let p = plan_with(&format!(
                r#""candidates": [{{"node": "vdb", "sizes": [{{{more}}}]}}]"#
            ));
            p.candidates[0].sizes[0].clone()
        };
        let grow = |possible: &str| {
            sized(&format!(
                r#""grow": {{{possible} "to_bytes": 7, "why": "zfs", "mount_stays": "lvm", "unused_bytes": 6,
                    "lv": {{"possible": true, "name": "vg/root", "mount": "/", "old_bytes": 1, "to_bytes": 2, "why": "w", "luks": true}}}}"#
            ))
        };
        let can = grow(r#""possible": true,"#);
        assert_eq!((can.grow_to, can.grow_unused), (Some(7), 6));
        assert_eq!(can.grow_stays.as_deref(), Some("lvm"));
        assert_eq!(can.grow_why, None);
        let lv = GrowLv {
            possible: true,
            name: Some("vg/root".into()),
            mount: Some("/".into()),
            old_bytes: Some(1),
            to_bytes: Some(2),
            why: Some("w".into()),
            luks: true,
        };
        assert_eq!(can.grow_lv, Some(lv));

        for (possible, why) in [(r#""possible": false,"#, Some("zfs")), ("", None)] {
            let cant = grow(possible);
            assert_eq!(cant.grow_why.as_deref(), why);
            assert_eq!((cant.grow_to, cant.grow_unused), (None, 0));
            assert!(cant.grow_stays.is_none() && cant.grow_lv.is_none());
        }

        // An older bko-holt has no `lv`; an empty one is still an LV.
        for (lv, want) in [
            ("null", None),
            ("true", None),
            ("{}", Some(GrowLv::default())),
        ] {
            let s = sized(&format!(r#""grow": {{"possible": true, "lv": {lv}}}"#));
            assert_eq!(s.grow_lv, want, "{lv}");
        }
        for (change, want) in [("-3", Some(-3.0)), ("4", Some(4.0)), (r#""4""#, None)] {
            let s = sized(&format!(r#""change_pct": {change}"#));
            assert_eq!(s.change_pct, want, "{change}");
        }
    }

    #[test]
    fn an_lv_that_grew_has_a_name_and_both_sizes() {
        // autorewritten
        for lv in [
            "null",
            r#"{"old_bytes": 1, "new_bytes": 2}"#,
            r#"{"name": "vg/root", "new_bytes": 2}"#,
            r#"{"name": "vg/root", "old_bytes": 1}"#,
        ] {
            let p = plan_with(&format!(r#""fit": [{{"lv": {lv}}}]"#));
            assert_eq!(p.fit[0].lv, None, "{lv}");
        }
    }

    #[test]
    fn reformat_says_each_type_or_its_refusal() {
        let p = plan_with(
            r#""reformat": [{"mount": "/", "type": "ext4", "to": {"xfs": null, "btrfs": {"text": "no"}, "zfs": 5}}, {"to": ["xfs"]}]"#,
        );
        assert_eq!(
            format!("{:?}", p.reformat),
            r#"[Reformat { mount: "/", kind: "ext4", to: [("xfs", None), ("btrfs", Some("no")), ("zfs", Some("bko-holt refuses it"))] }, Reformat { mount: "", kind: "", to: [] }]"#
        );
    }

    #[test]
    fn assemble_names_its_programs() {
        let p = plan_with(
            r#""stages": [
                {"name": "assemble", "commands": [{"argv": ["/sbin/mdadm", "/dev/md0"]}, {"argv": [5, "not-this"]}, {"argv": []}, {}]},
                {"name": "format", "commands": [{"argv": ["mkfs.ext4"]}]},
                {"name": "assemble", "commands": [{"argv": ["pvcreate"]}, {"argv": ["/sbin/mdadm"]}]}]"#,
        );
        assert_eq!(p.assemble, ["mdadm", "pvcreate", "mdadm"]);
    }

    /// Not known what Go on opens isn't the same as nothing to open.
    #[test]
    fn a_plan_without_open_isnt_one_that_opens_nothing() {
        assert_eq!(plan_with(r#""ok": true"#).open, None);
        assert_eq!(plan_with(r#""open": null"#).open, None);
        assert_eq!(plan_with(r#""open": {}"#).open, None);
        assert_eq!(plan_with(r#""open": []"#).open, Some(vec![]));
        let odd = plan_with(r#""open": [5]"#).open;
        assert_eq!(odd, Some(vec![PlanCmd::default()]));
    }

    #[test]
    fn a_plan_finds_its_disks() {
        // autorewritten
        let p = plan_with(
            r#""candidates": [{"node": "vdb", "path": "first", "sizes": [{"source": "sda", "verdict": "same"}, {"source": "sdb", "verdict": "bigger"}]},
                              {"node": "vdc", "by_id": "wwn-1"}, {"node": "vdb", "path": "second"}],
            "disks": [{"source": {"name": "sda"}, "target": {"node": "vdc"}}, {"source": {"name": "sdb"}},
                      {"source": {"name": "sdb"}, "target": {"node": "vdb"}}, {"source": {"name": "sdc"}, "target": {"node": "gone"}}]"#,
        );
        let vdb = p.candidate("vdb").unwrap();
        assert_eq!(vdb.arg(), "first", "no stable link: its path");
        assert_eq!(p.candidate("vdc").unwrap().arg(), "wwn-1");
        assert!(p.candidate("sda").is_none());
        assert_eq!(vdb.size_for("sdb").unwrap().verdict, "bigger");
        assert!(vdb.size_for("sdc").is_none());

        assert_eq!(p.target_of("sda").unwrap().node, "vdc");
        for none in ["sdb", "sdc", "sdd"] {
            assert!(p.target_of(none).is_none(), "{none}");
        }
    }

    #[test]
    fn a_plan_finds_its_problems() {
        // autorewritten
        let p = plan_with(
            r#""problems": [{"code": "disk_not_in_backup", "text": "names none"}, {"code": "held", "disks": ["sdb"]},
                            {"code": "disk_not_in_backup", "text": "sdb's", "disks": ["sdb"]}, {"code": "in_use"}],
            "notes": [{"code": "snapshots_may_not_fit", "text": "3"}, {"code": "live_may_not_fit", "text": "1"},
                      {"code": "other", "text": "0"}, {"code": "live_may_not_fit", "text": "2"}]"#,
        );
        assert_eq!(p.not_in_backup().unwrap().text, "sdb's");
        assert!(plan_with(r#""ok": true"#).not_in_backup().is_none());
        // The live system's first, then its snapshots'.
        let room: Vec<_> = p.room_notes().map(|n| n.text.as_str()).collect();
        assert_eq!(room, ["1", "2", "3"]);
        let found: Vec<_> = p.problems_in(&["in_use", "held"]).collect();
        assert_eq!((found[0].code.as_str(), found.len()), ("held", 2));
    }

    // ---- Problems

    #[test]
    fn each_word_of_a_problem_is_its_own() {
        // autorewritten
        // Every text's value is its key.
        let texts = [
            "code",
            "text",
            "disk",
            "lv",
            "target",
            "name",
            "os",
            "dev",
            "mount",
            "type",
            "why",
            "way",
            "seed_of",
            "by",
            "left_out",
            "pool",
            "guid",
            "live_guid",
            "container",
            "container_at",
            "unread",
            "what",
            "boots",
            "again",
            "vg",
            "uuid",
            "says",
        ];
        let texts = texts.map(|k| format!(r#""{k}": "{k}""#)).join(", ");
        let p = problem_of(&format!(
            r#"{{{texts}, "disks": ["sda"], "images": [{{"name": "vg/a"}}], "accept": false, "undated": true, "loader": true,
                "unrecognised": true, "left_empty": true, "beside": true,
                "lvs": [{{"code": "only_copy", "lvs": [{{}}]}}], "partitions": ["md0p2 (ext4)"],
                "datasets": [{{"name": "tank/a"}}, {{"name": "tank/b", "hidden": true}}],
                "leave_out_vg": [{{"vgs": ["U1"], "groups": [{{"name": "vg0", "uuid": "U1", "on": ["sdb1"]}}], "volumes": ["vg0/a"], "mounts": ["/srv"], "missing": ["gone"]}},
                                 {{"vgs": [], "groups": [{{}}], "missing": ["gone"]}}, {{"vgs": ["U3"], "groups": [{{}}], "missing": []}}],
                "needed": [{{"name": "vg0", "uuid": "U2", "on": ["sda2"], "why": "/ is on it"}}], "missing": ["m"], "volumes": ["vg0/v"]}}"#
        ));
        let shown = format!("{p:?}");
        let (shown, lvs) = shown.split_once("lvs: [").unwrap();
        assert_eq!(
            shown,
            r#"Problem { code: "code", text: "text", disk: Some("disk"), lv: Some("lv"), target: Some("target"), name: Some("name"), disks: ["sda"], os: Some("os"), images: [Image { name: "vg/a", disks: ["sda"] }], dev: Some("dev"), accept: Some(false), mount: Some("mount"), fstype: Some("type"), why: Some("why"), way: Some("way"), seed_of: Some("seed_of"), by: Some("by"), left_out: Some("left_out"), pool: Some("pool"), guid: Some("guid"), live_guid: Some("live_guid"), container: Some("container"), container_at: Some("container_at"), unread: Some("unread"), undated: true, unrecognised: true, left_empty: true, "#
        );
        let tail = r#"], partitions: ["md0p2 (ext4)"], datasets: ["tank/a", "tank/b"], hides: true, beside: true, what: Some("what"), boots: Some("boots"), loader: true, again: Some("again"), vg: Some("vg"), uuid: Some("uuid"), says: Some("says"), leave_out_vg: [VgWay { vgs: ["U1"], groups: [Vg { name: "vg0", uuid: "U1", on: ["sdb1"], why: None }], mounts: ["/srv"], missing: ["gone"] }], vg_needed: [Vg { name: "vg0", uuid: "U2", on: ["sda2"], why: Some("/ is on it") }], missing: ["m"], volumes: ["vg0/v"] }"#;
        assert!(lvs.ends_with(tail), "{lvs}");
        assert_eq!(p.lvs[0].code, "only_copy");
        // One without a code is `other`, an LV's own too.
        assert_eq!(p.lvs[0].lvs[0].code, "other");

        let bare = problem_of(r#"{"undated": 1, "loader": "yes"}"#);
        assert_eq!(
            (bare.accept, bare.undated, bare.loader),
            (None, false, false)
        );
    }

    /// `raw_image_missing`, as bko-holt writes it for a raw volume and for a
    /// raw partition (holt-json.md, "Plan problems").
    #[test]
    fn a_missing_raw_image_names_its_volume() {
        // autorewritten
        for (more, lv, mount) in [
            ("", None, None),
            (r#", "lv": "pve/x", "mount": null"#, Some("pve/x"), None),
            (
                r#", "lv": "pve/x", "mount": "/data""#,
                Some("pve/x"),
                Some("/data"),
            ),
        ] {
            let x = problem_of(&format!(
                r#"{{"code": "raw_image_missing", "text": "x", "path": "/.bko-holt/raw/pve/x.img", "why": "missing"{more}}}"#
            ));
            assert_eq!((x.lv.as_deref(), x.mount.as_deref()), (lv, mount), "{more}");
        }
    }

    /// An image that names no disk is on any of the problem's.
    #[test]
    fn an_image_is_on_its_own_disks_or_on_all() {
        // autorewritten
        for (own, want) in [
            (r#", "disks": ["sdb"]"#, &["sdb"][..]),
            (r#", "disks": []"#, &["sda", "sdb"]),
            (r#", "disks": [5]"#, &["sda", "sdb"]),
            ("", &["sda", "sdb"]),
        ] {
            let p = problem_of(&format!(
                r#"{{"disks": ["sda", "sdb"], "images": [{{"name": "vg/a"{own}}}]}}"#
            ));
            assert_eq!(p.images[0].disks, want, "{own}");
        }
    }

    #[test]
    fn why_the_backup_lacks_the_files() {
        // autorewritten
        for (why, lack, empties) in [
            // From before bko-holt said why, whatever `way` says.
            ("", Lack::Unmounted, true),
            (r#""way": "mount it""#, Lack::Unmounted, true),
            (
                r#""why": "unmounted", "way": "mount it""#,
                Lack::Unmounted,
                true,
            ),
            // No `way`: mounted, it is in no backup either.
            (r#""why": "unmounted""#, Lack::UnmountedApart, true),
            (
                r#""why": "unmounted", "way": """#,
                Lack::UnmountedApart,
                true,
            ),
            (r#""why": "own_tree""#, Lack::OwnTree, true),
            (r#""why": "hidden""#, Lack::Hidden, false),
            (r#""why": "hidden_part""#, Lack::HiddenPart, false),
            (r#""why": "part""#, Lack::Part, false),
            // There, but nothing this knows: not the same as missing.
            (r#""why": "eaten""#, Lack::Unknown, false),
            (r#""why": null"#, Lack::Unknown, false),
            (r#""why": 5"#, Lack::Unknown, false),
        ] {
            let got = Lack::of(&problem_of(&format!("{{{why}}}")));
            assert_eq!((got, got.empties()), (lack, empties), "{why}");
        }
    }

    #[test]
    fn a_seed_may_have_several_btrfs_on_it() {
        // autorewritten
        for (seed_of, several) in [
            (None, false),
            (Some(""), false),
            (Some(" a "), false),
            (Some("a b"), true),
        ] {
            let p = Problem {
                seed_of: seed_of.map(str::to_string),
                ..Problem::default()
            };
            assert_eq!(p.seed_of_several(), several, "{seed_of:?}");
        }
    }

    /// They are bko-holt's words (holt-json.md, "Plan problems"): one misspelt
    /// or left out here would have no screen to settle it.
    #[test]
    fn each_code_has_its_screen() {
        // autorewritten
        assert_eq!(
            DISK_CODES.join(" "),
            "map_unknown_source no_such_disk not_mapped target_twice boot_disk running_root target_too_small \
             sector_size read_only in_use use_unknown held_unreleasable ours_busy fitted_other_pct erase_not_target \
             duplicate_vg pool_left_out wedge_clash fit_refused fit_over_pct data_wont_fit data_unknown live_wont_fit"
        );
        assert_eq!(ERASE_CODES, ["held", "not_blank", "erase_required"]);
        assert_eq!(
            BYSTANDER_CODES.join(" "),
            "bystander_touched target_bystander erase_bystander"
        );
        assert_eq!(
            ACCEPT_EMPTY_CODES.join(" "),
            "only_copy fs_unrecognised zfs_stale_pool zfs_not_imported boot_area_missing"
        );
        assert_eq!(
            KEY_CODES.join(" "),
            "key_needed kept_header_key_needed key_file_unrestorable"
        );
        assert_eq!(BOOT_AREA_MISSING, "boot_area_missing");
        assert_eq!(LUKS_UNREAD, "luks_unread");
        assert_eq!(NOT_IN_BACKUP, "disk_not_in_backup");
    }

    // ---- The size rule and its figures

    #[test]
    fn the_size_rule_is_the_screens() {
        // autorewritten
        use Fits::*;
        assert_eq!(fits(None), Same);
        let (yes, no) = (Some(true), Some(false));
        let much = |pct| MuchSmaller(Fit::Pct(pct));
        for (verdict, fit, change, data, want) in [
            ("same", None, None, None, Same),
            ("smaller", Some(5), Some(4.3), yes, LittleSmaller(5)),
            // 10 % is still the offer, and nothing over it.
            ("smaller", Some(10), Some(10.0), yes, LittleSmaller(10)),
            ("smaller", Some(11), Some(10.1), yes, much(11)),
            ("smaller", Some(39), Some(38.7), yes, much(39)),
            ("smaller", Some(99), Some(98.6), yes, much(99)),
            // By how much isn't said: not a little.
            ("smaller", Some(5), None, yes, much(5)),
            // No percentage and no fill: not taken.
            ("smaller", None, Some(99.4), yes, Refused),
            // The data doesn't fit, or there is no word on it: not taken.
            ("smaller", Some(5), Some(4.3), no, Refused),
            ("smaller", Some(39), Some(38.7), None, Refused),
            // Only free space is lost, whatever the data.
            ("smaller_slack", Some(1), Some(0.0), yes, LittleSmaller(1)),
            ("smaller_slack", Some(1), Some(50.0), no, LittleSmaller(1)),
            ("smaller_slack", None, Some(0.0), yes, Refused),
            ("beyond_limit", None, Some(60.2), yes, BeyondLimit),
            ("beyond_limit", None, Some(60.2), None, Refused),
            ("data_wont_fit", None, None, no, Refused),
            ("cant_resize", None, None, None, Refused),
            ("bigger", Some(5), Some(4.9), yes, LittleBigger(5)),
            ("bigger", Some(10), Some(10.0), None, LittleBigger(10)),
            ("bigger", Some(50), Some(50.0), yes, MuchBigger),
            ("bigger", Some(5), None, yes, MuchBigger),
            ("bigger", None, None, yes, MuchBigger),
            ("bigger", None, Some(4.9), yes, MuchBigger),
            // A verdict this doesn't know.
            ("smaller_by_magic", Some(1), Some(0.1), yes, Refused),
            ("", Some(1), Some(0.1), yes, Refused),
        ] {
            let s = size(verdict, fit, change, data);
            assert_eq!(fits(Some(&s)), want, "{s:?}");
        }

        // Past 99 %: fill's, the data deciding; a percentage goes before it.
        for (fit, data, want) in [
            (None, yes, MuchSmaller(Fit::Fill)),
            (None, no, Refused),
            (Some(99), yes, much(99)),
        ] {
            let past = Size {
                fill: true,
                ..size("smaller", fit, Some(99.4), data)
            };
            assert_eq!(fits(Some(&past)), want, "{past:?}");
        }
    }

    #[test]
    fn every_verdict_but_two_can_be_taken() {
        for verdict in VERDICTS {
            let s = size(verdict, Some(5), Some(4.3), Some(true));
            let never = ["data_wont_fit", "cant_resize"].contains(verdict);
            assert_eq!(fits(Some(&s)) == Fits::Refused, never, "{verdict}");
        }
    }

    /// A btrfs that may shrink though it may not fit: no word of room to spare.
    #[test]
    fn a_shrink_without_room_to_spare_isnt_called_roomy() {
        // autorewritten
        use crate::app::strings::{decide_sizes, shrink_text};
        for (needed_bytes, most_bytes, roomy) in [
            (Some(7), Some(7), true),
            (Some(8), Some(7), false),
            (None, Some(7), true),
            (Some(8), None, true),
        ] {
            let s = Size {
                needed_bytes,
                most_bytes,
                ..Size::default()
            };
            assert_eq!(s.is_roomy(), roomy, "{needed_bytes:?} {most_bytes:?}");
        }
        for roomy in [true, false] {
            for text in [
                shrink_text(true, "/", "9 GB", "8 GB", "9", Some("7 GB"), roomy),
                decide_sizes("/", "9", "9 GB", "8 GB", "7 GB", true, roomy),
            ] {
                let fits = text.contains("fits with room to spare, not counting any snapshots");
                let may_not = text.contains("may not fit.  The Review screen will tell");
                assert_eq!((fits, may_not), (roomy, !roomy), "{text}");
            }
        }
    }

    /// (testvm/test2/tests/test_rescue_drive.py holds its own copy of `gb` to
    /// these lines: each stays one line.)
    #[test]
    fn sizes_as_disks_are_sold() {
        // autorewritten
        assert_eq!(gb(500_107_862_016), "500 GB");
        assert_eq!(gb(1_000_204_886_016), "1.00 TB");
        assert_eq!(gb(41_700_000_000), "41.7 GB");
        assert_eq!(gb(12_884_901_888), "12.9 GB");
        assert_eq!(gb(691_236_864), "691 MB");
        // Where the unit or the decimals change.
        assert_eq!(gb(0), "0.00 MB");
        assert_eq!(gb(9_990_000), "9.99 MB");
        assert_eq!(gb(10_000_000), "10.0 MB");
        assert_eq!(gb(99_900_000), "99.9 MB");
        assert_eq!(gb(100_000_000), "100 MB");
        assert_eq!(gb(999_999_999), "1000 MB");
        assert_eq!(gb(1_000_000_000), "1.00 GB");
    }

    #[test]
    fn a_percentage_has_one_decimal() {
        assert_eq!(pct(4.3), "4.3");
        assert_eq!(pct(10.0), "10.0");
        assert_eq!(pct(38.68), "38.7");
    }

    // ---- The status document

    #[test]
    fn each_figure_of_a_status_is_its_own() {
        // autorewritten
        let st = status_with(
            r#""all_done": true, "next": "format",
            "stages": [{"name": "partition", "state": "done", "why": "w"}, {}],
            "marks": {"partitioned": ["vdb"], "snapshot": "latest"},
            "problems": [{"code": "p"}]"#,
        );
        assert!(st.all_done);
        assert_eq!(st.next.as_deref(), Some("format"));
        assert_eq!(
            format!("{:?}", st.stages),
            r#"[StageRow { name: "partition", state: "done", why: "w" }, StageRow { name: "", state: "", why: "" }]"#
        );
        assert_eq!(st.partitioned, ["vdb"]);
        assert_eq!(st.snapshot.as_deref(), Some("latest"));
        assert_eq!(st.problems[0].code, "p");

        for mark in ["restore_started", "restore_complete", "boot"] {
            for said in ["true", "false", "1"] {
                let st = status_with(&format!(r#""marks": {{"{mark}": {said}}}"#));
                assert_eq!(
                    [st.restore_started, st.restore_complete, st.booted],
                    ["restore_started", "restore_complete", "boot"]
                        .map(|m| m == mark && said == "true"),
                    "{mark}: {said}"
                );
            }
        }
    }

    #[test]
    fn status_says_what_is_open_and_which_stage_is_next() {
        // autorewritten
        // Fail closed: not said, or said oddly, is open.
        for (open, is_open, what) in [
            (
                r#""open": {"containers": [], "pools": [], "mounted": []}"#,
                false,
                Some(&[][..]),
            ),
            (
                r#""open": {"mounted": ["/m"], "pools": [], "containers": [{"node": "md1_crypt"}]}"#,
                true,
                Some(&[r#"containers {"node":"md1_crypt"}"#, r#"mounted "/m""#]),
            ),
            (
                r#""open": {"containers": [], "pools": ["tank"], "mounted": []}"#,
                true,
                Some(&[r#"pools "tank""#]),
            ),
            (r#""open": {"containers": []}"#, true, None),
            (
                r#""open": {"containers": [], "pools": [], "mounted": null}"#,
                true,
                None,
            ),
            (r#""open": null"#, true, None),
            (r#""stages": []"#, true, None),
        ] {
            let st = status_with(open);
            assert_eq!(st.open, is_open, "{open}");
            let got: Option<Vec<_>> = st
                .open_what
                .as_ref()
                .map(|all| all.iter().map(String::as_str).collect());
            assert_eq!(got.as_deref(), what, "{open}");
        }

        for (next, want) in [
            (r#""assemble""#, Some("assemble")),
            ("null", None),
            // A stage this doesn't know never reaches --only.
            (r#""--commit""#, None),
            // Nor open, which only Go on's stages run.
            (r#""open""#, None),
        ] {
            let st = status_with(&format!(r#""next": {next}"#));
            assert_eq!(st.next.as_deref(), want, "{next}");
        }
    }

    #[test]
    fn go_on_runs_the_stages_of_load_and_open() {
        let order = "partition assemble format mount restore boot snapshots close";
        assert_eq!(STAGES.join(" "), order);
        assert_eq!(GO_ON_STAGES.join(" "), format!("open {order}"));
    }

    #[test]
    fn only_a_plan_with_the_stage_runs_snapshots() {
        // A bko-holt without it refuses `--only snapshots`.
        let old = status_with(r#""stages": [{"name": "boot", "state": "done"}], "next": "restore""#);
        assert!(!old.ask_again && !old.only_snapshots() && old.plan_stages().all(|x| x != SNAPSHOTS));
        let new = status_with(r#""stages": [{"name": "snapshots", "state": "not_done"}], "resume": {"go_on": true, "stages": ["mount", "snapshots", "close"], "ask_again": true}"#);
        assert!(new.ask_again && new.only_snapshots() && new.plan_stages().eq(STAGES.iter().copied()));
        // A stage this doesn't know: no Go on, and nothing to ask again.
        let odd = status_with(r#""resume": {"go_on": true, "stages": ["mount", "x"], "ask_again": true}"#);
        assert!(!odd.go_on && !odd.ask_again);
    }

    /// After a reboot (J14, RT10o): Go on's stages begin with open.
    #[test]
    fn go_on_after_a_reboot_opens() {
        // autorewritten
        let go_on = |stages: &str| {
            status_with(&format!(
                r#""resume": {{"go_on": true, "why": ["busy", 5], "stages": {stages}}}"#
            ))
        };
        let st = go_on(r#"["open", "mount", "restore", "boot", "close"]"#);
        assert!(st.go_on && st.opens() && st.only_opens(), "{st:?}");
        assert_eq!(
            st.resume_stages,
            ["open", "mount", "restore", "boot", "close"]
        );
        assert_eq!(st.why_not, ["busy"]);
        for x in ["partition", "assemble", "format"] {
            let st = go_on(&format!(r#"["open", "{x}", "close"]"#));
            assert!(st.opens() && !st.only_opens(), "{x}");
        }
        let st = go_on(r#"["mount", "open"]"#);
        assert!(!st.opens() && !st.only_opens(), "open isn't its first");

        // A stage this doesn't run: no Go on, and why, after bko-holt's own.
        let st = go_on(r#"["open", "unlock", "polish"]"#);
        assert!(!st.go_on && st.resume_stages.is_empty(), "{st:?}");
        assert_eq!(
            st.why_not,
            [
                "busy",
                "bko-holt's Go on runs a stage this bko-rescue doesn't know (unlock)"
            ]
        );

        // From a bko-holt before RT10o: no stages, next's way.
        let st = status_with(r#""next": "mount", "resume": {"go_on": true, "why": []}"#);
        assert!(st.go_on && !st.opens() && !st.only_opens() && st.resume_stages.is_empty());
        // Fail closed: only on bko-holt's word.
        assert!(!status_with(r#""next": "mount""#).go_on);
        assert!(!status_with(r#""resume": {"go_on": 1}"#).go_on);
    }

    #[test]
    fn go_on_makes_anew_what_its_first_stage_makes() {
        // autorewritten
        for (stages, next, anew) in [
            (&[][..], None, false),
            (&[], Some("partition"), true),
            (&[], Some("assemble"), true),
            (&[], Some("format"), true),
            (&[], Some("mount"), false),
            (&["format", "mount"], Some("mount"), true),
            // Go on's stages go before next, and only their first counts.
            (&["open", "format"], Some("format"), false),
        ] {
            let st = Status {
                resume_stages: stages.iter().map(|x| x.to_string()).collect(),
                next: next.map(str::to_string),
                ..Status::default()
            };
            assert_eq!(st.makes_anew(), anew, "{stages:?} {next:?}");
        }
    }

    /// A target that is ours, not the source's own disk and unrecorded is work
    /// found, on a table that is the layout's.
    #[test]
    fn an_earlier_restore_is_found() {
        // autorewritten
        let on = |targets: &str| {
            status_with(&format!(
                r#""stages": [{{"name": "partition", "state": "done"}}], "targets": [{targets}]"#
            ))
        };
        let earlier = r#"{"node": "vdb", "ours": true, "same_identity": false, "recorded": false, "resumable": true}"#;
        let mut st = on(earlier);
        assert!(st.found_earlier() && st.work_found());
        assert_eq!(st.earlier, ["vdb"]);
        assert_eq!(st.ours, ["vdb"]);
        assert!(st.recorded.is_empty());
        st.stages[0].state = "not_done".into();
        assert!(!st.found_earlier() && !st.work_found());

        // Not the source's own disk (J19), nor one bko-holt can't tell from it
        // (no serial or WWID to compare: `resumable` false), nor one that it
        // leaves any of these unsaid of.
        for (said, instead) in [
            (r#""ours": true"#, r#""ours": false"#),
            (r#""same_identity": false"#, r#""same_identity": true"#),
            (r#""recorded": false"#, r#""recorded": true"#),
            (r#""resumable": true"#, r#""resumable": false"#),
        ] {
            for other in [instead, r#""unsaid": 0"#] {
                let target = earlier.replace(said, other);
                let st = on(&target);
                assert!(st.earlier.is_empty() && !st.found_earlier(), "{target}");
                assert_eq!(st.work_found(), other == r#""recorded": true"#, "{target}");
            }
        }

        let st = on(r#"{"recorded": true}, {"node": "vdc", "recorded": true}, {"node": "vdd"}"#);
        assert_eq!(st.recorded, ["vdc"]);
        assert!(st.ours.is_empty());
    }

    #[test]
    fn what_this_session_did_is_work_found() {
        assert!(!Status::default().work_found());
        for marks in [
            r#"{"partitioned": ["vdb"]}"#,
            r#"{"restore_started": true}"#,
        ] {
            let st = status_with(&format!(r#""marks": {marks}"#));
            assert!(st.work_found() && !st.found_earlier(), "{marks}");
        }
    }

    /// Fail closed: any other word than `done` isn't.
    #[test]
    fn only_done_is_done() {
        let st = status_with(
            r#""stages": [{"name": "mount", "state": "Done"}, {"name": "boot", "state": "not_done"}, {"name": "boot", "state": "done"}, {"name": "close"}]"#,
        );
        assert!(st.done("boot"));
        assert!(!st.done("mount") && !st.done("close") && !st.done("format"));
    }
}
