//! `source open`: the internal disks opened layer by layer, read-only, and
//! the installed system mounted under the altroot (stick-stacks.md section
//! 1, as S1's scripts in testvm/realworld/stacks-spike/ did it on the
//! guests).  Every step is recorded in the state file before it is taken;
//! on any refusal `super::open` closes what was opened, last first.

use super::close::{self, is_mounted};
use super::halves::{self, Disk};
use super::host::{Host, Out};
use super::parse::{self, Dev, norm_uuid};
use super::state::{State, Step};
use crate::json::{Obj, Value};
use crate::parttable::{TRIGGER, Unshown};
use crate::sys::{dm_escaped, safe_dev_name, safe_luks_name};
use crate::zfs_text;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

#[path = "deepin.rs"]
mod deepin;
#[path = "extra.rs"]
mod extra;
#[cfg(test)]
pub(super) use extra::{MASK_RE, SHARED_NAME_RE, esp_masks, shared_lib_names};

/// An md array being put together: its UUID, its members with their event
/// counts, and the first member's `mdadm --examine --export`.
type MdGroup = (String, Vec<(String, u64)>, BTreeMap<String, String>);

/// The pools whose bootfs can't be read, each with why.
type Unread = Vec<(String, String)>;

/// The way out of two LVs of one volume group that hold the same: no disk to
/// disconnect, and `source open` activates both but for LVM's own mark.
const LV_ADVICE: &str = "in the installed system, remove the snapshot or copy if it isn't needed (lvremove VG/LV), or mark it as one LVM doesn't activate (lvchange --setactivationskip y VG/LV: it is then listed as not backed up), and try again";

/// How two devices that hold the same thing stand to each other.
enum Pair {
    /// Two LVs of the opened volume group VG.
    Lvs(String),
    /// Both on DISK.
    OneDisk(String),
    /// On two disks whose WWNs differ.
    TwoDisks,
    /// On two disks with one WWN: a copy, or one disk by two paths, which
    /// nothing here tells apart for sure (docs/design/stick-stacks.md).
    OneWwn(String, String),
    /// On two disks that may be one array's.
    Halves(halves::Words),
    Unknown,
}

/// The guard's refusals: a disk that is offline or fails takes no command.
const LEAVE_IT_OUT: &str =
    "; if that disk doesn't answer (dmesg says), leave it out: give --disk for the others only";

/// Whether D is an md array.
fn is_array(d: &Dev) -> bool {
    d.kname.starts_with("md") && !matches!(d.ty.as_str(), "disk" | "part")
}

/// The disk NAME, whose partitions the kernel doesn't show: WHAT is wrong, the
/// WAY out, and how `unmounted` lists it.
struct Hidden {
    name: String,
    /// An md array, assembled by this open.
    array: bool,
    fstype: &'static str,
    what: String,
    way: String,
}

/// What `source open` was asked.
#[derive(Debug, Clone, Default)]
pub struct Opts {
    /// The internal disks as given: kernel names, /dev paths, /dev/disk/by-*
    /// links or serials.
    pub disks: Vec<String>,
    /// --key-file NAME=FILE, in order.
    pub keys: Vec<(String, String)>,
    pub altroot: String,
    pub allow_uncovered: bool,
    pub state_path: String,
    /// Our own mount points (btrfs top levels, the probe), under /run.
    pub work: String,
}

/// Why open stopped: a code (holt-json.md, "bko-holt-source"), its line,
/// and the device or volume it names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refusal {
    pub code: &'static str,
    pub text: String,
    pub dev: Option<String>,
}

pub type R<T> = Result<T, Refusal>;

fn refuse<T>(code: &'static str, text: impl Into<String>) -> R<T> {
    Err(Refusal {
        code,
        text: text.into(),
        dev: None,
    })
}

fn refuse_dev<T>(code: &'static str, dev: &str, text: impl Into<String>) -> R<T> {
    Err(Refusal {
        code,
        text: text.into(),
        dev: Some(dev.to_string()),
    })
}

/// Why fstab's mount point AT isn't one to mount on (`safe_target`).
fn no_mount_point(at: &str) -> String {
    if at.contains(char::REPLACEMENT_CHARACTER) {
        return format!("fstab: {at}: a mount point whose name isn't UTF-8 isn't handled yet");
    }
    format!("fstab: {at} isn't a directory in the installed system (or goes through a link)")
}

/// The filesystem types a root is looked for on, besides btrfs and ZFS.
const ROOT_TYPES: &[&str] = &["ext2", "ext3", "ext4", "xfs"];

/// The filesystem types mounted from a device: those S1 proved write
/// nothing with `parse::clean_options` (ext `noload`, XFS `norecovery`,
/// btrfs `rescue=nologreplay`, vfat `ro`).  Any other (bcachefs's `ro`
/// still replays its journal, f2fs's rolls forward) stops the run, or with
/// --allow-uncovered is listed in `unmounted`.
const MOUNTABLE: &[&str] = &["ext2", "ext3", "ext4", "xfs", "btrfs", "vfat"];

/// Types that are a layer's member, not a filesystem: covered by opening
/// the layer.
const CONTAINERS: &[&str] = &[
    "linux_raid_member",
    "crypto_LUKS",
    "LVM2_member",
    "zfs_member",
];

/// fstab types never mounted from a device here.
const NOT_MOUNTED: &[&str] = &[
    "swap",
    "tmpfs",
    "proc",
    "sysfs",
    "devpts",
    "devtmpfs",
    "none",
    "squashfs",
    "efivarfs",
    "debugfs",
    "securityfs",
    "cgroup",
    "cgroup2",
    "mqueue",
    "hugetlbfs",
    "nfs",
    "nfs4",
    "cifs",
    "smb3",
    "sshfs",
    "fuse",
    "overlay",
    "ramfs",
    "binfmt_misc",
    "tracefs",
    "configfs",
    "pstore",
];

/// fstab types of a share whose name may look like a file's path (9p's and
/// virtiofs's tags, `GlusterFS`'s volume file).
const SHARES: &[&str] = &["9p", "virtiofs", "glusterfs"];

/// One of `mount_rest`'s mounts: a dataset (its name and mount point
/// under the altroot) or an fstab line.
enum Item {
    Dataset(String, String),
    Line(crate::mounts::FstabEntry),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RootAt {
    Dev {
        dev: String,
        fstype: String,
    },
    Btrfs {
        dev: String,
        uuid: String,
        id: u64,
        path: String,
    },
    Zfs {
        dataset: String,
        legacy: bool,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Root {
    pub at: RootAt,
    /// `ABRoot`'s present root's label (`vos-a` or `vos-b`).
    pub abroot: Option<String>,
    /// deepin's Roota (`deepin`).
    pub deepin: bool,
}

#[derive(Debug, Clone)]
struct BtrfsFs {
    uuid: String,
    members: Vec<String>,
    /// The seed devices it is built on, each of a btrfs of its own.
    seeds: Vec<String>,
    top: Option<String>,
    subvols: Vec<parse::Subvol>,
}

type Row = BTreeMap<String, String>;

/// A volume group LVM passes over (`lvm_passed_over`), or a PV it doesn't
/// list (no `vg` or `id` then).
#[derive(Debug, Clone, Default)]
struct Passed {
    pvs: Vec<String>,
    /// Other devices holding one of `pvs` too.
    twins: Vec<Twin>,
    vg: String,
    id: String,
    /// What its PVs are, for people.
    what: String,
    next: Next,
    /// The system ID it isn't opened for.
    sysid: String,
    /// How many visible LVs it has.
    count: Option<usize>,
    /// Those the installed system may mount, when all of them are known.
    lvs: Option<Vec<String>>,
}

/// A device that holds the PV of another, and HOW (`Opener::copy_words`).
#[derive(Debug, Clone)]
struct Twin {
    of: String,
    dev: String,
    how: String,
}

impl Passed {
    /// Every device of it.
    fn devs(&self) -> impl Iterator<Item = &String> {
        self.pvs.iter().chain(self.twins.iter().map(|t| &t.dev))
    }

    /// "DEV is a PV of ...", for people.
    fn says(&self) -> String {
        let each: Vec<String> = self
            .pvs
            .iter()
            .map(|p| {
                self.twins
                    .iter()
                    .filter(|t| t.of == *p)
                    .fold(p.clone(), |s, t| format!("{s} (and {}, {})", t.dev, t.how))
            })
            .collect();
        match self.what.strip_prefix("a PV") {
            Some(rest) if each.len() > 1 => format!("{} are PVs{rest}", each.join(", ")),
            _ => format!("{} is {}", each.join(", "), self.what),
        }
    }
}

/// What to do about a VG LVM passes over.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum Next {
    #[default]
    Disconnect,
    /// Another host's, by its system ID.
    Foreign,
    /// The installed system's own, by its system ID.
    Own,
    Exported,
}

#[derive(Debug, Clone)]
struct MdOpen {
    dev: String,
    uuid: String,
}

#[derive(Debug, Clone)]
struct LuksOpen {
    dev: String,
    name: String,
    uuid: String,
    /// `luks-UUID`: its name when the installed system's isn't known.
    own: String,
}

/// What the installed system's files say of its LUKS volumes' names.
struct Said {
    /// The open volumes `/` is on, each with its device.
    roots: Vec<(LuksOpen, Dev)>,
    fstab: Vec<crate::mounts::FstabEntry>,
    /// fstab's device for `/`, if that is a mapping, no LV that is here, and
    /// `/` is on one of ROOTS itself.
    slash: Option<String>,
    /// crypttab's lines, and its name for each volume here, by UUID: the
    /// last line's.
    crypttab: Vec<crate::mounts::CrypttabEntry>,
    mapped: BTreeMap<String, String>,
    /// The files with kernel command lines, comments and all, but Limine's.
    files: Vec<String>,
    /// The command lines, without the comments: the configuration's, those of
    /// GRUB's and systemd-boot's entries, and of Limine's.
    conf: Vec<String>,
    entries: Vec<String>,
    limine: Vec<String>,
    /// /etc/default/limine, of which limine.conf is made.  CONF has it too,
    /// without the names in it that are in doubt.
    default: Option<String>,
}

impl Said {
    /// Whether fstab uses the mapping NAME.
    fn uses(&self, name: &str) -> bool {
        self.fstab.iter().any(|e| e.spec == Opener::node(name))
    }

    /// Whether fstab has it on a line that the system waits for.
    fn waits(&self, name: &str) -> bool {
        let auto = |o: &str| !o.split(',').any(|o| matches!(o, "nofail" | "noauto"));
        let node = Opener::node(name);
        let mut lines = self.fstab.iter().filter(|e| e.spec == node);
        lines.any(|e| auto(&e.options))
    }

    /// Whether fstab mounts it elsewhere, and as another filesystem than `/`'s:
    /// only two that are btrfs may be the same.
    fn other_fs(&self, name: &str) -> bool {
        let node = Opener::node(name);
        let slash = self.fstab.iter().find(|e| e.file == "/");
        let btrfs = slash.is_none_or(|s| matches!(s.vfstype.as_str(), "btrfs" | "auto"));
        let mut lines = self
            .fstab
            .iter()
            .filter(|e| e.spec == node && e.file != "/");
        lines.any(|e| e.vfstype != "auto" && (e.vfstype != "btrfs" || !btrfs))
    }

    /// Whether fstab has it for `/`.
    fn is_slash(&self, name: &str) -> bool {
        self.slash.as_ref() == Some(&Opener::node(name))
    }

    /// Whether `/` is on the LUKS volume UUID.
    fn on_root(&self, uuid: &str) -> bool {
        self.roots.iter().any(|(l, _)| l.uuid == uuid)
    }

    /// Whether crypttab has NAME for another LUKS volume here than UUID.
    fn maps_other(&self, name: &str, uuid: &str) -> bool {
        self.mapped.iter().any(|(u, n)| u != uuid && n == name)
    }

    /// The first name that a file gives the LUKS volume UUID, be it in a
    /// comment.
    fn first(&self, uuid: &str) -> Option<String> {
        let name = |t: &String| parse::cmdline_luks_name(t, uuid);
        let mut names = self.files.iter().filter_map(name);
        names.find(|n| Opener::usable(n))
    }

    /// What the LUKS volume UUID is called: crypttab's name, else the first
    /// that a file gives it.
    fn called(&self, uuid: &str) -> Option<String> {
        self.mapped.get(uuid).cloned().or_else(|| self.first(uuid))
    }

    /// Whether the configuration has the system's kernel command line.
    fn configured(&self) -> bool {
        self.conf.iter().any(|t| Opener::boot_line(t))
    }
}

pub struct Opener<'a> {
    h: &'a dyn Host,
    o: &'a Opts,
    pub state: State,
    /// The internal disks' kernel names.
    pub disks: Vec<String>,
    pub disk_info: Vec<Value>,
    devs: Vec<Dev>,
    done: Vec<String>,
    /// The whole disks that an md superblock marks (`whole_disks`).
    marked: Vec<Disk>,
    md_open: Vec<MdOpen>,
    luks_open: Vec<LuksOpen>,
    pools: Vec<String>,
    btrfs: Vec<BtrfsFs>,
    passed: Vec<Passed>,
    /// Disks whose partitions the kernel doesn't show (`check_table`): the
    /// disk, what is wrong, and what can be done.
    unshown: Vec<Hidden>,
    /// The root mounted at the altroot.
    mounted: Option<Root>,
    names_md: BTreeMap<String, String>,
    names_luks: BTreeMap<String, String>,
    /// What the LUKS volumes are called at first sight, by UUID, by what was
    /// read on the first pass (`mixed`).
    names_seen: Option<BTreeMap<String, String>>,
    last_key: Option<usize>,
    pub opened: Vec<Value>,
    pub degraded: Vec<Value>,
    pub unmounted: Vec<Value>,
    pub notes: Vec<String>,
    pub mounts: Vec<Value>,
    /// D9's mounts: what the installed system never mounts but boots
    /// from, mounted in the tree too (`extra`).
    pub extra: Vec<Value>,
    pub root: Option<Value>,
    /// Whether this open made the state file (else it closes nothing).
    pub created: bool,
}

impl<'a> Opener<'a> {
    pub fn new(h: &'a dyn Host, o: &'a Opts) -> Self {
        Self {
            h,
            o,
            state: State {
                path: o.state_path.clone(),
                altroot: o.altroot.clone(),
                etc_upper: None,
                tree_esps: Vec::new(),
                tree_bes: Vec::new(),
                view: Vec::new(),
                steps: Vec::new(),
            },
            disks: Vec::new(),
            disk_info: Vec::new(),
            devs: Vec::new(),
            done: Vec::new(),
            marked: Vec::new(),
            md_open: Vec::new(),
            luks_open: Vec::new(),
            pools: Vec::new(),
            btrfs: Vec::new(),
            passed: Vec::new(),
            unshown: Vec::new(),
            mounted: None,
            names_md: BTreeMap::new(),
            names_luks: BTreeMap::new(),
            names_seen: None,
            last_key: None,
            opened: Vec::new(),
            degraded: Vec::new(),
            unmounted: Vec::new(),
            notes: Vec::new(),
            mounts: Vec::new(),
            extra: Vec::new(),
            root: None,
            created: false,
        }
    }

    fn note(&mut self, s: impl Into<String>) {
        let s = s.into();
        self.h.log(&format!("note: {s}"));
        self.notes.push(s);
    }

    /// The whole open.
    ///
    /// # Errors
    ///
    /// The refusal that stopped it; the caller closes what `state` holds.
    pub fn run(&mut self) -> R<()> {
        self.run_steps()
            .map_err(|e| self.missing_unshown(self.missing_passed(e)))
    }

    fn run_steps(&mut self) -> R<()> {
        self.check_keys()?;
        self.start()?;
        self.created = true;
        self.guard()?;
        let before = self.notes.len();
        self.open_layers()?;
        let mut root = self.find_root()?;
        self.mount_root(&root)?;
        if self.read_names()? {
            // The first pass's notes name its own names (/dev/md/0 for the
            // installed /dev/md0); the second pass makes them again.
            self.notes.truncate(before);
            self.note("names differ from the installed system's: closing and opening again under its names");
            self.reopen()?;
            root = self.find_root()?;
            self.mount_root(&root)?;
            if self.read_names()? {
                return refuse(
                    "names_differ",
                    "after opening again under the installed system's names, they still differ",
                );
            }
        }
        self.mount_rest(&root)?;
        self.extra_filesystems(&root)?;
        self.subvolumes_and_tops()?;
        self.judge_passed(&self.fstab_text(&root))?;
        self.coverage()?;
        self.final_checks()
    }

    // ---- steps -------------------------------------------------------------

    fn save(&self) -> R<()> {
        self.state.save(self.h, false).map_err(|e| Refusal {
            code: "state_unwritable",
            text: format!("the state file can't be written: {e}"),
            dev: None,
        })
    }

    fn record(&mut self, s: Step) -> R<()> {
        self.state.steps.push(s);
        self.save()
    }

    fn unrecord(&mut self, s: &Step) {
        if let Some(i) = self.state.steps.iter().rposition(|x| x == s) {
            self.state.steps.remove(i);
        }
        let _ = self.state.save(self.h, false);
    }

    /// STEP recorded, then ARGV run; when it fails, whatever it left is
    /// undone (`undo_failed`), and its output given back.  A name that is
    /// in use here already is the rescue system's own, never to be undone:
    /// a mapping of that name isn't made, and an array's step goes by its
    /// members only.
    fn act(&mut self, step: Step, argv: &[&str]) -> R<Result<Out, Out>> {
        let step = match step {
            Step::Dm { name } if close::name_there(self.h, &name) => {
                return Ok(Err(Out::fail(1, &close::name_taken(&name))));
            }
            Step::Md { dev, members } if self.h.lexists(&dev) => Step::Md {
                dev: String::new(),
                members,
            },
            s => s,
        };
        self.record(step.clone())?;
        let out = self.h.run(argv);
        if out.ok() {
            return Ok(Ok(out));
        }
        self.undo_failed(&step);
        Ok(Err(out))
    }

    /// What STEP's failed command left, undone, and the record dropped.
    /// When that can't be undone the record stays: the close tries it
    /// again, and keeps the disks read-only until it's gone.
    fn undo_failed(&mut self, step: &Step) {
        match close::undo(self.h, step) {
            // (A guard or a scan that failed left nothing to undo.)
            Err(e) if !matches!(step, Step::SetRo { .. } | Step::BtrfsScan) => self.note(format!(
                "a failed step left something open, to be closed with the rest: {e}"
            )),
            _ => self.unrecord(step),
        }
    }

    fn cmd(&self, argv: &[&str]) -> Out {
        self.h.run(argv)
    }

    /// ARGV's output; a refusal CODE naming it when it fails.
    fn must(&self, code: &'static str, argv: &[&str]) -> R<String> {
        let o = self.h.run(argv);
        if o.ok() {
            Ok(o.stdout)
        } else {
            refuse(
                code,
                format!("{} failed: {}", super::shell_words(argv), o.why()),
            )
        }
    }

    fn settle(&self) {
        let _ = self.h.run(&["udevadm", "settle", "--timeout=60"]);
    }

    fn lsblk_argv(paths: &[String]) -> Vec<String> {
        let mut v: Vec<String> = ["lsblk", "-J", "-p", "-o", parse::LSBLK_COLUMNS]
            .iter()
            .map(ToString::to_string)
            .collect();
        v.extend(paths.iter().cloned());
        v
    }

    fn lsblk(&self, paths: &[String]) -> R<Vec<Dev>> {
        let argv = Self::lsblk_argv(paths);
        let a: Vec<&str> = argv.iter().map(String::as_str).collect();
        let out = self.must("command_failed", &a)?;
        parse::lsblk(&out).ok_or_else(|| Refusal {
            code: "command_failed",
            text: "lsblk's JSON can't be read".into(),
            dev: None,
        })
    }

    fn refresh(&mut self) -> R<()> {
        self.settle();
        let paths: Vec<String> = self.disks.iter().map(|k| format!("/dev/{k}")).collect();
        self.devs = self.lsblk(&paths)?;
        Ok(())
    }

    fn dev(&self, name: &str) -> Option<&Dev> {
        self.devs.iter().find(|d| d.name == name)
    }

    // ---- keys --------------------------------------------------------------

    fn check_keys(&self) -> R<()> {
        for (name, file) in &self.o.keys {
            if let Some(why) = self.h.key_problem(file) {
                return refuse(
                    "key_file_unsafe",
                    format!("--key-file {name}=...: {file} {why}"),
                );
            }
        }
        Ok(())
    }

    /// The key files to try, in order: those whose NAME is one of NAMES,
    /// then the last one that opened something, then the rest (so one
    /// passphrase everywhere needs one file).
    fn key_order(&self, names: &[String]) -> Vec<usize> {
        let mut v: Vec<usize> = Vec::new();
        for (i, (n, _)) in self.o.keys.iter().enumerate() {
            if names.iter().any(|x| x.eq_ignore_ascii_case(n)) {
                v.push(i);
            }
        }
        if let Some(l) = self.last_key {
            if !v.contains(&l) {
                v.push(l);
            }
        }
        for i in 0..self.o.keys.len() {
            if !v.contains(&i) {
                v.push(i);
            }
        }
        v
    }

    // ---- the disks ---------------------------------------------------------

    fn subtree<'d>(devs: &'d [Dev], name: &str) -> Vec<&'d Dev> {
        let mut out: Vec<&Dev> = Vec::new();
        let mut todo = vec![name.to_string()];
        while let Some(n) = todo.pop() {
            if out.iter().any(|d| d.name == n) {
                continue;
            }
            if let Some(d) = devs.iter().find(|d| d.name == n) {
                todo.extend(d.children.iter().cloned());
                out.push(d);
            }
        }
        out
    }

    fn serials(&self, d: &Dev) -> Vec<String> {
        let mut v = vec![d.serial.clone()];
        for p in [
            format!("/sys/block/{}/serial", d.kname),
            format!("/sys/block/{}/device/serial", d.kname),
        ] {
            if let Some(s) = self.h.read(&p) {
                v.push(s.trim().to_string());
            }
        }
        v.retain(|s| !s.is_empty());
        v
    }

    fn resolve_disk(&self, all: &[Dev], spec: &str) -> R<String> {
        let real = if spec.starts_with('/') {
            self.h.realpath(spec)
        } else {
            None
        };
        let hit = |d: &&Dev| {
            d.kname == spec
                || d.name == spec
                || real
                    .as_deref()
                    .is_some_and(|r| r == d.name || r == format!("/dev/{}", d.kname))
        };
        if let Some(d) = all.iter().find(hit) {
            if d.ty != "disk" {
                return refuse_dev(
                    "not_a_disk",
                    &d.name,
                    format!("{spec} is {} ({}), not a whole disk", d.name, d.ty),
                );
            }
            return Ok(d.kname.clone());
        }
        let by_serial: Vec<&Dev> = all
            .iter()
            .filter(|d| d.ty == "disk" && self.serials(d).iter().any(|s| s == spec))
            .collect();
        match by_serial.as_slice() {
            [d] => Ok(d.kname.clone()),
            [] => refuse(
                "no_such_disk",
                format!(
                    "no disk here is {spec} (a kernel name, /dev path, /dev/disk/by-* link or serial)"
                ),
            ),
            _ => refuse(
                "no_such_disk",
                format!("serial {spec} is two disks' here: give their kernel names"),
            ),
        }
    }

    /// The disks resolved and checked (never the stick's, nothing of them
    /// open or mounted), the state file made.
    fn start(&mut self) -> R<()> {
        if self.o.disks.is_empty() {
            return refuse("no_such_disk", "no internal disk given (--disk)");
        }
        let all = self.lsblk(&[])?;
        for spec in &self.o.disks {
            let k = self.resolve_disk(&all, spec)?;
            if !self.disks.contains(&k) {
                self.disks.push(k);
            }
        }
        for k in &self.disks.clone() {
            let name = format!("/dev/{k}");
            let tree = Self::subtree(&all, &name);
            if let Some(d) = tree.iter().find(|d| d.label == "BACKOTTER") {
                return refuse_dev(
                    "is_stick",
                    &name,
                    format!(
                        "{name} holds {} (label BACKOTTER): it is the rescue stick, never an internal disk",
                        d.name
                    ),
                );
            }
            if let Some(d) = tree.iter().find(|d| !d.mountpoints.is_empty()) {
                return refuse_dev(
                    "in_use",
                    &name,
                    format!(
                        "{} is in use here ({}): {name} isn't an internal disk of an offline machine (the stick's own?)",
                        d.name,
                        d.mountpoints.join(", ")
                    ),
                );
            }
            // By multipathd, not a source left open.  Its udev rules hide
            // what a path holds, and drop its partitions, until the table is
            // read again and udev told.
            let map = tree.iter().find(|d| d.ty == "mpath");
            if map.is_some() || tree.first().is_some_and(|d| d.fstype == "mpath_member") {
                let wwn = tree.first().and_then(|d| self.wwn(d));
                let paths: Vec<&str> = all
                    .iter()
                    .filter(|d| match map {
                        Some(m) => d.children.contains(&m.name),
                        None => {
                            d.name == name
                                || d.ty == "disk"
                                    && d.fstype == "mpath_member"
                                    && wwn.is_some()
                                    && self.wwn(d) == wwn
                        }
                    })
                    .map(|d| d.name.as_str())
                    .collect();
                let held = match map.map(|m| m.name.strip_prefix("/dev/mapper/").unwrap_or(&m.name))
                {
                    Some(map) => format!(
                        "{name} is held by the multipath map {map}, which multipathd made: a disk isn't opened through its map; stop multipathd (systemctl stop multipathd, and multipathd.socket where there is one), remove the map (multipath -f {map}), then"
                    ),
                    None => format!(
                        "{name} is still marked as a multipath map's path (mpath_member), which hides what is on it;"
                    ),
                };
                return refuse_dev(
                    "in_use",
                    &name,
                    format!(
                        "{held} make its paths plain disks again ({}; then {TRIGGER}), and try again",
                        paths
                            .iter()
                            .map(|p| format!("blockdev --rereadpt {p}"))
                            .collect::<Vec<_>>()
                            .join("; ")
                    ),
                );
            }
            if let Some(d) = tree.iter().find(|d| d.ty != "disk" && d.ty != "part") {
                return refuse_dev(
                    "in_use",
                    &name,
                    format!(
                        "{} ({}) is open on {name} already: close it first (bko-holt source close, or by hand)",
                        d.name, d.ty
                    ),
                );
            }
            let Some(d) = tree.first() else {
                return refuse_dev(
                    "no_such_disk",
                    &name,
                    format!("{name} isn't in lsblk's list"),
                );
            };
            self.check_table(d, &all)?;
            self.disk_info.push(
                Obj::new()
                    .set("name", k.as_str())
                    .set("dev", name.as_str())
                    .set("serial", self.serials(d).first().cloned())
                    .build(),
            );
        }
        self.left_out_twins(&all);
        for dir in [&self.o.work, &self.o.altroot] {
            self.h.mkdir(dir).map_err(|e| Refusal {
                code: "state_unwritable",
                text: format!("can't make {e}"),
                dev: None,
            })?;
        }
        if !self.h.is_real_dir(&self.o.altroot) {
            return refuse(
                "altroot_unsafe",
                format!("{} isn't a directory", self.o.altroot),
            );
        }
        // The tree's mounts are looked for by the altroot's name, and the
        // kernel lists them by its real path.
        if let Some(real) = self
            .h
            .realpath(&self.o.altroot)
            .filter(|r| *r != self.o.altroot)
        {
            return refuse(
                "altroot_unsafe",
                format!("{} is really {real}: give --altroot {real}", self.o.altroot),
            );
        }
        if is_mounted(self.h, &self.o.altroot) {
            return refuse(
                "altroot_unsafe",
                format!("{} is a mount point already", self.o.altroot),
            );
        }
        self.state.save(self.h, true).map_err(|e| Refusal {
            code: "already_open",
            text: format!("{e}: a source is open already (bko-holt source close), or its state file is left over"),
            dev: None,
        })
    }

    /// `blockdev --setro` on each disk, before anything reads it with a
    /// tool that might write (S1: libcryptsetup writes a repaired LUKS2
    /// header back even on `open --readonly`).
    fn guard(&mut self) -> R<()> {
        self.refresh()?;
        for k in self.disks.clone() {
            let dev = format!("/dev/{k}");
            if self.dev(&dev).is_some_and(|d| d.ro) {
                self.note(format!("{dev} was read-only already: left so"));
                continue;
            }
            if let Err(o) = self.act(
                Step::SetRo { dev: dev.clone() },
                &["blockdev", "--setro", &dev],
            )? {
                return refuse_dev(
                    "guard_failed",
                    &dev,
                    format!("blockdev --setro {dev}: {}{LEAVE_IT_OUT}", o.why()),
                );
            }
            let ro = self.cmd(&["blockdev", "--getro", &dev]);
            if ro.stdout.trim() != "1" {
                return refuse_dev(
                    "guard_failed",
                    &dev,
                    format!("{dev} isn't read-only after blockdev --setro{LEAVE_IT_OUT}"),
                );
            }
            self.opened.push(
                Obj::new()
                    .set("kind", "set_ro")
                    .set("dev", dev.as_str())
                    .build(),
            );
        }
        Ok(())
    }

    /// The whole disk D's size in bytes, as the kernel has it.
    fn disk_size(&self, d: &Dev) -> Option<u64> {
        let sectors = self.h.read(&format!("/sys/block/{}/size", d.kname))?;
        sectors.trim().parse::<u64>().ok()?.checked_mul(512)
    }

    /// The whole disk D's sector size, as the kernel has it.
    fn sector_size(&self, d: &Dev) -> u64 {
        self.h
            .read(&format!("/sys/block/{}/queue/logical_block_size", d.kname))
            .and_then(|t| t.trim().parse().ok())
            .unwrap_or(512)
    }

    /// Why the kernel shows no partition of the whole disk D, which has a
    /// table, and how many that has.  None for a disk that holds something
    /// as a whole (a filesystem, whose first sector may look like an MBR; a
    /// RAID or pool member, with an older table or one that is the array's)
    /// and can't be a half of a partitioned RAID1 (`Disk::half`), and for
    /// `parttable::unshown`'s.
    fn unshown(&self, d: &Dev) -> Option<(Unshown, usize)> {
        let half = self.mark(d).is_some_and(Disk::half);
        if !(d.fstype.is_empty() || half || self.old_fat(d)) || !d.children.is_empty() {
            return None;
        }
        let ss = self.sector_size(d);
        let size = self.disk_size(d).unwrap_or(u64::MAX);
        let Some(src) = self.h.direct(&d.name) else {
            // (No size: a card reader with no card.)
            return (size > 0).then_some((Unshown::Unreadable, 0));
        };
        crate::parttable::unshown(&*src, ss, size)
    }

    /// Whether the whole disk D's filesystem is only an old one's remains
    /// under its GPT (`parttable::under_gpt`).
    fn old_fat(&self, d: &Dev) -> bool {
        d.ty == "disk"
            && (self.h.direct(&d.name))
                .is_some_and(|src| crate::parttable::under_gpt(&*src, &d.fstype))
    }

    /// The whole disk D, of ALL, or the md array D, when its partitions
    /// aren't shown: refused,
    /// or, where the kernel doesn't take its table, noted with
    /// --allow-uncovered and listed (`coverage`).  One whose GPT has lost its
    /// start, or both copies, is noted: it was wiped, more often than not.
    /// So is one that can't be read.
    fn check_table(&mut self, d: &Dev, all: &[Dev]) -> R<()> {
        let Some((why, n)) = self.unshown(d) else {
            return Ok(());
        };
        let again = |w: &Unshown| matches!(w, Unshown::Unread(_) | Unshown::Dynamic);
        let mut paths = vec![d.name.as_str()];
        if again(&why) {
            let wwn = self.wwn(d);
            paths.extend(
                all.iter()
                    .filter(|x| x.ty == "disk" && x.name != d.name)
                    .filter(|x| wwn.is_some() && self.wwn(x) == wwn)
                    .filter(|x| self.unshown(x).is_some_and(|(w, _)| again(&w)))
                    .map(|x| x.name.as_str()),
            );
        }
        let (what, mut way) = why.says(n, &paths);
        let name = &d.name;
        let array = is_array(d);
        // (This open stops the array again: what the kernel is told of it
        // by hand doesn't last.)
        if array && !matches!(why, Unshown::Unreadable) {
            way = "if anything on it is still wanted, assemble the array by hand, repair its table and stop it again".into();
        }
        let out = if array {
            "the array's disks"
        } else {
            "the disk"
        };
        let lost = "so nothing on it would be opened or named";
        if again(&why) && !array {
            return refuse_dev(
                "partitions_unread",
                name,
                format!(
                    "{name}: {what}, {lost}: {way}, and try again; if it still shows none, leave the disk out"
                ),
            );
        }
        let wiped = matches!(
            why,
            Unshown::Damaged { pmbr: false } | Unshown::NoPmbr | Unshown::Lost
        );
        let unread = why == Unshown::Unreadable;
        if !wiped && !unread && !self.o.allow_uncovered {
            return refuse_dev(
                "partitions_unread",
                name,
                format!(
                    "{name}: {what}, {lost}: {way}, and try again; or leave {out} out (--allow-uncovered lists it instead)"
                ),
            );
        }
        self.note(format!(
            "WARNING: {name}: {what}: not opened, not backed up; {way}"
        ));
        self.unshown.push(Hidden {
            name: name.clone(),
            array,
            fstype: if unread { "unknown" } else { "gpt" },
            what,
            way,
        });
        Ok(())
    }

    /// A note for the disks of ALL left out that have the WWN of one that is
    /// opened: a copy may hold what that one doesn't.
    fn left_out_twins(&mut self, all: &[Dev]) {
        let disks = || all.iter().filter(|d| d.ty == "disk");
        let ours = |d: &Dev| self.disks.contains(&d.kname);
        let mut notes = Vec::new();
        for d in disks().filter(|d| ours(d)) {
            let Some(wwn) = self.wwn(d) else { continue };
            let twins: Vec<&str> = disks()
                .filter(|x| !ours(x) && self.wwn(x).as_ref() == Some(&wwn))
                .map(|x| x.name.as_str())
                .collect();
            if !twins.is_empty() {
                notes.push(format!(
                    "{}, left out, has the WWN of {}: if it is that disk by another path, nothing is missing; if it is a copy, what was changed on it isn't in the backup",
                    twins.join(" and "),
                    d.name
                ));
            }
        }
        for n in notes {
            self.note(n);
        }
    }

    /// The refusal E, and, where it misses the root or an fstab line's
    /// device, each disk that may have it but whose partitions the kernel
    /// doesn't show.
    fn missing_unshown(&self, mut e: Refusal) -> Refusal {
        if matches!(e.code, "no_root" | "fstab_device_missing") {
            for h in &self.unshown {
                e.text += &format!(
                    "; it may be on {}: {}: {}, and try again",
                    h.name, h.what, h.way
                );
            }
        }
        e
    }

    /// The disk D's WWN, where it is one no other disk has.
    fn wwn(&self, d: &Dev) -> Option<String> {
        crate::blockdev::wwn(|p| self.h.read(p), &d.kname)
    }

    /// How A and B, which hold the same thing, stand to each other.
    fn pair(&self, a: &str, b: &str) -> Pair {
        let lv = |n: &str| {
            let d = self.dev(n).filter(|d| d.ty != "crypt")?;
            let (vg, _) = crate::blockdev::split_lvm_dm_name(d.name.strip_prefix("/dev/mapper/")?)?;
            self.state
                .steps
                .iter()
                .any(|s| matches!(s, Step::Vg { vg: v, .. } if *v == vg))
                .then_some(vg)
        };
        if let Some(vg) = lv(a).filter(|v| lv(b).as_ref() == Some(v)) {
            return Pair::Lvs(vg);
        }
        let (Some(x), Some(y)) = (self.disk_of(a), self.disk_of(b)) else {
            return Pair::Unknown;
        };
        if x.name == y.name {
            return Pair::OneDisk(x.name.clone());
        }
        if let Some(words) = self.halves(x, y) {
            return Pair::Halves(words);
        }
        match (self.wwn(x), self.wwn(y)) {
            (Some(v), Some(w)) if v == w => Pair::OneWwn(x.name.clone(), y.name.clone()),
            (Some(_), Some(_)) => Pair::TwoDisks,
            _ => Pair::Unknown,
        }
    }

    /// The whole disk that N is on.
    fn disk_of(&self, n: &str) -> Option<&Dev> {
        self.devs.iter().find(|d| {
            d.ty == "disk"
                && Self::subtree(&self.devs, &d.name)
                    .iter()
                    .any(|x| x.name == n)
        })
    }

    /// Why the disks X and Y, which hold the same thing and one of which is a
    /// half of a RAID1, aren't opened together, and what to do.
    fn halves(&self, x: &Dev, y: &Dev) -> Option<halves::Words> {
        let (a, other) = match (self.mark(x), self.mark(y)) {
            (Some(a), Some(b)) => {
                let has = |set: &[&Disk], d: &Disk| set.iter().any(|x| x.dev == d.dev);
                let sets = halves::sets(&self.marked);
                let set = sets.iter().find(|set| has(set, a) && has(set, b))?;
                return Some(halves::words(set));
            }
            // The other may be a half that lost its superblock.
            (Some(a), None) => (a, y),
            (None, Some(a)) => (a, x),
            (None, None) => return None,
        };
        a.half().then(|| a.words_without(&other.name))
    }

    /// The same of X and Y with a system each: one that left the array.
    fn own_halves(&self, x: &Dev, y: &Dev) -> Option<halves::Words> {
        let (a, b) = (self.mark(x)?, self.mark(y)?);
        let one = a.md.uuid == b.md.uuid && !a.same(b) && (a.half() || b.half());
        one.then(|| halves::own_words(a, b))
    }

    fn mark(&self, d: &Dev) -> Option<&Disk> {
        self.marked.iter().find(|m| m.dev == d.name)
    }

    /// What B is, which holds the same thing as A.
    fn copy_words(&self, a: &str, b: &str) -> String {
        match self.pair(a, b) {
            Pair::Lvs(vg) => format!("a snapshot or a copy of it, both in volume group {vg}"),
            Pair::OneDisk(d) => format!("a copy of it, both on {d}"),
            Pair::TwoDisks => "a copy of it: they are two different disks".into(),
            Pair::OneWwn(..) => "a copy of it, or its disk by another path: the two disks have one WWN; leave one of them out (--disk), or shut down and disconnect it".into(),
            Pair::Halves(words) => words.why,
            Pair::Unknown => "a copy of it, or the same disk by another path".into(),
        }
    }

    /// The refusal of A and B, which both hold WHAT, not shown to be one
    /// disk: which of two copies to back up isn't for the stick to say.
    fn twice(&self, code: &'static str, a: &str, b: &str, what: &str) -> Refusal {
        let why = match self.pair(a, b) {
            Pair::Lvs(vg) => format!(
                "and are two LVs of volume group {vg}, so one is a snapshot or a copy: not opened; {LV_ADVICE}"
            ),
            Pair::OneDisk(d) => format!(
                "and are both on {d}, so one is a copy: not opened; remove the copy and try again"
            ),
            Pair::TwoDisks => "and are two different disks (their WWNs differ), so one is a copy: not opened; disconnect the copy and try again".into(),
            Pair::OneWwn(x, y) => format!(
                "and their disks have one WWN, so they may be one disk by two paths, or one is a copy: not opened; leave one of {x} and {y} out (--disk with the others only), or shut down and disconnect it: either path, or the copy"
            ),
            Pair::Halves(words) => format!("and {}: not opened; {}", words.why, words.way),
            Pair::Unknown => "and no WWN shows them to be one disk: not opened; if one is a copy of the other, disconnect the copy and try again; if they are one disk by two paths, which the stick can't tell, disconnect one path and try again".into(),
        };
        Refusal {
            code,
            text: format!("{a} and {b} hold the same {what}, {why}"),
            dev: None,
        }
    }

    // ---- the layers --------------------------------------------------------

    fn open_layers(&mut self) -> R<()> {
        self.refresh()?;
        self.whole_disks()?;
        for _ in 0..4 {
            let n = self.state.steps.len();
            self.md_layer()?;
            self.refresh()?;
            self.luks_layer()?;
            self.refresh()?;
            self.lvm_layer()?;
            self.refresh()?;
            if self.state.steps.len() == n {
                break;
            }
        }
        self.zfs_layer()?;
        self.refresh()?;
        self.btrfs_layer()?;
        self.array_tables()?;
        self.d3()
    }

    /// `check_table` for the md arrays, and a note for each that has
    /// partitions, which load doesn't make (`md_partitions`).
    fn array_tables(&mut self) -> R<()> {
        self.unshown.retain(|h| !h.array);
        let mut seen = BTreeSet::new();
        for d in self.devs.clone() {
            if is_array(&d) && seen.insert(d.kname.clone()) {
                self.check_table(&d, &[])?;
                let mut on = d.children.iter().filter_map(|c| self.dev(c));
                if on.any(|c| c.ty == "part") {
                    self.note(format!(
                        "WARNING: {} has a partition table: its files are backed up, but bko-holt load makes no partitions inside an md array, so it won't restore this disk layout",
                        d.name
                    ));
                }
            }
        }
        Ok(())
    }

    /// Everything but the guards undone, for the second pass.
    fn reopen(&mut self) -> R<()> {
        let c = close::close_steps(self.h, &mut self.state, true);
        if let Some((w, e)) = c.problems.first() {
            return refuse("close_failed", format!("{w}: {e}"));
        }
        self.done.clear();
        self.md_open.clear();
        self.luks_open.clear();
        self.pools.clear();
        self.btrfs.clear();
        self.passed.clear();
        self.degraded.clear();
        self.unmounted.clear();
        self.mounts.clear();
        self.state.view.clear();
        self.opened.retain(|v| v.get_str("kind") == Some("set_ro"));
        self.open_layers()
    }

    // md -------------------------------------------------------------------

    fn md_dev(&self, uuid: &str, md_name: &str, taken: &[String]) -> String {
        if let Some(n) = self.names_md.get(uuid) {
            return n.clone();
        }
        let short = md_name.rsplit(':').next().unwrap_or("");
        let want = format!("/dev/md/{short}");
        if !short.is_empty() && safe_dev_name(short) && !taken.contains(&want) {
            return want;
        }
        format!("/dev/md/bko-{}", uuid.get(..8).unwrap_or(uuid))
    }

    /// A throwaway snapshot of md member M (E1): device-mapper's `snapshot`
    /// target, which only reads its origin, its copy-on-write space a
    /// sparse file in the work directory (RAM), let go once device-mapper
    /// has its loop device (as `crate::xfslog::snapshot`).  Named and
    /// tagged for M's kernel name (`crate::blockdev::MD_SNAPSHOT_NAME`,
    /// `MD_SNAPSHOT_UUID`), by which the dump puts M back in its place.
    /// Its `/dev/mapper` path.
    fn md_snapshot(&mut self, m: &str) -> R<String> {
        let fail = |why: String| {
            refuse_dev(
                "md_snapshot_failed",
                m,
                format!(
                    "no throwaway snapshot of md member {m}, which its array is assembled from so that nothing is written to it (E1): {why}"
                ),
            )
        };
        let real = self.h.realpath(m).unwrap_or_else(|| m.to_string());
        let kname = real.rsplit('/').next().unwrap_or("").to_string();
        if !crate::sys::safe_name(&kname, b"-_") {
            return fail(format!("{real:?} has no kernel name to name it by"));
        }
        let name = format!("{}{kname}", crate::blockdev::MD_SNAPSHOT_NAME);
        let uuid = format!("{}{kname}", crate::blockdev::MD_SNAPSHOT_UUID);
        let o = self.cmd(&["blockdev", "--getsz", m]);
        let Some(sectors) = o
            .stdout
            .trim()
            .parse::<u64>()
            .ok()
            .filter(|&n| o.ok() && n > 0)
        else {
            return fail(format!("blockdev --getsz {m}: {}", o.why()));
        };
        let cow = format!("{}/{name}.cow", self.o.work);
        // One a crashed open left.
        self.h.remove(&cow);
        if let Err(e) = self.h.write_private(&cow, "", true) {
            return fail(format!("{cow}: {e}"));
        }
        let bytes = (sectors * 512).to_string();
        let o = self.cmd(&["truncate", "-s", &bytes, &cow]);
        if !o.ok() {
            self.h.remove(&cow);
            return fail(format!("truncate -s {bytes} {cow}: {}", o.why()));
        }
        let o = self.cmd(&["losetup", "--find", "--show", &cow]);
        let lo = o.stdout.trim().to_string();
        if !o.ok() || !lo.starts_with("/dev/") {
            self.h.remove(&cow);
            return fail(format!("losetup --find --show {cow}: {}", o.why()));
        }
        let table = format!("0 {sectors} snapshot {m} {lo} N 8");
        let made = self.act(
            Step::Dm { name: name.clone() },
            &["dmsetup", "create", &name, "--uuid", &uuid, "--table", &table],
        )?;
        // device-mapper has it open (or nothing does): the kernel detaches
        // it once that lets go, and the file's pages go with it.
        let _ = self.cmd(&["losetup", "-d", &lo]);
        self.h.remove(&cow);
        if let Err(o) = made {
            return fail(format!(
                "dmsetup create {name} --table '{table}': {}",
                o.why()
            ));
        }
        Ok(format!("/dev/mapper/{name}"))
    }

    /// Looks for the whole disks that an md superblock marks (`halves`).  Two
    /// or more of a RAID1 that is partitioned inside are refused; one alone,
    /// and one that only a superblock is left on, is opened as the disk it
    /// looks like, with a note.
    fn whole_disks(&mut self) -> R<()> {
        self.marked = (self.devs.iter().filter(|d| d.ty == "disk"))
            .filter_map(|d| Disk::read(&d.name, &*self.h.direct(&d.name)?, self.sector_size(d)))
            .collect();
        halves::lost_tables(&mut self.marked, |dev| self.h.direct(dev));
        if !self.o.allow_uncovered {
            self.no_halves(|_| true)?;
        }
        for m in self.marked.clone() {
            let Some(d) = self.dev(&m.dev).cloned() else {
                continue;
            };
            if !d.children.is_empty() {
                self.note(halves::note(&m, &self.marked));
            } else if m.half() && matches!(self.unshown(&d), Some((Unshown::Unread(_), _))) {
                // (Its array was stopped: that doesn't bring them back.)
                self.check_table(&d, &[])?;
            }
        }
        Ok(())
    }

    /// Refuses two or more disks of a RAID1 that is partitioned inside, one of
    /// which is OURS.
    fn no_halves(&self, ours: impl Fn(&Disk) -> bool) -> R<()> {
        let mut sets = halves::sets(&self.marked);
        sets.retain(|set| set.iter().any(|d| ours(d)));
        if sets.is_empty() {
            return Ok(());
        }
        let says = |set: &Vec<&Disk>| {
            let words = halves::words(set);
            format!("{}: {}", words.why, words.way)
        };
        let devs: Vec<&str> = sets.iter().flatten().map(|d| d.dev.as_str()).collect();
        let text: Vec<String> = sets.iter().map(says).collect();
        refuse_dev("md_unhandled", &devs.join(" "), text.join("; "))
    }

    /// ROOT, refused if any device it is on is on one of `no_halves`' disks:
    /// --allow-uncovered lets only an array by that the system isn't on.
    fn on_no_half(&self, root: Root) -> R<Root> {
        let on = |d: &&Dev| self.is_on(&root, d);
        self.no_halves(|m| Self::subtree(&self.devs, &m.dev).iter().any(on))?;
        Ok(root)
    }

    #[allow(clippy::too_many_lines)]
    fn md_layer(&mut self) -> R<()> {
        // UUID -> (members with their event counts, the export of the first).
        let mut groups: Vec<MdGroup> = Vec::new();
        // Each member, its own ID and its event count.
        let mut ids: Vec<(String, String, u64)> = Vec::new();
        let cands: Vec<String> = self
            .devs
            .iter()
            .filter(|d| d.fstype == "linux_raid_member" && d.children.is_empty())
            .filter(|d| !self.done.contains(&d.name))
            .map(|d| d.name.clone())
            .collect();
        for m in cands {
            let ex = parse::export(
                &self.must("md_unreadable", &["mdadm", "--examine", "--export", &m])?,
            );
            let Some(uuid) = ex.get("MD_UUID").map(|u| norm_uuid(u)) else {
                self.note(format!(
                    "{m} says linux_raid_member, but mdadm finds no superblock: left alone"
                ));
                self.done.push(m);
                continue;
            };
            let events: u64 = match ex
                .get("MD_EVENTS")
                .and_then(|e| e.rsplit('.').next()?.parse().ok())
            {
                Some(e) => e,
                None => parse::examine_events(&self.cmd(&["mdadm", "--examine", &m]).stdout)
                    .unwrap_or(0),
            };
            let id = ex.get("MD_DEV_UUID").cloned().unwrap_or_default();
            // `mdadm --assemble` takes one of two, and says nothing.  (With
            // other event counts the lower is stale, and named.)
            if let Some((a, ..)) = ids
                .iter()
                .find(|(_, i, e)| !id.is_empty() && *i == id && *e == events)
            {
                return Err(self.twice("md_unhandled", a, &m, "RAID member"));
            }
            ids.push((m.clone(), id, events));
            match groups.iter_mut().find(|g| g.0 == uuid) {
                Some(g) => g.1.push((m, events)),
                None => groups.push((uuid, vec![(m, events)], ex)),
            }
        }
        for (uuid, members, ex) in groups {
            let level = ex.get("MD_LEVEL").cloned().unwrap_or_default();
            let mdname = ex.get("MD_NAME").cloned().unwrap_or_default();
            let names: Vec<String> = members.iter().map(|m| m.0.clone()).collect();
            if level == "container"
                || ex
                    .get("MD_METADATA")
                    .is_some_and(|m| m == "imsm" || m == "ddf")
            {
                return refuse_dev(
                    "md_unhandled",
                    &names.join(" "),
                    format!(
                        "md {mdname} ({uuid}) is an IMSM or DDF container, which this doesn't open yet"
                    ),
                );
            }
            let ndev: usize = ex
                .get("MD_DEVICES")
                .and_then(|n| n.parse().ok())
                .unwrap_or(0);
            let max = members.iter().map(|m| m.1).max().unwrap_or(0);
            let (good, stale): (Vec<_>, Vec<_>) = members.iter().partition(|m| m.1 == max);
            let good: Vec<String> = good.iter().map(|m| m.0.clone()).collect();
            let stale: Vec<String> = stale
                .iter()
                .map(|m| format!("{} (events {} < {max})", m.0, m.1))
                .collect();
            let taken: Vec<String> = self.md_open.iter().map(|m| m.dev.clone()).collect();
            let dev = self.md_dev(&uuid, &mdname, &taken);
            let uuid_arg = format!("--uuid={}", ex.get("MD_UUID").cloned().unwrap_or_default());
            // --run always: a member count can't tell spares from active
            // members, and --readonly keeps a degraded start from writing
            // (D2); what can't start without --force still doesn't.
            let mut argv: Vec<&str> = vec![
                "mdadm",
                "--assemble",
                "--readonly",
                "--config=none",
                "--run",
            ];
            // E1: md rewrites its write-intent bitmap's superblock even on
            // a read-only start and stop (F2): every array is assembled from
            // throwaway snapshots of its members, so whatever the kernel
            // writes goes to RAM, never to the disks.
            let mut snaps: Vec<String> = Vec::new();
            for m in &good {
                snaps.push(self.md_snapshot(m)?);
            }
            let _ = self.cmd(&["dmsetup", "mknodes"]);
            argv.push(&dev);
            argv.push(&uuid_arg);
            argv.extend(snaps.iter().map(String::as_str));
            // The state's members are what the array holds (its close finds
            // a link-less array by their holders); the document's, the
            // members themselves.
            let step = Step::Md {
                dev: dev.clone(),
                members: snaps.clone(),
            };
            if let Err(o) = self.act(step, &argv)? {
                return refuse_dev(
                    "needs_force",
                    &names.join(" "),
                    format!(
                        "md {mdname} ({level}, UUID {uuid}) won't start read-only from {} without --force, which is never used: {}",
                        good.join(" "),
                        o.why()
                    ),
                );
            }
            for m in &names {
                self.done.push(m.clone());
            }
            let kname = self
                .h
                .realpath(&dev)
                .and_then(|r| r.rsplit('/').next().map(str::to_string))
                .unwrap_or_default();
            let st = self
                .h
                .read(&format!("/sys/block/{kname}/md/array_state"))
                .unwrap_or_default();
            if st.trim() != "readonly" {
                return refuse_dev(
                    "not_read_only",
                    &dev,
                    format!("md {dev} came up {:?}, not readonly", st.trim()),
                );
            }
            // The kernel's count of missing members (raid1/4/5/6/10), else
            // the members found against raid_devices (spares count there).
            let missing = self
                .h
                .read(&format!("/sys/block/{kname}/md/degraded"))
                .and_then(|t| t.trim().parse::<usize>().ok())
                .unwrap_or_else(|| ndev.saturating_sub(good.len()));
            let short = missing > 0;
            self.md_open.push(MdOpen {
                dev: dev.clone(),
                uuid: uuid.clone(),
            });
            self.opened.push(
                Obj::new()
                    .set("kind", "md")
                    .set("dev", dev.as_str())
                    .set("uuid", uuid.as_str())
                    .set("level", level.as_str())
                    .set("members", good.clone())
                    .set("raid_devices", ndev)
                    .build(),
            );
            if short || !stale.is_empty() {
                self.degraded.push(
                    Obj::new()
                        .set("kind", "md")
                        .set("name", dev.as_str())
                        .set("uuid", uuid.as_str())
                        .set("level", level.as_str())
                        .set("raid_devices", ndev)
                        .set("present", good.clone())
                        .set("missing", missing)
                        .set("stale", stale.clone())
                        .build(),
                );
                self.note(format!(
                    "md {dev} is degraded: {} of {ndev} members missing, assembled read-only from {} (D2){}",
                    missing,
                    good.join(" "),
                    if stale.is_empty() {
                        String::new()
                    } else {
                        format!("; stale members left out: {}", stale.join(", "))
                    }
                ));
            }
        }
        Ok(())
    }

    // LUKS -----------------------------------------------------------------

    /// D5: a volume with no keyslot a passphrase or key file opens.
    /// INSTALLED: a name DEV has on the installed system too.
    fn d5(&mut self, dev: &str, fsver: &str, installed: &str) -> R<()> {
        let json = if fsver == "1" {
            None
        } else {
            let o = self.cmd(&["cryptsetup", "luksDump", "--dump-json-metadata", dev]);
            // Only a LUKS2 header has the JSON dump (LUKS1, or a cryptsetup
            // before 2.4, fails): not read, the volume isn't taken for LUKS1.
            if let Some(e) = o
                .ok()
                .then(|| crate::json::parse(&o.stdout).err())
                .flatten()
            {
                self.log_unread(&o.stdout);
                return refuse_dev(
                    "luks_unreadable",
                    dev,
                    format!(
                        "{dev}'s LUKS2 metadata can't be read (cryptsetup luksDump --dump-json-metadata: {e}), so its keyslots, and whether it has integrity, aren't known: not opened; see {}",
                        super::LOG
                    ),
                );
            }
            if o.ok() && parse::luks2_reencrypt_crashed(&o.stdout) {
                return refuse_dev(
                    "luks_unhandled",
                    dev,
                    format!(
                        "a re-encryption of {dev} was interrupted while it ran, and opening it would write to the disk to repair it, so no passphrase opens it read-only: not opened; start the installed system, finish the re-encryption there (cryptsetup reencrypt --resume-only {installed}), and try again"
                    ),
                );
            }
            if o.ok() && parse::luks2_integrity(&o.stdout) {
                return refuse_dev(
                    "luks_unhandled",
                    dev,
                    format!(
                        "{dev} is LUKS2 with integrity (dm-integrity under it, which replays its journal when it loads): not opened yet"
                    ),
                );
            }
            if o.ok() {
                parse::luks2_keyslots(&o.stdout)
            } else {
                None
            }
        };
        if let Some(k) = json {
            if k.typable.is_empty() {
                let m: Vec<String> = k
                    .machine
                    .iter()
                    .map(|(s, t)| format!("{s} ({})", t.join(", ")))
                    .collect();
                return refuse_dev(
                    "luks_machine_only",
                    dev,
                    format!(
                        "{dev} opens only with a machine's key (keyslots {}): no passphrase or key file opens it; add a passphrase or recovery keyslot on the installed system first (D5)",
                        if m.is_empty() {
                            "none".into()
                        } else {
                            m.join(", ")
                        }
                    ),
                );
            }
            return Ok(());
        }
        let text = self.must("luks_unreadable", &["cryptsetup", "luksDump", dev])?;
        let (slots, payload) = parse::luks1_dump(&text);
        let len = usize::try_from(payload.unwrap_or(4096).saturating_mul(512))
            .unwrap_or(usize::MAX)
            .min(16 << 20);
        let clevis = self
            .h
            .read_dev(dev, len)
            .and_then(|b| parse::luksmeta_clevis(&b))
            .unwrap_or_default();
        let typable: Vec<&String> = slots.iter().filter(|s| !clevis.contains(s)).collect();
        if typable.is_empty() {
            return refuse_dev(
                "luks_machine_only",
                dev,
                format!(
                    "{dev} (LUKS1) has no keyslot a passphrase opens (enabled: {}; clevis holds: {}): add a passphrase keyslot on the installed system first (D5)",
                    if slots.is_empty() {
                        "none".into()
                    } else {
                        slots.join(" ")
                    },
                    if clevis.is_empty() {
                        "none".into()
                    } else {
                        clevis.join(" ")
                    }
                ),
            );
        }
        Ok(())
    }

    /// DEV opened read-only as NAME with the first key file that opens it.
    fn luks_open(&mut self, dev: &str, name: &str, names: &[String]) -> R<String> {
        if self.o.keys.is_empty() {
            return refuse_dev(
                "no_key",
                dev,
                format!("{dev} is LUKS and needs a key: give --key-file NAME=FILE"),
            );
        }
        if !safe_dev_name(name) {
            return refuse_dev(
                "name_unsafe",
                dev,
                format!("{name:?} can't be a mapping's name"),
            );
        }
        if close::name_there(self.h, name) {
            return refuse_dev("in_use", dev, close::name_taken(name));
        }
        let step = Step::Luks {
            name: name.to_string(),
        };
        self.record(step.clone())?;
        let mut why = String::new();
        let mut opened = None;
        for i in self.key_order(names) {
            let (kn, file) = &self.o.keys[i];
            let o = self.cmd(&[
                "cryptsetup",
                "open",
                "--readonly",
                "--key-file",
                file,
                dev,
                name,
            ]);
            if o.ok() {
                opened = Some((i, kn.clone()));
                break;
            }
            why = o.why();
        }
        let Some((i, kn)) = opened else {
            self.undo_failed(&step);
            return refuse_dev(
                "no_key",
                dev,
                format!("no key file given opens {dev} (the last try: {why})"),
            );
        };
        self.last_key = Some(i);
        let node = format!("/dev/mapper/{}", dm_escaped(name));
        let ro = self.cmd(&["blockdev", "--getro", &node]);
        if ro.stdout.trim() != "1" {
            return refuse_dev("not_read_only", dev, format!("{node} isn't read-only"));
        }
        Ok(kn)
    }

    fn luks_layer(&mut self) -> R<()> {
        let cands: Vec<Dev> = self
            .devs
            .iter()
            .filter(|d| d.fstype == "crypto_LUKS" && d.children.is_empty())
            .filter(|d| !self.done.contains(&d.name))
            .cloned()
            .collect();
        // All of them looked at before a key is asked for: what no key
        // helps with is said first.
        let mut found: Vec<(Dev, String)> = Vec::new();
        for d in cands {
            let uuid = if d.uuid.is_empty() {
                self.must("luks_unreadable", &["cryptsetup", "luksUUID", &d.name])?
                    .trim()
                    .to_string()
            } else {
                d.uuid.clone()
            };
            self.d5(&d.name, &d.fsver, &format!("/dev/disk/by-uuid/{uuid}"))?;
            // (The other one may be open already: it was on a disk, this one
            // is on an LV.)
            let open = self.luks_open.iter().map(|l| (&l.dev, &l.uuid));
            let before = found.iter().map(|(b, u)| (&b.name, u));
            if let Some((a, _)) = open
                .chain(before)
                .find(|(_, u)| norm_uuid(u) == norm_uuid(&uuid))
            {
                let what = format!("LUKS volume ({uuid})");
                return Err(self.twice("luks_unhandled", a, &d.name, &what));
            }
            found.push((d, uuid));
        }
        for (d, uuid) in found {
            let name = self
                .names_luks
                .get(&norm_uuid(&uuid))
                .cloned()
                .unwrap_or_else(|| format!("luks-{uuid}"));
            let names = vec![
                uuid.clone(),
                format!("luks-{uuid}"),
                name.clone(),
                d.kname.clone(),
                d.name.clone(),
            ];
            if let Some(l) = self.luks_open.iter().find(|l| l.name == name) {
                return refuse(
                    "luks_unhandled",
                    format!(
                        "{} and {} would both be opened as {name}, a name from the installed system's crypttab or kernel command line: not opened; take one of them away and try again",
                        l.dev, d.name
                    ),
                );
            }
            let key = self.luks_open(&d.name, &name, &names)?;
            self.done.push(d.name.clone());
            self.luks_open.push(LuksOpen {
                dev: d.name.clone(),
                name: name.clone(),
                uuid: norm_uuid(&uuid),
                own: format!("luks-{uuid}"),
            });
            self.opened.push(
                Obj::new()
                    .set("kind", "luks")
                    .set("name", name.as_str())
                    .set("dev", d.name.as_str())
                    .set("uuid", uuid.as_str())
                    .set("version", (!d.fsver.is_empty()).then(|| d.fsver.clone()))
                    .set("key", key)
                    .build(),
            );
        }
        Ok(())
    }

    // LVM ------------------------------------------------------------------

    /// LVM's settings to see PVS only.  A disk in /etc/multipath/wwids is one
    /// too: `start` refuses those a map holds.
    fn lvm_base(pvs: &[String]) -> String {
        let accept = pvs.iter().fold(String::new(), |mut s, p| {
            let _ = write!(s, "\"a|{}|\", ", parse::regex_exact(p));
            s
        });
        format!(
            "devices {{ use_devicesfile=0 global_filter=[ {accept}\"r|.*|\" ] scan_lvs=0 hints=\"none\" multipath_component_detection=0 }} global {{ metadata_read_only=1 use_lvmlockd=0 use_lvmpolld=0 event_activation=0 thin_check_options=[ \"-q\" ] }} backup {{ backup=0 archive=0 }}"
        )
    }

    fn lvm_cfg(base: &str, ro: &[String]) -> String {
        if ro.is_empty() {
            format!("{base} activation {{ monitoring=0 }}")
        } else {
            let l: Vec<String> = ro.iter().map(|x| format!("\"{x}\"")).collect();
            format!(
                "{base} activation {{ monitoring=0 read_only_volume_list=[ {} ] }}",
                l.join(", ")
            )
        }
    }

    fn lvm(&self, cfg: &str, args: &[&str]) -> Out {
        let mut argv: Vec<&str> = vec![args[0], "--devicesfile", "", "--config", cfg];
        argv.extend(&args[1..]);
        self.cmd(&argv)
    }

    fn lvm_must(&self, cfg: &str, args: &[&str]) -> R<String> {
        let o = self.lvm(cfg, args);
        if o.ok() {
            Ok(o.stdout)
        } else {
            refuse(
                "lvm_failed",
                format!("{} failed: {}", args.join(" "), o.why()),
            )
        }
    }

    /// The rows of KIND in the JSON report ARGS (on PVS) prints.  One that
    /// can't be read is refused: taken as no rows, the VG would stay closed
    /// without a word, its PVs being passed over as a layer's members.
    fn lvm_rows(
        &self,
        cfg: &str,
        args: &[&str],
        kind: &str,
        pvs: &[String],
    ) -> R<Vec<BTreeMap<String, String>>> {
        let text = self.lvm_must(cfg, args)?;
        self.lvm_read(&text, args[0], kind, pvs)
    }

    fn lvm_read(
        &self,
        text: &str,
        cmd: &str,
        kind: &str,
        pvs: &[String],
    ) -> R<Vec<BTreeMap<String, String>>> {
        parse::lvm_report(text, kind).or_else(|e| {
            self.log_unread(text);
            refuse(
                "lvm_failed",
                format!(
                    "{cmd}'s JSON report on {} can't be read ({e}); see {}",
                    pvs.join(", "),
                    super::LOG
                ),
            )
        })
    }

    /// The start of an output that can't be read, for the log.
    fn log_unread(&self, text: &str) {
        let start: String = text.chars().take(400).collect();
        self.h.log(&format!("  not read: {start:?}"));
    }

    /// The VGs on PVS that LVM passes over without a word, kept in
    /// `passed`: another host's (its system ID) and a shared one (its lock
    /// type, which needs lvmlockd), which aren't among VGS, what `vgs`
    /// listed; an exported one, which only `lvs` leaves out; and a PV `pvs`
    /// has no row for (a clustered VG's).  Never opened: another machine may
    /// have them in use.  `judge_passed` says what comes of them.  The rows
    /// of `pvs`, none from an lvm2 too old for it.
    fn lvm_passed_over(&mut self, cfg: &str, pvs: &[String], vgs: &[Row]) -> R<Vec<Row>> {
        let args = [
            "pvs",
            "--foreign",
            "--shared",
            "--reportformat",
            "json",
            "-o",
            "pv_name,pv_uuid,vg_name,vg_uuid,vg_attr,vg_systemid,vg_lock_type,lv_count,pv_mda_used_count,pe_start",
            "--units",
            "b",
            "--nosuffix",
        ];
        let o = self.lvm(cfg, &args);
        if !o.ok() {
            if parse::lvm_too_old(&o.stderr) {
                return Ok(Vec::new());
            }
            return refuse(
                "lvm_failed",
                format!("{} failed: {}", args.join(" "), o.why()),
            );
        }
        let rows = self.lvm_read(&o.stdout, "pvs", "pv", pvs)?;
        let field = |r: &Row, k: &str| r.get(k).cloned().unwrap_or_default();
        let real = |p: &str| self.h.realpath(p).unwrap_or_else(|| p.to_string());
        let mut found: Vec<Passed> = Vec::new();
        for r in &rows {
            let (vg, id) = (field(r, "vg_name"), field(r, "vg_uuid"));
            let listed = vgs.iter().any(|v| field(v, "vg_uuid") == id);
            let exported = parse::vg_exported(r);
            // `[unknown]`: a PV that isn't here.
            let pv = field(r, "pv_name");
            // In no VG that LVM knows of, and with no metadata area in use to
            // say so itself: its VG's metadata may be on a disk that isn't
            // here (an lvm2 before 2.02.146 didn't mark such a PV as used).
            if vg.is_empty() && field(r, "pv_mda_used_count") == "0" && !pv.starts_with('[') {
                found.push(Passed {
                    count: (!self.holds_data(&pv, &field(r, "pe_start"))).then_some(0),
                    what: self.damaged(&pv).unwrap_or_else(|| "a PV without metadata (its volume group's is on a disk that isn't here, or it is left over from a removed one)".into()),
                    pvs: vec![pv],
                    ..Passed::default()
                });
                continue;
            }
            if vg.is_empty() || (listed && !exported) || pv.starts_with('[') {
                continue;
            }
            if let Some(p) = found.iter_mut().find(|p| p.id == id) {
                p.pvs.push(pv);
                continue;
            }
            let (sysid, lock) = (field(r, "vg_systemid"), field(r, "vg_lock_type"));
            // It holds none of its VG's metadata, and no PV that does is here.
            let unknown = vg == "[unknown]";
            let (whose, next) = if !matches!(lock.as_str(), "" | "none") {
                (
                    format!(
                        "is shared between machines (lock type {lock:?}, which needs lvmlockd)"
                    ),
                    Next::Disconnect,
                )
            } else if !listed && !sysid.is_empty() {
                (
                    format!("belongs to another host (system ID {sysid:?})"),
                    Next::Foreign,
                )
            } else if exported {
                ("is exported".to_string(), Next::Exported)
            } else {
                ("vgs doesn't list".to_string(), Next::Disconnect)
            };
            found.push(Passed {
                what: if unknown {
                    self.damaged(&pv).unwrap_or_else(|| {
                        "a PV of a volume group whose metadata isn't found (on a disk that isn't here?)".into()
                    })
                } else {
                    format!("a PV of volume group {vg:?}, which {whose}")
                },
                pvs: vec![pv],
                twins: Vec::new(),
                next,
                sysid,
                vg: if unknown { String::new() } else { vg },
                id,
                count: field(r, "lv_count").parse().ok().filter(|_| !unknown),
                lvs: None,
            });
        }
        for p in pvs {
            let uuid = self
                .devs
                .iter()
                .find(|d| d.name == *p)
                .map(|d| d.uuid.clone())
                .unwrap_or_default();
            if rows.iter().any(|r| real(&field(r, "pv_name")) == real(p)) {
                continue;
            }
            // A copy of a PV that has a row, or another path to it: LVM
            // lists one of them.
            if let Some(r) = rows
                .iter()
                .find(|r| !uuid.is_empty() && field(r, "pv_uuid") == uuid)
            {
                let pv = field(r, "pv_name");
                if let Some(f) = found.iter_mut().find(|f| f.pvs.contains(&pv)) {
                    f.twins.push(Twin {
                        how: self.copy_words(&pv, p),
                        of: pv,
                        dev: p.clone(),
                    });
                }
                continue;
            }
            found.push(Passed {
                pvs: vec![p.clone()],
                what: "a PV that LVM doesn't list (of a clustered volume group?)".into(),
                ..Passed::default()
            });
        }
        found.retain(|p| {
            if p.count == Some(0) {
                let none = if p.vg.is_empty() {
                    "no filesystem is found at its start"
                } else {
                    "it has no visible LVs"
                };
                self.notes.push(format!("{}: not opened; {none}", p.says()));
            }
            p.count != Some(0)
        });
        if found.iter().any(|p| !p.id.is_empty()) {
            let o = self.lvm(
                cfg,
                &[
                    "lvs",
                    "--foreign",
                    "--shared",
                    "--reportformat",
                    "json",
                    "-o",
                    "vg_uuid,lv_name,lv_attr",
                ],
            );
            let lvs = o
                .ok()
                .then(|| parse::lvm_report(&o.stdout, "lv").ok())
                .flatten()
                .unwrap_or_default();
            for p in found.iter_mut().filter(|p| !p.id.is_empty()) {
                let mine: Vec<&Row> = lvs.iter().filter(|l| field(l, "vg_uuid") == p.id).collect();
                // Not each of them listed (an exported VG's never are).
                if p.count.is_none_or(|n| mine.len() < n) {
                    continue;
                }
                // Not a thin pool (its volumes are listed too), nor an LV
                // the installed system doesn't activate either.
                p.lvs = Some(
                    mine.iter()
                        .filter(|l| {
                            let a = field(l, "lv_attr");
                            !a.starts_with('t') && a.chars().nth(9) != Some('k')
                        })
                        .map(|l| field(l, "lv_name"))
                        .collect(),
                );
            }
        }
        for p in &found {
            let mut p = p.clone();
            // Whose it is isn't known before the root is.
            if p.next == Next::Foreign {
                p.what = format!(
                    "a PV of volume group {:?}, which has a system ID ({:?})",
                    p.vg, p.sysid
                );
            }
            self.note(format!("{}: not opened", p.says()));
        }
        self.passed.extend(found);
        Ok(rows)
    }

    /// What PV is, where its own metadata area is damaged.  Only one area,
    /// near its start, is looked at.
    fn damaged(&self, pv: &str) -> Option<String> {
        const LOOK: usize = 2 << 20;
        let b = self.h.read_dev(pv, LOOK)?;
        let d = crate::probe::lvm::probe(&crate::bytes::MemSource(b))?
            .details
            .build();
        let [area] = d.get_arr("metadata_areas")?.as_slice() else {
            return None;
        };
        let end = area
            .get("offset")?
            .as_u64()?
            .checked_add(area.get("size")?.as_u64()?)?;
        let e = d.get_str("metadata_error")?;
        // Ignored, or empty: its VG's is on another PV.
        (end <= LOOK as u64 && !e.starts_with("metadata area is ")).then(|| {
            format!(
                "a PV whose own metadata area is damaged ({e}), so its volume group isn't known"
            )
        })
    }

    /// Whether PV's extents, which begin at START (bytes), begin with
    /// something known, swap aside: a filesystem in an LV.  Other bytes may be left from
    /// before it was a PV.
    fn holds_data(&self, pv: &str, start: &str) -> bool {
        const LOOK: usize = 1 << 20;
        let Some(start) = start.parse().ok().filter(|s| *s <= 64 * LOOK) else {
            return false;
        };
        self.h
            .read_dev(pv, start + LOOK)
            .and_then(|b| b.get(start..).map(<[u8]>::to_vec))
            .is_some_and(|b| {
                let found = crate::probe::probe_all(&crate::bytes::MemSource(b));
                found.iter().any(|c| c.kind != "swap")
            })
    }

    /// The VGs opened.
    fn opened_vgs(&self) -> Vec<&str> {
        self.opened
            .iter()
            .filter(|v| v.get_str("kind") == Some("vg"))
            .filter_map(|v| v.get_str("vg"))
            .collect()
    }

    /// The VGs LVM passed over, the installed system's fstab being TEXT:
    /// those it starts without (each LV has noauto, nofail or swap lines
    /// only, or is one LVM skips), and the others.  A VG with the installed
    /// system's own system ID is opened there, so an LV with a nofail line is
    /// mounted; where its ID can't be told, it may be.  A name an opened VG
    /// has is that VG's in fstab.
    fn sort_passed(&self, text: &str) -> (Vec<Passed>, Vec<Passed>) {
        let lines = crate::mounts::parse_fstab(text);
        let opened = self.opened_vgs();
        let own = if self.passed.iter().any(|p| p.next == Next::Foreign) {
            self.own_system_ids()
        } else {
            Some(super::systemid::Own::default())
        };
        let spared = |p: &Passed, lv: &String| {
            let names = [
                format!("/dev/{}/{lv}", p.vg),
                format!("/dev/mapper/{}", parse::dm_name(&p.vg, lv)),
            ];
            let away: &[&str] = match (p.next, &own) {
                (Next::Own, _) | (Next::Foreign, None) => &["noauto"],
                _ => &["noauto", "nofail"],
            };
            let mut its = lines.iter().filter(|e| names.contains(&e.spec)).peekable();
            its.peek().is_some()
                && its
                    .all(|e| e.vfstype == "swap" || e.options.split(',').any(|o| away.contains(&o)))
        };
        self.passed
            .iter()
            .cloned()
            .map(|mut p| {
                if p.next == Next::Foreign
                    && own.as_ref().is_some_and(|o| o.has(&p.sysid))
                {
                    p.next = Next::Own;
                    p.what = format!(
                        "a PV of volume group {:?}, which has the installed system's own system ID ({:?})",
                        p.vg, p.sysid
                    );
                }
                p
            })
            .partition(|p| {
                p.lvs.as_ref().is_some_and(|l| {
                    l.is_empty()
                        || (!opened.contains(&p.vg.as_str()) && l.iter().all(|lv| spared(p, lv)))
                })
            })
    }

    /// The system IDs whose VGs the installed system opens (`systemid`).
    fn own_system_ids(&self) -> Option<super::systemid::Own> {
        let alt = &self.o.altroot;
        super::systemid::own_ids(&|rel| {
            let text = self.read_in(alt, rel);
            let there = || {
                self.view_path(rel)
                    .unwrap_or_else(|| self.in_root(alt, rel))
                    .is_some_and(|p| self.h.lexists(&p))
            };
            if text.is_none() && there() {
                return None;
            }
            Some(text)
        })
    }

    /// What comes of the VGs LVM passed over: listed in `unmounted` where
    /// the installed system starts without them (`sort_passed`), or with
    /// --allow-uncovered; else refused.
    fn judge_passed(&mut self, text: &str) -> R<()> {
        let (spared, others) = self.sort_passed(text);
        if !others.is_empty() && !self.o.allow_uncovered {
            return Err(self.passed_refusal(&others, " (--allow-uncovered lists it instead)"));
        }
        let why = "; the installed system starts without its LVs (fstab's noauto, nofail or swap lines, or LVs that LVM skips)";
        for (p, why) in spared
            .iter()
            .map(|p| (p, why))
            .chain(others.iter().map(|p| (p, "")))
        {
            for pv in p.devs() {
                self.unmounted.push(
                    Obj::new()
                        .set("kind", "filesystem")
                        .set("name", pv.as_str())
                        .set("fstype", "LVM2_member")
                        .set("why", format!("{}: not opened, not backed up{why}", p.what))
                        .build(),
                );
            }
        }
        Ok(())
    }

    /// The refusal E, or, where what it misses (the root, or an fstab line's
    /// device) may be in a VG LVM passed over, that VG's.  --allow-uncovered
    /// brings neither back.
    fn missing_passed(&self, e: Refusal) -> Refusal {
        if self.o.allow_uncovered || self.passed.is_empty() {
            return e;
        }
        let may: Vec<Passed> = match (e.code, &self.mounted) {
            ("no_root", _) => self.passed.clone(),
            ("fstab_device_missing", Some(root)) => {
                let spec = e.dev.as_deref().unwrap_or_default();
                self.sort_passed(&self.fstab_text(root))
                    .1
                    .into_iter()
                    .filter(|p| self.may_hold(p, spec))
                    .collect()
            }
            _ => return e,
        };
        if may.is_empty() {
            return e;
        }
        self.passed_refusal(&may, "")
    }

    /// Whether the missing device SPEC, of an fstab line, may be an LV of P:
    /// by its VG's name where it gives one.
    fn may_hold(&self, p: &Passed, spec: &str) -> bool {
        // A partition, by its own name or by its place.
        if ["PARTUUID=", "PARTLABEL="]
            .iter()
            .any(|k| spec.starts_with(k))
        {
            return false;
        }
        let name = match spec.strip_prefix("/dev/") {
            // Device-mapper's are the only links by-id has to an LV.
            Some(n) => match n.strip_prefix("disk/by-id/") {
                Some(id) => match id.strip_prefix("dm-name-") {
                    Some(dm) => format!("mapper/{dm}"),
                    None => return id.starts_with("dm-uuid-LVM-"),
                },
                None if ["by-partuuid/", "by-partlabel/", "by-path/"]
                    .iter()
                    .any(|d| n.strip_prefix("disk/").is_some_and(|n| n.starts_with(d))) =>
                {
                    return false;
                }
                None if n.starts_with("disk/") => return true,
                None => n.to_string(),
            },
            // A filesystem's UUID or label.
            None => return true,
        };
        let of = |vg: &str| {
            let dm = format!("mapper/{}", parse::dm_name(vg, ""));
            name.strip_prefix(vg).is_some_and(|r| r.starts_with('/'))
                || name.strip_prefix(&dm).is_some_and(|r| !r.starts_with('-'))
        };
        if p.vg.is_empty() {
            return name.contains('/');
        }
        of(&p.vg) && !self.opened_vgs().contains(&p.vg.as_str())
    }

    /// Whether any PV of P is on a disk of the root's, which can't be
    /// disconnected.
    fn beside_root(&self, p: &Passed) -> bool {
        let root = self
            .mounted
            .as_ref()
            .map(|r| self.root_disks(r))
            .unwrap_or_default();
        !root.is_empty()
            && p.devs()
                .any(|p| self.disks_of(p).iter().any(|d| root.contains(d)))
    }

    fn passed_refusal(&self, passed: &[Passed], flag: &str) -> Refusal {
        let each: Vec<String> = passed
            .iter()
            .map(|p| {
                let next = match (p.next, self.beside_root(p)) {
                    (Next::Own, _) => {
                        "the stick can't open a volume group with a system ID: back up from the running installed system".to_string()
                    }
                    (Next::Exported, true) => {
                        "import it on the installed system (vgimport), and try again".into()
                    }
                    (Next::Exported, false) => {
                        "import it on the installed system (vgimport), or disconnect that disk, and try again".into()
                    }
                    (Next::Disconnect, true) => "back up from the running installed system".into(),
                    (Next::Foreign, true) => format!(
                        "if `lvm systemid` on the installed system says {:?}, it is this machine's own: back up from the running system instead; if not, the installed system doesn't open it either: to leave it out, give each of its LVs a noauto line in the installed system's /etc/fstab, and try again",
                        p.sysid
                    ),
                    (Next::Disconnect, false) => {
                        "disconnect that disk and try again, or back up from the running installed system".into()
                    }
                    (Next::Foreign, false) => format!(
                        "if `lvm systemid` on the installed system says {:?}, it is this machine's own: back up from the running system instead; if not, disconnect that disk and try again",
                        p.sysid
                    ),
                };
                format!(
                    "{}: LVM passes over it here and it isn't opened, so what is on it wouldn't be backed up; {next}",
                    p.says()
                )
            })
            .collect();
        Refusal {
            code: "uncovered",
            text: format!("{}{flag}", each.join(". ")),
            dev: None,
        }
    }

    /// The filter's settings (`lvm_base`) for VG alone: without the PVs of
    /// another VG of its name (an exported one), which LVM can't tell from
    /// it by name.  ROWS: `pvs`'s.
    fn lvm_alone(base: &str, vg: &Row, vgs: &[Row], rows: &[Row], pvs: &[Dev]) -> R<String> {
        let field = |r: &Row, k: &str| r.get(k).cloned().unwrap_or_default();
        let (name, id) = (field(vg, "vg_name"), field(vg, "vg_uuid"));
        let other = |r: &&Row| field(r, "vg_name") == name && field(r, "vg_uuid") != id;
        let theirs: Vec<&Row> = rows.iter().filter(other).collect();
        let twins: Vec<&Row> = vgs.iter().filter(other).collect();
        if twins.iter().any(|v| !parse::vg_exported(v)) || (!twins.is_empty() && theirs.is_empty())
        {
            return refuse(
                "lvm_failed",
                format!(
                    "two volume groups here are named {name}: not opened; rename one of them on the installed system (vgrename UUID NAME: {id} or {}), or disconnect its disk, and try again",
                    twins
                        .iter()
                        .map(|v| field(v, "vg_uuid"))
                        .collect::<Vec<_>>()
                        .join(", ")
                ),
            );
        }
        if theirs.is_empty() {
            return Ok(base.to_string());
        }
        let own: Vec<String> = pvs
            .iter()
            .filter(|d| {
                !theirs.iter().any(|r| {
                    field(r, "pv_name") == d.name
                        || (!d.uuid.is_empty() && field(r, "pv_uuid") == d.uuid)
                })
            })
            .map(|d| d.name.clone())
            .collect();
        Ok(Self::lvm_base(&own))
    }

    #[allow(clippy::too_many_lines)]
    fn lvm_layer(&mut self) -> R<()> {
        let pvs: Vec<String> = self
            .devs
            .iter()
            .filter(|d| d.fstype == "LVM2_member" && d.children.is_empty())
            .filter(|d| !self.done.contains(&d.name))
            .map(|d| d.name.clone())
            .collect();
        if pvs.is_empty() {
            return Ok(());
        }
        if let Some(p) = pvs.iter().find(|p| p.contains(['"', '|'])) {
            return refuse_dev("name_unsafe", p, format!("{p} can't go in an LVM filter"));
        }
        self.done.extend(pvs.iter().cloned());
        let base = Self::lvm_base(&pvs);
        let q = Self::lvm_cfg(&base, &[]);
        let vgs = self.lvm_rows(
            &q,
            &[
                "vgs",
                "--reportformat",
                "json",
                "-o",
                "vg_name,vg_uuid,vg_attr",
            ],
            "vg",
            &pvs,
        )?;
        let rows = self.lvm_passed_over(&q, &pvs, &vgs)?;
        let lvs = self.lvm_rows(
            &q,
            &[
                "lvs",
                "-a",
                "--reportformat",
                "json",
                "--units",
                "s",
                "--nosuffix",
                "-o",
                "vg_name,lv_name,segtype,lv_attr,lv_uuid,pool_lv,thin_id,lv_size,chunk_size,lv_health_status",
            ],
            "lv",
            &pvs,
        )?;
        let seen: Vec<Dev> = self
            .devs
            .iter()
            .filter(|d| pvs.contains(&d.name))
            .cloned()
            .collect();
        for vg in vgs.iter().filter(|v| !parse::vg_exported(v)) {
            let name = vg.get("vg_name").cloned().unwrap_or_default();
            if !crate::sys::safe_lvm_name(&name) {
                return refuse_dev(
                    "name_unsafe",
                    &name,
                    format!("VG {name:?} isn't a name LVM makes"),
                );
            }
            if vg.get("vg_attr").and_then(|a| a.chars().nth(3)) == Some('p') {
                return refuse_dev(
                    "vg_partial",
                    &name,
                    format!(
                        "VG {name} is missing a PV: a degraded VG isn't opened yet (still open after S1)"
                    ),
                );
            }
            let vguuid = vg
                .get("vg_uuid")
                .cloned()
                .unwrap_or_default()
                .replace('-', "");
            let mine: Vec<&BTreeMap<String, String>> = lvs
                .iter()
                .filter(|l| l.get("vg_name") == Some(&name))
                .collect();
            let field =
                |l: &BTreeMap<String, String>, k: &str| l.get(k).cloned().unwrap_or_default();
            Self::lvm_unhandled(&name, &mine)?;
            let visible: Vec<&&BTreeMap<String, String>> = mine
                .iter()
                .filter(|l| !field(l, "lv_name").starts_with('['))
                .collect();
            let mut plain = Vec::new();
            let mut pools = Vec::new();
            let mut thins = Vec::new();
            for l in &visible {
                let lv = field(l, "lv_name");
                if !crate::sys::safe_lvm_name(&lv) {
                    return refuse_dev(
                        "name_unsafe",
                        &lv,
                        format!("LV {name}/{lv:?} isn't a name LVM makes"),
                    );
                }
                let seg = field(l, "segtype");
                // LVM's activation-skip flag (`lvcreate -s` of a thin LV
                // sets it): the installed system never activates these, and
                // a snapshot would bring a second copy of its origin's UUID.
                if seg != "thin-pool" && field(l, "lv_attr").chars().nth(9) == Some('k') {
                    self.unmounted.push(
                        Obj::new()
                            .set("kind", "lv")
                            .set("name", format!("{name}/{lv}"))
                            .set(
                                "why",
                                "activation skipped (a snapshot): the installed system doesn't activate it, not backed up",
                            )
                            .build(),
                    );
                    continue;
                }
                match seg.as_str() {
                    "thin-pool" => pools.push(**l),
                    "thin" => thins.push(**l),
                    _ => plain.push(lv),
                }
            }
            for p in &pools {
                let attr = field(p, "lv_attr");
                let health = field(p, "lv_health_status");
                if matches!(attr.chars().nth(8), Some('F' | 'D'))
                    || ["needs_check", "failed", "out_of_data"]
                        .iter()
                        .any(|h| health.contains(h))
                {
                    return refuse_dev(
                        "thin_pool_unhealthy",
                        &format!("{name}/{}", field(p, "lv_name")),
                        format!(
                            "thin pool {name}/{} needs repair (attr {attr}, health {health:?}): it isn't opened",
                            field(p, "lv_name")
                        ),
                    );
                }
            }
            let ro: Vec<String> = plain.iter().map(|lv| format!("{name}/{lv}")).collect();
            let base = Self::lvm_alone(&base, vg, &vgs, &rows, &seen)?;
            // LVM would refuse to activate anything on them.
            if !ro.is_empty() || !pools.is_empty() {
                let id = field(vg, "vg_uuid");
                for r in rows.iter().filter(|r| field(r, "vg_uuid") == id) {
                    let pv = field(r, "pv_uuid");
                    let mut on = seen.iter().filter(|d| !pv.is_empty() && d.uuid == pv);
                    if let (Some(a), Some(b)) = (on.next(), on.next()) {
                        let what = format!("PV of volume group {name}");
                        return Err(self.twice("lvm_failed", &a.name, &b.name, &what));
                    }
                }
            }
            let cfg = Self::lvm_cfg(&base, &ro);
            self.record(Step::Vg {
                vg: name.clone(),
                config: cfg.clone(),
            })?;
            if pools.is_empty() {
                if !ro.is_empty() {
                    self.lvm_must(
                        &cfg,
                        &[
                            "vgchange",
                            "-ay",
                            "--ignoremonitoring",
                            "--poll",
                            "n",
                            &name,
                        ],
                    )?;
                }
            } else {
                for lv in &ro {
                    self.lvm_must(
                        &cfg,
                        &["lvchange", "-ay", "--ignoremonitoring", "--poll", "n", lv],
                    )?;
                }
                self.thin_pools(&name, &vguuid, &base, &pools, &thins)?;
            }
            let mut check: Vec<String> = plain.iter().map(|lv| parse::dm_name(&name, lv)).collect();
            check.extend(
                thins
                    .iter()
                    .map(|t| parse::dm_name(&name, &field(t, "lv_name"))),
            );
            for dm in &check {
                let p = format!("/dev/mapper/{dm}");
                if !self.h.lexists(&p) {
                    self.note(format!("{p}: not activated (an LV LVM skips?)"));
                    continue;
                }
                if self.cmd(&["blockdev", "--getro", &p]).stdout.trim() != "1" {
                    return refuse_dev("not_read_only", &p, format!("{p} came up writable"));
                }
            }
            self.opened.push(
                Obj::new()
                    .set("kind", "vg")
                    .set("vg", name.as_str())
                    .set("lvs", plain.clone())
                    .set(
                        "thin_pools",
                        pools
                            .iter()
                            .map(|p| field(p, "lv_name"))
                            .collect::<Vec<_>>(),
                    )
                    .set(
                        "thin_lvs",
                        thins
                            .iter()
                            .map(|p| field(p, "lv_name"))
                            .collect::<Vec<_>>(),
                    )
                    .build(),
            );
        }
        Ok(())
    }

    /// A thin pool's metadata, read off its read-only `_tmeta` before the
    /// pool is made: LVM's health columns are blank for a pool that isn't
    /// active, so the superblock's `needs_check` flag (set by the kernel on
    /// a metadata error) is read here, and `thin_check` (read-only without
    /// `--clear-needs-check-flag`; the device is read-only besides) checks
    /// the rest where the stick has it.
    fn thin_meta_healthy(&mut self, vg: &str, pool: &str, meta: &str) -> R<()> {
        let at = format!("{vg}/{pool}");
        let sb = self.h.read_dev(meta, 4096);
        match sb.as_deref().and_then(parse::thin_needs_check) {
            Some(false) => {}
            Some(true) => {
                return refuse_dev(
                    "thin_pool_unhealthy",
                    &at,
                    format!(
                        "thin pool {at}'s metadata has needs_check set (the kernel found an error): it needs repair (thin_check, lvconvert --repair) on the installed system first"
                    ),
                );
            }
            None => {
                return refuse_dev(
                    "thin_pool_unhealthy",
                    &at,
                    format!("thin pool {at}'s metadata superblock can't be read from {meta}"),
                );
            }
        }
        let o = self.cmd(&["thin_check", "-q", meta]);
        if o.ok() {
            return Ok(());
        }
        if o.code.is_none() && o.stderr.contains("can't be run") {
            self.note(format!(
                "thin_check isn't on this stick: thin pool {at} checked by its needs_check flag only"
            ));
            return Ok(());
        }
        refuse_dev(
            "thin_pool_unhealthy",
            &at,
            format!(
                "thin_check finds thin pool {at}'s metadata damaged: {}",
                o.why()
            ),
        )
    }

    /// Every LV of VG (hidden ones too, `lvs -a`) is a kind S1 opened
    /// read-only: linear, striped, thin and thin pools (with their own
    /// `_tmeta`, `_tdata` and the metadata spare).  LVM keeps RAID and
    /// mirror sub-LVs, snapshot COW volumes and VDO pools writable whatever
    /// `read_only_volume_list` says, and the kernel then writes them (a
    /// RAID superblock or resync, a mirror log, a pending snapshot merge, a
    /// pvmove's copy), so any other kind stops the run.
    fn lvm_unhandled(vg: &str, lvs: &[&BTreeMap<String, String>]) -> R<()> {
        let field = |l: &BTreeMap<String, String>, k: &str| l.get(k).cloned().unwrap_or_default();
        for l in lvs {
            let lv = field(l, "lv_name");
            let seg = field(l, "segtype");
            let attr = field(l, "lv_attr");
            let kind = attr.chars().next().unwrap_or('-');
            let seg_ok = matches!(seg.as_str(), "linear" | "striped" | "thin" | "thin-pool");
            // (-) plain, thin (V)olume, (t)hin pool, (T)hin pool data,
            // pool m(e)tadata or its spare.
            let kind_ok = matches!(kind, '-' | 'V' | 't' | 'T' | 'e');
            if !seg_ok || !kind_ok {
                return refuse_dev(
                    "lvm_unhandled",
                    &format!("{vg}/{}", lv.trim_matches(['[', ']'])),
                    format!(
                        "LV {vg}/{lv} is {seg} (attr {attr}): only linear, striped and thin LVs are opened read-only yet; RAID, mirror, snapshot, cache, VDO, integrity and pvmove LVs would be written"
                    ),
                );
            }
        }
        Ok(())
    }

    /// S1's THIN=dm: each pool's `_tmeta` and `_tdata` activated as
    /// components (LVM makes them read-only), a thin-pool table with the
    /// `read_only` feature over them and a read-only `thin` table per thin
    /// LV, by dmsetup, with LVM's own names and UUIDs.  The kernel refuses
    /// a thin pool in `read_only_volume_list` (EINVAL).
    fn thin_pools(
        &mut self,
        vg: &str,
        vguuid: &str,
        base: &str,
        pools: &[&BTreeMap<String, String>],
        thins: &[&BTreeMap<String, String>],
    ) -> R<()> {
        let q = Self::lvm_cfg(base, &[]);
        let field = |l: &BTreeMap<String, String>, k: &str| l.get(k).cloned().unwrap_or_default();
        for p in pools {
            let pool = field(p, "lv_name");
            for part in ["_tmeta", "_tdata"] {
                self.lvm_must(
                    &q,
                    &[
                        "lvchange",
                        "-ay",
                        "-y",
                        "--ignoremonitoring",
                        "--poll",
                        "n",
                        &format!("{vg}/{pool}{part}"),
                    ],
                )?;
            }
            let meta = format!(
                "/dev/mapper/{}",
                parse::dm_name(vg, &format!("{pool}_tmeta"))
            );
            let data = format!(
                "/dev/mapper/{}",
                parse::dm_name(vg, &format!("{pool}_tdata"))
            );
            self.thin_meta_healthy(vg, &pool, &meta)?;
            let dsz = self
                .must("lvm_failed", &["blockdev", "--getsz", &data])?
                .trim()
                .to_string();
            let chunk = field(p, "chunk_size");
            let tpool = format!("{}-tpool", parse::dm_name(vg, &pool));
            let uuid = format!("LVM-{vguuid}{}-tpool", field(p, "lv_uuid").replace('-', ""));
            let table = format!("0 {dsz} thin-pool {meta} {data} {chunk} 0 1 read_only");
            if let Err(o) = self.act(
                Step::Dm {
                    name: tpool.clone(),
                },
                &[
                    "dmsetup", "create", &tpool, "--uuid", &uuid, "--table", &table,
                ],
            )? {
                return refuse_dev(
                    "lvm_failed",
                    &format!("{vg}/{pool}"),
                    format!("thin pool {vg}/{pool} read_only: {}", o.why()),
                );
            }
            for t in thins.iter().filter(|t| field(t, "pool_lv") == pool) {
                let lv = field(t, "lv_name");
                let name = parse::dm_name(vg, &lv);
                let uuid = format!("LVM-{vguuid}{}", field(t, "lv_uuid").replace('-', ""));
                let table = format!(
                    "0 {} thin /dev/mapper/{tpool} {}",
                    field(t, "lv_size"),
                    field(t, "thin_id")
                );
                if let Err(o) = self.act(
                    Step::Dm { name: name.clone() },
                    &[
                        "dmsetup",
                        "create",
                        "--readonly",
                        &name,
                        "--uuid",
                        &uuid,
                        "--table",
                        &table,
                    ],
                )? {
                    return refuse_dev(
                        "lvm_failed",
                        &format!("{vg}/{lv}"),
                        format!("thin LV {vg}/{lv}: {}", o.why()),
                    );
                }
            }
        }
        let _ = self.cmd(&["dmsetup", "mknodes"]);
        Ok(())
    }

    // ZFS ------------------------------------------------------------------

    /// The pool member DEV's own ID, from its first label.
    fn zfs_vdev(&self, dev: &str) -> Option<String> {
        let b = self.h.read_dev(dev, 512 << 10)?;
        let c = crate::probe::zfs::probe(&crate::bytes::MemSource(b))?;
        c.details.build().get_str("vdev_guid").map(str::to_string)
    }

    #[allow(clippy::too_many_lines)]
    fn zfs_layer(&mut self) -> R<()> {
        let members: Vec<String> = self
            .devs
            .iter()
            .filter(|d| d.fstype == "zfs_member")
            .map(|d| d.name.clone())
            .collect();
        if members.is_empty() {
            return Ok(());
        }
        // `zpool import` takes one of two devices with one label, and says
        // nothing.  (A disk's label may be its last partition's too.)
        let mut seen: Vec<(&String, String)> = Vec::new();
        for m in &members {
            let Some(id) = self.zfs_vdev(m) else {
                continue;
            };
            let on = |a: &str, b: &String| self.dev(a).is_some_and(|d| d.children.contains(b));
            if let Some((a, _)) = seen
                .iter()
                .find(|(a, i)| *i == id && !on(a, m) && !on(m, a))
            {
                return Err(self.twice("pool_import_failed", a, m, "ZFS pool member"));
            }
            seen.push((m, id));
        }
        let mut dargs: Vec<&str> = Vec::new();
        for m in &members {
            dargs.extend(["-d", m.as_str()]);
        }
        let mut argv = vec!["zpool", "import"];
        argv.extend(&dargs);
        let scan = self.cmd(&argv);
        let pools = parse::import_scan(&scan.stdout);
        if pools.is_empty() {
            return refuse_dev(
                "pool_import_failed",
                &members.join(" "),
                format!(
                    "zpool import finds no pool on {} ({})",
                    members.join(" "),
                    scan.why()
                ),
            );
        }
        // The pools imported here already: never this open's to export.
        let here = self.must("pool_import_failed", &["zpool", "list", "-H", "-o", "name"])?;
        for (i, p) in pools.iter().enumerate() {
            // Both go into zpool's argv, the name into a path under /run
            // too: a pool's ID is a number, and it is what is imported.
            if !crate::sys::safe_pool_name(&p.name) {
                return refuse_dev(
                    "name_unsafe",
                    &p.name,
                    format!("pool {:?} isn't a name ZFS makes", p.name),
                );
            }
            if !crate::sys::is_pool_id(&p.id) {
                return refuse_dev(
                    "name_unsafe",
                    &p.name,
                    format!("pool {}'s ID {:?} isn't a number", p.name, p.id),
                );
            }
            if here.lines().any(|n| n == p.name) {
                return refuse_dev(
                    "pool_import_failed",
                    &p.name,
                    format!(
                        "a pool named {0} is imported on this system already, so the disks' {0} can't be: export that one first (`zpool export`), or start from a rescue system without it",
                        p.name
                    ),
                );
            }
            if pools[..i].iter().any(|q| q.name == p.name) {
                return refuse_dev(
                    "pool_import_failed",
                    &p.name,
                    format!("two pools here are named {}", p.name),
                );
            }
            if !matches!(p.state.as_str(), "ONLINE" | "DEGRADED") {
                return refuse_dev(
                    "pool_import_failed",
                    &p.name,
                    format!("pool {} is {}: {}", p.name, p.state, p.said),
                );
            }
        }
        for p in &pools {
            let alt = self.o.altroot.clone();
            let mut argv = vec![
                "zpool",
                "import",
                "-f",
                "-N",
                "-o",
                "readonly=on",
                "-R",
                alt.as_str(),
            ];
            argv.extend(&dargs);
            argv.push(&p.id);
            if let Err(o) = self.act(
                Step::Pool {
                    pool: p.name.clone(),
                    id: p.id.clone(),
                },
                &argv,
            )? {
                return refuse_dev(
                    "pool_import_failed",
                    &p.name,
                    format!("pool {} won't import read-only: {}", p.name, o.why()),
                );
            }
            self.pools.push(p.name.clone());
            let ro = self.cmd(&["zpool", "get", "-H", "-o", "value", "readonly", &p.name]);
            if ro.stdout.trim() != "on" {
                return refuse_dev(
                    "not_read_only",
                    &p.name,
                    format!("pool {} isn't readonly=on", p.name),
                );
            }
            let health = self
                .cmd(&["zpool", "list", "-H", "-o", "health", &p.name])
                .stdout
                .trim()
                .to_string();
            if health != "ONLINE" {
                let st = self.cmd(&["zpool", "status", "-P", &p.name]);
                let vdevs: Vec<Value> = parse::status_not_online(&st.stdout, &p.name)
                    .into_iter()
                    .map(|(v, s)| Obj::new().set("vdev", v).set("state", s).build())
                    .collect();
                self.degraded.push(
                    Obj::new()
                        .set("kind", "zfs")
                        .set("name", p.name.as_str())
                        .set("health", health.as_str())
                        .set("vdevs", vdevs)
                        .build(),
                );
                self.note(format!(
                    "pool {} is {health}: imported read-only as it is; no resilver, scrub, clear or replace (D2)",
                    p.name
                ));
            }
            self.opened.push(
                Obj::new()
                    .set("kind", "pool")
                    .set("pool", p.name.as_str())
                    .set("id", p.id.as_str())
                    .set("health", health.as_str())
                    .build(),
            );
        }
        self.settle();
        self.keystores()?;
        self.zfs_keys()
    }

    /// Ubuntu's keystore: POOL/keystore, a zvol holding LUKS, opened
    /// read-only as keystore-POOL, its ext4 mounted `ro,noload` at
    /// /run/keystore/POOL, where the encryption roots' keylocation names it.
    fn keystores(&mut self) -> R<()> {
        for pool in self.pools.clone() {
            let ds = format!("{pool}/keystore");
            if !self
                .cmd(&["zfs", "list", "-H", "-o", "name", "-t", "volume", &ds])
                .ok()
            {
                continue;
            }
            let dev = format!("/dev/zvol/{ds}");
            for _ in 0..30 {
                if self.h.lexists(&dev) {
                    break;
                }
                self.settle();
                self.h.sleep(1);
            }
            if !self.h.lexists(&dev) {
                return refuse_dev("keystore_missing", &ds, format!("{ds} has no device {dev}"));
            }
            self.d5(&dev, "", &dev)?;
            let name = format!("keystore-{pool}");
            let key = self.luks_open(&dev, &name, &[ds.clone(), name.clone()])?;
            let dir = format!("/run/keystore/{pool}");
            self.h.mkdir(&dir).map_err(|e| Refusal {
                code: "mount_failed",
                text: format!("can't make {e}"),
                dev: None,
            })?;
            let mapper = format!("/dev/mapper/{name}");
            if let Err(o) = self.act(
                Step::Mount {
                    target: dir.clone(),
                },
                &["mount", "-t", "ext4", "-o", "ro,noload", &mapper, &dir],
            )? {
                return refuse_dev(
                    "mount_failed",
                    &mapper,
                    format!("{pool}'s keystore won't mount: {}", o.why()),
                );
            }
            self.opened.push(
                Obj::new()
                    .set("kind", "keystore")
                    .set("pool", pool.as_str())
                    .set("name", name.as_str())
                    .set("mounted", dir.as_str())
                    .set("key", key)
                    .build(),
            );
        }
        Ok(())
    }

    /// DS's property PROP, whole, whatever text it holds.
    fn zfs_value(&self, prop: &str, ds: &str) -> R<String> {
        let v = self.must("zfs_failed", &["zfs", "get", "-H", "-o", "value", prop, ds])?;
        Ok(v.strip_suffix('\n').unwrap_or(&v).to_string())
    }

    /// The pools' file systems, as `zfs list` has them: each one's name,
    /// its PLAIN columns and its FREE ones.  Those are free text, which
    /// whoever may set it on a dataset of his own (`zfs allow`) can make
    /// read as another's row (`crate::zfs_text`): so they are listed by
    /// themselves and told by the names, and what can't be told so is asked
    /// for alone.
    fn zfs_rows(&self, plain: &[&str], free: &[&str]) -> R<Vec<Vec<String>>> {
        let list = |cols: &[&str]| {
            let cols = format!("name,{}", cols.join(","));
            let mut argv = vec!["zfs", "list", "-r", "-H", "-o", &cols, "-t", "filesystem"];
            argv.extend(self.pools.iter().map(String::as_str));
            self.must("zfs_failed", &argv)
        };
        let mut rows = parse::tab_rows(&list(plain)?);
        rows.retain(|r| r.len() == plain.len() + 1);
        let names: Vec<String> = rows.iter().map(|r| r[0].clone()).collect();
        let text = list(free)?;
        let recs = zfs_text::records(&text, &names, 1);
        for ((row, name), rec) in rows.iter_mut().zip(&names).zip(recs) {
            let told = rec
                .map(|r| r.split('\t').map(str::to_string).collect::<Vec<_>>())
                .filter(|v| v.len() == free.len());
            row.extend(match told {
                Some(v) => v,
                None => free.iter().map(|c| self.zfs_value(c, name)).collect::<R<_>>()?,
            });
        }
        Ok(rows)
    }

    fn zfs_keys(&mut self) -> R<()> {
        let mut argv = vec![
            "zfs",
            "get",
            "-r",
            "-H",
            "-p",
            "-o",
            "name,property,value",
            "encryptionroot,keystatus",
            "-t",
            "filesystem,volume",
        ];
        let pools = self.pools.clone();
        argv.extend(pools.iter().map(String::as_str));
        let props = parse::zfs_get(&self.must("zfs_failed", &argv)?);
        for (ds, m) in props {
            let g = |k: &str| m.get(k).cloned().unwrap_or_default();
            if g("encryptionroot") != ds || g("keystatus") != "unavailable" {
                continue;
            }
            // (Free text: asked for alone, not among the others.)
            let kl = self.zfs_value("keylocation", &ds)?;
            let key = if let Some(path) = kl
                .strip_prefix("file://")
                .filter(|p| p.starts_with("/run/keystore/") && self.h.lexists(p))
            {
                let o = self.cmd(&["zfs", "load-key", &ds]);
                if !o.ok() {
                    return refuse_dev(
                        "no_key",
                        &ds,
                        format!("{ds}'s key in {path} doesn't load: {}", o.why()),
                    );
                }
                path.to_string()
            } else {
                if self.o.keys.is_empty() {
                    return refuse_dev(
                        "no_key",
                        &ds,
                        format!("ZFS {ds} is encrypted and needs a key: give --key-file {ds}=FILE"),
                    );
                }
                let mut got = None;
                let mut why = String::new();
                for i in self.key_order(std::slice::from_ref(&ds)) {
                    let (kn, file) = &self.o.keys[i];
                    let o = self.cmd(&["zfs", "load-key", "-L", &format!("file://{file}"), &ds]);
                    if o.ok() {
                        got = Some((i, kn.clone()));
                        break;
                    }
                    why = o.why();
                }
                let Some((i, kn)) = got else {
                    return refuse_dev(
                        "no_key",
                        &ds,
                        format!("no key file given opens ZFS {ds} (the last try: {why})"),
                    );
                };
                self.last_key = Some(i);
                kn
            };
            self.opened.push(
                Obj::new()
                    .set("kind", "zfs_key")
                    .set("dataset", ds.as_str())
                    .set("key", key)
                    .build(),
            );
        }
        Ok(())
    }

    // btrfs and D3 -----------------------------------------------------------

    /// The seed devices the btrfs on M is built on, as its chunk tree has
    /// them: each one's ID in it and the UUID of the btrfs it is of.  Read
    /// from the tree's root block: `-t chunk` opens the other trees too,
    /// which may be on a seed that isn't here, and then shows nothing.  Only
    /// MEMBERS (device, UUID) are looked at (`--noscan`).
    fn btrfs_seeds(&self, m: &str, members: &[(String, String)]) -> Vec<(u64, String)> {
        let (tree, id) = self.btrfs_chunk_tree(m, members);
        parse::btrfs_seed_devs(&tree, id)
    }

    /// The chunk tree itself, "" where it can't be read, and M's own ID.
    fn btrfs_chunk_tree(&self, m: &str, members: &[(String, String)]) -> (String, Option<u64>) {
        let dump = self.cmd(&["btrfs", "inspect-internal", "dump-super", m]);
        let Some(root) = parse::btrfs_chunk_root(&dump.stdout) else {
            return (String::new(), None);
        };
        let mut argv = vec!["btrfs", "inspect-internal", "dump-tree", "--noscan"];
        argv.extend(["--follow", "-b", root, m]);
        argv.extend(members.iter().map(|x| x.0.as_str()).filter(|x| *x != m));
        (self.cmd(&argv).stdout, parse::btrfs_devid(&dump.stdout))
    }

    /// With a seed device among MEMBERS (device, UUID): each device that its
    /// btrfs's newest one, by GENERATIONS, has no more in its chunk tree.
    /// One that was taken out of a btrfs and is back keeps its superblock;
    /// the kernel goes by the newest, and passes it over.
    fn btrfs_taken_out(
        &self,
        members: &[(String, String)],
        generations: &BTreeMap<String, u64>,
    ) -> Vec<String> {
        let mut out = Vec::new();
        for (m, uuid) in members {
            let its = members.iter().filter(|x| x.1 == *uuid);
            let newest = its.max_by_key(|x| generations.get(&x.0));
            let Some((new, _)) = newest.filter(|x| generations.get(&x.0) > generations.get(m))
            else {
                continue;
            };
            let (tree, _) = self.btrfs_chunk_tree(new, members);
            let devs = parse::btrfs_chunk_devs(&tree);
            let dump = self.cmd(&["btrfs", "inspect-internal", "dump-super", m]);
            let id = parse::btrfs_devid(&dump.stdout);
            if !devs.is_empty() && id.is_some_and(|i| devs.iter().all(|d| d.0 != i)) {
                out.push(m.clone());
            }
        }
        out
    }

    /// The first of ON, seed devices that the btrfs on M is built on, that
    /// is no longer as M's chunk tree has it, its btrfs and what was done to
    /// it.  The kernel mounts M's only on a seed with the flag of one and the
    /// generation it had.
    fn changed_seed(
        &self,
        m: &str,
        on: &[String],
        members: &[(String, String)],
    ) -> Option<(String, String, &'static str)> {
        if on.is_empty() {
            return None;
        }
        let generations = parse::btrfs_dev_generations(&self.btrfs_chunk_tree(m, members).0);
        on.iter().find_map(|s| {
            let now = self
                .cmd(&["btrfs", "inspect-internal", "dump-super", s])
                .stdout;
            let id = parse::btrfs_devid(&now);
            let had = generations.iter().find(|g| Some(g.0) == id).map(|g| g.1);
            let has = parse::btrfs_generation(&now);
            let why = if parse::btrfs_flags(&now).is_some() && !parse::btrfs_seeding(&now) {
                "it is no seed any more"
            } else if had.is_some() && has.is_some() && had != has {
                "it was written to"
            } else {
                return None;
            };
            let of = members.iter().find(|x| x.0 == *s)?.1.clone();
            Some((s.clone(), of, why))
        })
    }

    /// Whether D is a device of the btrfs UUID, one of its seeds or its own.
    fn of_btrfs(&self, d: &Dev, uuid: &str) -> bool {
        d.uuid == uuid
            || self
                .btrfs
                .iter()
                .any(|f| f.uuid == uuid && f.seeds.contains(&d.name))
    }

    /// Whether another btrfs that was opened is built on D's.
    fn is_seed(&self, d: &Dev) -> bool {
        self.btrfs.iter().any(|f| f.seeds.contains(&d.name))
    }

    /// Why D, which FSTAB mounts at FILE, can't be mounted there, and what
    /// to do, where it is a seed device that another btrfs here is built on:
    /// the kernel takes one of the two at a time.  ROOT and FSTAB say
    /// whether the installed system uses the other.
    fn seed_line(&self, d: &Dev, file: &str, root: &Root, fstab: &str) -> Option<(String, String)> {
        let f = self.btrfs.iter().find(|f| f.seeds.contains(&d.name))?;
        let its = |u: &str| u.eq_ignore_ascii_case(&f.uuid);
        let used = matches!(&root.at, RootAt::Btrfs { uuid, .. } if its(uuid))
            || crate::mounts::parse_fstab(fstab)
                .iter()
                .any(|e| self.resolve_spec(&e.spec).is_some_and(|x| its(&x.uuid)));
        let way = if used {
            "take that line out of fstab in the installed system".to_string()
        } else {
            format!(
                "leave the disk of btrfs {} out (--disk with the others only), or disconnect it",
                f.uuid
            )
        };
        Some((
            format!(
                "fstab: {file} is btrfs {} ({}), the seed device that btrfs {} ({}) is built on, and Linux mounts only one of the two at a time",
                d.uuid,
                d.name,
                f.uuid,
                f.members.join(", ")
            ),
            way,
        ))
    }

    fn btrfs_layer(&mut self) -> R<()> {
        let members: Vec<(String, String)> = self
            .devs
            .iter()
            .filter(|d| d.fstype == "btrfs")
            .map(|d| (d.name.clone(), d.uuid.clone()))
            .collect();
        if members.is_empty() {
            return Ok(());
        }
        // The kernel takes one of two devices with one ID, whichever: looked
        // at before it is told of them.
        let mut supers: Vec<(&String, &String, Option<u64>, crate::rolog::BtrfsSuper)> = Vec::new();
        let mut marked = Vec::new();
        let mut generations: BTreeMap<String, u64> = BTreeMap::new();
        for (m, uuid) in &members {
            let out = self.cmd(&["btrfs", "inspect-internal", "dump-super", m]);
            let Some(sb) = crate::rolog::parse_dump_super(&out.stdout) else {
                return refuse_dev(
                    "log_unknown",
                    m,
                    format!("{m}'s btrfs superblock can't be read: {}", out.why()),
                );
            };
            if parse::btrfs_seeding(&out.stdout) {
                marked.push(m.clone());
            }
            generations.extend(parse::btrfs_generation(&out.stdout).map(|g| (m.clone(), g)));
            let id = parse::btrfs_devid(&out.stdout);
            if let Some((a, _, i, _)) = supers
                .iter()
                .find(|(_, _, i, s)| s.fsid == sb.fsid && (*i == id || i.is_none() || id.is_none()))
            {
                if i.is_none() || id.is_none() {
                    return refuse_dev(
                        "btrfs_copies",
                        m,
                        format!(
                            "{a} and {m} are both of btrfs {uuid}, and which of its devices each is can't be read from their superblocks, so one may be a copy of the other: not opened; if one is, disconnect it and try again"
                        ),
                    );
                }
                let what = format!("device of btrfs {uuid}");
                return Err(self.twice("btrfs_copies", a, m, &what));
            }
            supers.push((m, uuid, id, sb));
        }
        if let Err(o) = self.act(Step::BtrfsScan, &["btrfs", "device", "scan", "--forget"])? {
            return refuse(
                "command_failed",
                format!("btrfs device scan --forget: {}", o.why()),
            );
        }
        for (m, _) in &members {
            self.must("command_failed", &["btrfs", "device", "scan", m])?;
        }
        let taken_out = if marked.is_empty() {
            Vec::new()
        } else {
            self.btrfs_taken_out(&members, &generations)
        };
        supers.sort_by_key(|s| taken_out.contains(s.0));
        for (m, uuid, _, sb) in &supers {
            if sb.log_root != 0 {
                return refuse_dev(
                    "log_replay",
                    m,
                    format!(
                        "{m}'s btrfs has a log tree to replay (log_root {}): it wasn't shut down cleanly; boot the installed system and shut it down properly first",
                        sb.log_root
                    ),
                );
            }
            // (After its btrfs's others: that is there.)
            if taken_out.contains(m) {
                let its = self.btrfs.iter_mut().filter(|f| f.uuid == **uuid);
                its.for_each(|f| f.members.push((*m).clone()));
                continue;
            }
            let own = members.iter().filter(|x| x.1 == **uuid);
            let mut here = own.filter(|x| !taken_out.contains(&x.0)).count();
            let mut on = Vec::new();
            if sb.num_devices > here as u64 {
                // A seed device counts, under a UUID of its own.
                let part = |(i, u): &(u64, String)| {
                    supers
                        .iter()
                        .find(|(_, x, id, _)| *x == u && *id == Some(*i))
                        .map(|x| x.0.clone())
                };
                let seeds = self.btrfs_seeds(m, &members);
                on = seeds.iter().filter_map(part).collect();
                here += on.len();
                // If this btrfs is itself a seed of another one here, that
                // is the one the system mounts, and it counts them all.
                let mut built = (*m, *uuid, seeds);
                if on.len() < built.2.len() {
                    for (x, u) in &members {
                        let seeds = self.btrfs_seeds(x, &members);
                        if seeds.iter().any(|s| s.1 == *built.1) {
                            built = (x, u, seeds);
                        }
                    }
                }
                let (dev, fs, mut seeds) = built;
                seeds.retain(|s| part(s).is_none());
                if !seeds.is_empty() {
                    let ids: Vec<String> = seeds.iter().map(|s| s.0.to_string()).collect();
                    let named: Vec<String> = seeds
                        .iter()
                        .map(|(i, u)| format!("devid {i}, btrfs {u}"))
                        .collect();
                    let (a, them) = if seeds.len() == 1 {
                        ("a seed device that isn't here", "it")
                    } else {
                        ("seed devices that aren't here", "them")
                    };
                    return refuse_dev(
                        "btrfs_missing_device",
                        dev,
                        format!(
                            "btrfs {fs} is built on {a} ({}): not opened; connect {them} (and name the disk with --disk), or in the installed system take {them} out of that btrfs (btrfs device remove {} MOUNTPOINT), and try again",
                            named.join("; "),
                            ids.join(" ")
                        ),
                    );
                }
            }
            if let Some((seed, of, why)) = self.changed_seed(m, &on, &members) {
                return refuse_dev(
                    "btrfs_unhandled",
                    m,
                    format!(
                        "btrfs {uuid} ({m}) is built on the seed device {seed} (btrfs {of}), which was changed since ({why}), so Linux can't mount btrfs {uuid} any more: not opened; to open btrfs {of}, leave the disk of btrfs {uuid} out (--disk with the others only), or disconnect it, and try again"
                    ),
                );
            }
            if sb.num_devices > here as u64 {
                return refuse_dev(
                    "btrfs_missing_device",
                    m,
                    format!(
                        "btrfs {uuid} has {} devices and {here} are here: a degraded btrfs isn't opened yet (still open after S1)",
                        sb.num_devices
                    ),
                );
            }
            match self.btrfs.iter_mut().find(|f| f.uuid == **uuid) {
                Some(f) => f.members.push((*m).clone()),
                None => self.btrfs.push(BtrfsFs {
                    uuid: (*uuid).clone(),
                    members: vec![(*m).clone()],
                    seeds: on,
                    top: None,
                    subvols: Vec::new(),
                }),
            }
        }
        // A seed's files are those of the btrfs built on it, and the kernel
        // doesn't mount it beside that one.
        let seeds: Vec<String> = self.btrfs.iter().flat_map(|f| f.seeds.clone()).collect();
        self.btrfs
            .retain(|f| !f.members.iter().any(|m| seeds.contains(m)));
        for (i, f) in self.btrfs.iter().enumerate() {
            let on = |g: &&BtrfsFs| g.seeds.iter().any(|s| f.seeds.contains(s));
            if let Some(g) = self.btrfs[..i].iter().find(on) {
                return refuse_dev(
                    "btrfs_unhandled",
                    &f.members[0],
                    format!(
                        "btrfs {} ({}) and btrfs {} ({}) are built on one seed device ({}), and Linux mounts only one of them at a time: not opened; leave the disk of the one that the installed system doesn't use out (--disk with the others only), or disconnect it, and try again",
                        g.uuid,
                        g.members.join(", "),
                        f.uuid,
                        f.members.join(", "),
                        f.seeds.join(", ")
                    ),
                );
            }
        }
        for f in self.btrfs.clone() {
            if f.members.iter().any(|m| marked.contains(m)) {
                self.note(format!(
                    "WARNING: btrfs {} ({}) is a seed device, and no btrfs built on it is here: another disk may hold one, with newer files; what is backed up is the seed's own state (to back up the newer files, name that disk too, with --disk)",
                    f.uuid,
                    f.members.join(", ")
                ));
            }
        }
        self.opened.push(
            Obj::new()
                .set("kind", "btrfs_scan")
                .set(
                    "devs",
                    members.iter().map(|m| m.0.clone()).collect::<Vec<_>>(),
                )
                .build(),
        );
        Ok(())
    }

    /// D3: an ext3/4 journal or XFS log that needs replaying stops the run.
    fn d3(&mut self) -> R<()> {
        let devs: Vec<Dev> = self.devs.clone();
        for d in devs {
            match d.fstype.as_str() {
                "ext3" | "ext4" => {
                    let o = self.cmd(&["dumpe2fs", "-h", &d.name]);
                    match crate::rolog::parse_dumpe2fs(&o.stdout) {
                        Some(s) if s.dirty => {
                            return refuse_dev(
                                "log_replay",
                                &d.name,
                                format!(
                                    "{} ({}) wasn't shut down cleanly (its journal needs replaying); boot the installed system and shut it down properly first",
                                    d.name, d.fstype
                                ),
                            );
                        }
                        Some(_) => {}
                        None => {
                            return refuse_dev(
                                "log_unknown",
                                &d.name,
                                format!("{}'s superblock can't be read: {}", d.name, o.why()),
                            );
                        }
                    }
                }
                "xfs" => {
                    let o = self.cmd(&["xfs_logprint", "-t", &d.name]);
                    match crate::xfslog::parse_logprint(&o.stdout) {
                        Some(true) => {}
                        Some(false) => {
                            return refuse_dev(
                                "log_replay",
                                &d.name,
                                format!(
                                    "{}'s XFS log needs replaying; boot the installed system and shut it down properly first",
                                    d.name
                                ),
                            );
                        }
                        None => {
                            return refuse_dev(
                                "log_unknown",
                                &d.name,
                                format!(
                                    "xfs_logprint -t {} gave no log state ({})",
                                    d.name,
                                    o.why()
                                ),
                            );
                        }
                    }
                }
                _ => {}
            }
        }
        Ok(())
    }

    // the root ---------------------------------------------------------------

    /// A path under ROOT, through its symbolic links as the installed
    /// system would see them (an absolute link is ROOT's, never the host's).
    fn in_root(&self, root: &str, rel: &str) -> Option<String> {
        let mut parts: Vec<String> = Vec::new();
        let mut todo: Vec<String> = rel
            .split('/')
            .filter(|s| !s.is_empty())
            .rev()
            .map(str::to_string)
            .collect();
        let mut hops = 0;
        while let Some(c) = todo.pop() {
            match c.as_str() {
                "." => continue,
                ".." => {
                    parts.pop();
                    continue;
                }
                _ => {}
            }
            parts.push(c);
            let p = format!("{root}/{}", parts.join("/"));
            if let Some(t) = self.h.readlink(&p) {
                hops += 1;
                if hops > 16 {
                    return None;
                }
                parts.pop();
                if t.starts_with('/') {
                    parts.clear();
                }
                todo.extend(
                    t.split('/')
                        .filter(|s| !s.is_empty())
                        .rev()
                        .map(str::to_string),
                );
            }
        }
        Some(format!("{root}/{}", parts.join("/")))
    }

    /// The file REL under ROOT; the mounted installed system's, through its
    /// own layers where it has them (`deepin`).
    fn read_in(&self, root: &str, rel: &str) -> Option<String> {
        if root == self.o.altroot {
            if let Some(p) = self.view_path(rel) {
                return self.h.read(&p?);
            }
        }
        self.h.read(&self.in_root(root, rel)?)
    }

    fn is_root(&self, dir: &str) -> bool {
        let has = |rel: &str| self.in_root(dir, rel).is_some_and(|p| self.h.lexists(&p));
        has("etc/fstab") && (has("etc/os-release") || has("usr/lib/os-release"))
    }

    /// The Puppy frugal installs on the filesystem mounted at DIR: its root
    /// or a directory one or two levels down with the kernel, the initrd
    /// and a puppy sfs (`crate::puppy::is_frugal`), as paths from DIR ("" for
    /// DIR itself).  No link is followed.
    fn puppy_dirs(&self, dir: &str) -> Vec<String> {
        let mut out = Vec::new();
        if crate::puppy::is_frugal(&self.h.list(dir)) {
            out.push(String::new());
        }
        for a in self.h.list(dir) {
            let pa = format!("{dir}/{a}");
            if a == "lost+found" || !self.h.is_real_dir(&pa) {
                continue;
            }
            if crate::puppy::is_frugal(&self.h.list(&pa)) {
                out.push(format!("/{a}"));
            }
            for b in self.h.list(&pa) {
                let pb = format!("{pa}/{b}");
                if self.h.is_real_dir(&pb) && crate::puppy::is_frugal(&self.h.list(&pb)) {
                    out.push(format!("/{a}/{b}"));
                }
            }
        }
        out
    }

    fn os_of(&self, dir: &str) -> Value {
        let text = self
            .read_in(dir, "etc/os-release")
            .or_else(|| self.read_in(dir, "usr/lib/os-release"))
            .unwrap_or_default();
        let os = crate::osrel::parse(&text);
        Obj::new()
            .set("id", os.get("ID"))
            .set("version_id", os.get("VERSION_ID"))
            .set("pretty_name", os.get("PRETTY_NAME"))
            .build()
    }

    fn probe_dir(&self) -> String {
        format!("{}/probe", self.o.work)
    }

    /// Mounts DEV at DIR with ARGV's options, runs F on it, unmounts.
    fn probe<T>(&mut self, argv: &[&str], dir: &str, f: impl FnOnce(&Self) -> T) -> R<Option<T>> {
        let step = Step::Mount {
            target: dir.to_string(),
        };
        if self.act(step.clone(), argv)?.is_err() {
            return Ok(None);
        }
        let v = f(self);
        close::release(self.h, &[dir.to_string()]);
        if let Err(e) = close::undo(self.h, &step) {
            return refuse("close_failed", e);
        }
        self.unrecord(&step);
        Ok(Some(v))
    }

    /// The datasets to look for the root in: each pool's bootfs, else those
    /// mounted at /.  And the pools whose bootfs can't be read, with why:
    /// each dataset of theirs that it may name is among the first.
    fn zfs_root_candidates(&self) -> R<(Vec<String>, Unread)> {
        let mut c = Vec::new();
        let mut unread = Vec::new();
        for p in &self.pools {
            let o = self.cmd(&["zpool", "get", "-H", "-o", "value", "bootfs", p]);
            if !o.ok() {
                unread.push((p.clone(), o.why()));
                continue;
            }
            let b = o.stdout.trim().to_string();
            if !b.is_empty() && b != "-" {
                c.push(b);
            }
        }
        if self.pools.is_empty() || (!c.is_empty() && unread.is_empty()) {
            return Ok((c, unread));
        }
        let named = !c.is_empty();
        let rows = self.zfs_rows(&["canmount"], &["mountpoint", crate::zfs_be::ZBM_ACTIVE])?;
        let mut on = Vec::new();
        let mut maybe = Vec::new();
        for r in &rows {
            let [ds, cm, mp, act] = r.as_slice() else {
                continue;
            };
            let at_root = mp == "/" || crate::mounts::mount_point(mp) == self.o.altroot;
            let pool = ds.split('/').next().unwrap_or_default();
            if unread.iter().any(|(p, _)| p == pool) {
                if (at_root || mp == "legacy") && cm != "off" {
                    maybe.push(ds.clone());
                }
            } else if !named && at_root && cm != "off" && act != "off" {
                c.push(ds.clone());
                if cm == "on" {
                    on.push(ds.clone());
                }
            }
        }
        // Several boot environments and no bootfs: the one that mounts at
        // boot (canmount=on), the others being noauto.
        let mut c = if on.is_empty() { c } else { on };
        c.extend(maybe);
        Ok((c, unread))
    }

    fn zfs_mount_argv<'s>(ds: &'s str, legacy: bool, at: &'s str) -> Vec<&'s str> {
        if legacy {
            vec!["mount", "-t", "zfs", "-o", "ro", ds, at]
        } else {
            vec!["zfs", "mount", ds]
        }
    }

    #[allow(clippy::too_many_lines)]
    fn find_root(&mut self) -> R<Root> {
        let mut cands: Vec<(Root, String)> = Vec::new();
        let alt = self.o.altroot.clone();
        let (datasets, unread) = self.zfs_root_candidates()?;
        for ds in datasets {
            let got = self.cmd(&["zfs", "get", "-H", "-o", "value", "mountpoint", &ds]);
            let mp = got.stdout.trim();
            // zfs mount would leave the altroot (`safe_target` sees to the
            // other datasets).
            if mp.split('/').any(|c| c == "..") {
                self.note(format!(
                    "ZFS {ds}'s mount point {mp} has a .. part: not mounted to look"
                ));
                continue;
            }
            let legacy = mp == "legacy";
            let argv: Vec<String> = Self::zfs_mount_argv(&ds, legacy, &alt)
                .iter()
                .map(ToString::to_string)
                .collect();
            let a: Vec<&str> = argv.iter().map(String::as_str).collect();
            match self.probe(&a, &alt, |s| s.is_root(&alt))? {
                Some(true) => cands.push((
                    Root {
                        at: RootAt::Zfs {
                            dataset: ds.clone(),
                            legacy,
                        },
                        abroot: None,
                        deepin: false,
                    },
                    String::new(),
                )),
                Some(false) => self.note(format!(
                    "ZFS {ds} has no /etc/fstab and os-release: not the installed system"
                )),
                None => self.note(format!("ZFS {ds} won't mount to look")),
            }
        }
        for (pool, why) in unread {
            let roots: Vec<&str> = cands
                .iter()
                .filter_map(|(r, _)| match &r.at {
                    RootAt::Zfs { dataset, .. } => Some(dataset.as_str()),
                    _ => None,
                })
                .filter(|d| d.split('/').next() == Some(pool.as_str()))
                .collect();
            let text = format!("pool {pool}'s bootfs can't be read ({why})");
            if roots.len() > 1 {
                return refuse_dev(
                    "command_failed",
                    &pool,
                    format!(
                        "{text}, and it says which of its installed systems boots ({}); see {}",
                        roots.join(", "),
                        super::LOG
                    ),
                );
            }
            self.note(text);
        }
        let mut unlisted: Vec<String> = Vec::new();
        for i in 0..self.btrfs.len() {
            let (uuid, dev) = (self.btrfs[i].uuid.clone(), self.btrfs[i].members[0].clone());
            let top = format!("{}/top-{uuid}", self.o.work);
            self.h.mkdir(&top).map_err(|e| Refusal {
                code: "mount_failed",
                text: format!("can't make {e}"),
                dev: None,
            })?;
            if !is_mounted(self.h, &top) {
                if let Err(o) = self.act(
                    Step::Mount {
                        target: top.clone(),
                    },
                    &[
                        "mount",
                        "-t",
                        "btrfs",
                        "-o",
                        "ro,rescue=nologreplay,subvolid=5",
                        &dev,
                        &top,
                    ],
                )? {
                    return refuse_dev(
                        "mount_failed",
                        &dev,
                        format!("{dev}'s btrfs top level won't mount read-only: {}", o.why()),
                    );
                }
            }
            let o = self.cmd(&["btrfs", "subvolume", "get-default", &top]);
            let def = if o.ok() {
                parse::get_default(&o.stdout).ok_or_else(|| {
                    format!("it says {:?}", o.stdout.lines().next().unwrap_or_default())
                })
            } else {
                Err(o.why())
            };
            // The filesystem's label: ABRoot's two roots (vos-a, vos-b) are
            // btrfs on Vanilla OS's thin LVs (vanilla3).
            let label = self
                .devs
                .iter()
                .find(|d| d.name == dev)
                .map(|d| d.label.clone())
                .unwrap_or_default();
            let o = self.cmd(&["btrfs", "subvolume", "list", "-q", &top]);
            if !o.ok() {
                let text = format!("{dev}'s btrfs subvolumes can't be listed ({})", o.why());
                if self.is_root(&top) {
                    return refuse_dev(
                        "command_failed",
                        &dev,
                        format!(
                            "{text}: its top level holds an installed system, and whether another one does isn't known; see {}",
                            super::LOG
                        ),
                    );
                }
                if !self.o.allow_uncovered {
                    return refuse(
                        "uncovered",
                        format!(
                            "{text}, so those that wouldn't be backed up can't be named, nor an installed system found in one (--allow-uncovered goes on without); see {}",
                            super::LOG
                        ),
                    );
                }
                self.note(format!("{text}: those that aren't backed up aren't named, and an installed system in one isn't found"));
                unlisted.push(text);
            }
            let list = if o.ok() {
                parse::subvol_list(&o.stdout)
            } else {
                Vec::new()
            };
            self.btrfs[i].top = Some(top.clone());
            self.btrfs[i].subvols.clone_from(&list);
            let picked = match def {
                Ok(d) => self.btrfs_root_subvols(&uuid, &top, d, &list)?,
                Err(why) => self.btrfs_roots_any_default(&dev, &uuid, &top, &why, &list)?,
            };
            for (id, path) in picked {
                cands.push((
                    Root {
                        at: RootAt::Btrfs {
                            dev: dev.clone(),
                            uuid: uuid.clone(),
                            id,
                            path,
                        },
                        abroot: None,
                        deepin: false,
                    },
                    label.clone(),
                ));
            }
        }
        let probe = self.probe_dir();
        let plain: Vec<Dev> = self
            .devs
            .iter()
            .filter(|d| ROOT_TYPES.contains(&d.fstype.as_str()))
            .cloned()
            .collect();
        if !plain.is_empty() {
            self.h.mkdir(&probe).map_err(|e| Refusal {
                code: "mount_failed",
                text: format!("can't make {e}"),
                dev: None,
            })?;
        }
        let mut frugal: Vec<String> = Vec::new();
        let mut easyos: Vec<String> = Vec::new();
        for d in plain {
            let opts = parse::clean_options(&d.fstype);
            match self.probe(
                &["mount", "-t", &d.fstype, "-o", opts, &d.name, &probe],
                &probe,
                |s| {
                    (
                        s.is_root(&probe) || s.is_deepin_root(&probe),
                        s.is_deepin_root(&probe),
                        s.puppy_dirs(&probe),
                        crate::easyos::is_wkg_dir(&s.h.list(&format!("{probe}/easyos"))),
                    )
                },
            )? {
                Some((false, _, dirs, wkg)) => {
                    frugal.extend(
                        dirs.into_iter()
                            .map(|x| format!("{}:{}", d.name, if x.is_empty() { "/" } else { &x })),
                    );
                    if wkg {
                        easyos.push(format!("{}:/easyos", d.name));
                    }
                }
                Some((true, deepin, _, _)) => cands.push((
                    Root {
                        at: RootAt::Dev {
                            dev: d.name.clone(),
                            fstype: d.fstype.clone(),
                        },
                        abroot: None,
                        deepin,
                    },
                    d.label.clone(),
                )),
                None => self.note(format!("{} ({}) won't mount to look", d.name, d.fstype)),
            }
        }
        let labels: Vec<&str> = cands.iter().map(|c| c.1.as_str()).collect();
        if cands.len() == 2 && labels.contains(&"vos-a") && labels.contains(&"vos-b") {
            let present = self.abroot_present()?;
            let (mut r, _) = cands
                .into_iter()
                .find(|c| c.1 == present)
                .ok_or_else(|| Refusal {
                    code: "no_root",
                    text: "ABRoot: the present root isn't among the two".into(),
                    dev: None,
                })?;
            r.abroot = Some(present);
            return self.on_no_half(r);
        }
        // ZimaOS (crate::zimaos): its `/` is a squashfs slot, its /etc an
        // overlay on p7; no installed root to open, read offline instead.
        // Its fixed PARTUUIDs are conclusive, so it is told before EasyOS's
        // working dir and Puppy's frugal install (an easyos/ dir on p7 or p8
        // doesn't make it EasyOS); those two have no such GUIDs.
        let zima: Vec<&str> = self
            .devs
            .iter()
            .filter(|d| crate::zimaos::GUIDS.contains(&d.partuuid.to_ascii_lowercase().as_str()))
            .map(|d| d.name.as_str())
            .collect();
        if cands.is_empty() && !zima.is_empty() {
            return refuse(
                "zimaos",
                format!(
                    "ZimaOS ({}), not an installed root: its / is a read-only squashfs slot and its /etc an overlay, so there is no / to open or to run the dump in; `bko-holt dump --disk DISK` reads it offline (p1-p7 raw, casaos-data's files)",
                    zima.join(", ")
                ),
            );
        }
        // EasyOS's working partition (crate::easyos): likewise files on a
        // partition, no installed root.
        if cands.is_empty() && !easyos.is_empty() {
            return refuse(
                "easyos_wkg",
                format!(
                    "EasyOS's working partition ({}), not an installed root: there is no / to open or to run the dump in; `bko-holt dump --disk DISK` reads it offline (the working partition and the FAT, each mounted read-only as its backup source says), and the backup is of those two partitions",
                    easyos.join(", ")
                ),
            );
        }
        // Puppy's frugal install (crate::puppy): files on a partition, no
        // installed root to mount or chroot into, and no fstab.
        if cands.is_empty() && !frugal.is_empty() {
            return refuse(
                "puppy_frugal",
                format!(
                    "a Puppy Linux frugal install ({}), not an installed root: there is no / to open or to run the dump in; `bko-holt dump --disk DISK` reads it offline (the frugal install's ext4 and the ESP, each mounted read-only as its backup source says), and the backup is of those two partitions",
                    frugal.join(", ")
                ),
            );
        }
        match cands.len() {
            1 => self.on_no_half(cands.remove(0).0),
            0 if !unlisted.is_empty() => refuse(
                "command_failed",
                format!(
                    "no installed system found, and {}; see {}",
                    unlisted.join("; "),
                    super::LOG
                ),
            ),
            0 => refuse(
                "no_root",
                "no installed system here: no filesystem on the internal disks has /etc/fstab and an os-release",
            ),
            _ => {
                let devs: Vec<&Dev> = cands
                    .iter()
                    .filter_map(|c| match &c.0.at {
                        RootAt::Dev { dev, .. } => self.dev(dev),
                        _ => None,
                    })
                    .collect();
                let twice = devs.iter().enumerate().find_map(|(i, b)| {
                    let a = devs[..i]
                        .iter()
                        .find(|a| !a.uuid.is_empty() && a.uuid == b.uuid)?;
                    let way = match self.pair(&a.name, &b.name) {
                        Pair::Lvs(_) => LV_ADVICE.to_string(),
                        Pair::OneDisk(_) => "remove the copy, and try again".into(),
                        Pair::Halves(words) => words.way,
                        _ => "open only one of the two disks (--disk), or disconnect the other"
                            .into(),
                    };
                    Some(format!(
                        "; {} has {}'s UUID ({}): {way}",
                        b.name,
                        a.name,
                        self.copy_words(&a.name, &b.name)
                    ))
                });
                // (A disk that left its array may have a system of its own.)
                let twice = twice.or_else(|| {
                    let on: Vec<&Dev> = (cands.iter())
                        .filter_map(|c| match &c.0.at {
                            RootAt::Dev { dev, .. } | RootAt::Btrfs { dev, .. } => {
                                self.disk_of(dev)
                            }
                            RootAt::Zfs { .. } => None,
                        })
                        .collect();
                    let words = (on.iter().enumerate())
                        .find_map(|(i, b)| on[..i].iter().find_map(|a| self.own_halves(a, b)))?;
                    Some(format!("; {}: {}", words.why, words.way))
                });
                refuse(
                    "two_roots",
                    format!(
                        "want one installed system, found {}: {}{}",
                        cands.len(),
                        cands
                            .iter()
                            .map(|c| root_words(&c.0))
                            .collect::<Vec<_>>()
                            .join(", "),
                        twice.unwrap_or_default()
                    ),
                )
            }
        }
    }

    /// `btrfs_root_subvols` of DEV when its default subvolume can't be read
    /// (WHY): refused when that decides which subvolume is the root, so when
    /// not every one it could be gives the same.
    fn btrfs_roots_any_default(
        &mut self,
        dev: &str,
        uuid: &str,
        top: &str,
        why: &str,
        list: &[parse::Subvol],
    ) -> R<Vec<(u64, String)>> {
        // 0: one that holds no root.
        let mut ids = vec![0];
        if self.is_root(top) {
            ids.push(5);
        }
        ids.extend(
            list.iter()
                .filter(|s| self.is_root(&format!("{top}/{}", s.path)))
                .map(|s| s.id),
        );
        let text = format!("{dev}'s default btrfs subvolume can't be read ({why})");
        let notes = self.notes.len();
        let mut all = Vec::new();
        for id in ids {
            self.notes.truncate(notes);
            all.push(self.btrfs_root_subvols(uuid, top, id, list));
        }
        all.dedup();
        if all.len() > 1 {
            return refuse_dev(
                "command_failed",
                dev,
                format!(
                    "{text}, and it decides which of its subvolumes is the installed system; see {}",
                    super::LOG
                ),
            );
        }
        self.note(text);
        all.remove(0)
    }

    /// The subvolumes (ID, path) of the btrfs UUID, its top level mounted
    /// at TOP, that hold the installed root.  What boots is the subvolume
    /// the kernel command line's `rootflags=subvol=` or `subvolid=` names,
    /// else the default subvolume (btrfs(5): `subvol=` overrides the
    /// default).  A rolled-back root (Timeshift's restore, `mv @ @.old;
    /// btrfs subvolume snapshot SNAP @`, `snapper rollback`) is a snapshot,
    /// and the default may be one that doesn't boot, so:
    /// - the root-holding subvolumes the boot entries name (grub.cfg and
    ///   loader entries on the root and its /boot, /efi, /boot/efi,
    ///   /etc/kernel/cmdline, grub's defaults; a line whose `root=` is
    ///   another filesystem left out): one is the root; several are two
    ///   installed systems when two of them aren't snapshots, else the
    ///   default among them (openSUSE's loader entries, one a snapshot),
    ///   else refused;
    /// - none named: the default subvolume when it holds a root, else
    ///   each non-snapshot one (a root inside another being its content),
    ///   refused when the one's fstab mounts / from another root-holding
    ///   subvolume (which of the two boots can't be told).
    ///
    /// The command lines are read from that pick, else (no pick: an
    /// old root deleted after a rollback) from every root-holding one.
    #[allow(clippy::too_many_lines)]
    fn btrfs_root_subvols(
        &mut self,
        uuid: &str,
        top: &str,
        def: u64,
        list: &[parse::Subvol],
    ) -> R<Vec<(u64, String)>> {
        let at = |p: &str| {
            if p.is_empty() {
                top.to_string()
            } else {
                format!("{top}/{p}")
            }
        };
        // (ID, path, a snapshot) of each subvolume holding a root, the top
        // level's own (5, "") included.
        let mut roots: Vec<(u64, String, bool)> = Vec::new();
        if self.is_root(top) {
            roots.push((5, String::new(), false));
        }
        for s in list {
            if self.is_root(&at(&s.path)) {
                roots.push((s.id, s.path.clone(), s.parent_uuid != "-"));
            }
        }
        let words = |p: &str| {
            if p.is_empty() {
                "the top level".to_string()
            } else {
                p.to_string()
            }
        };
        let pick: Vec<(u64, String)> = if let Some(d) = roots.iter().find(|r| r.0 == def) {
            vec![(d.0, d.1.clone())]
        } else {
            let found: Vec<&(u64, String, bool)> =
                roots.iter().filter(|r| r.0 != 5 && !r.2).collect();
            // A root inside another (an nspawn machine under
            // @/var/lib/machines, a container's base layer) is that
            // system's content, not a second installed system.
            found
                .iter()
                .filter(|s| {
                    !found
                        .iter()
                        .any(|o| o.1 != s.1 && s.1.starts_with(&format!("{}/", o.1)))
                })
                .map(|s| (s.0, s.1.clone()))
                .collect()
        };
        let from: Vec<String> = if pick.is_empty() {
            roots.iter().map(|r| r.1.clone()).collect()
        } else {
            pick.iter().map(|r| r.1.clone()).collect()
        };
        let (mut texts, mut limine) = (Vec::new(), Vec::new());
        let mut seen = BTreeSet::new();
        for p in &from {
            let dir = at(p);
            texts.extend(self.own_boot_texts(&dir));
            limine.extend(self.limine_texts(&dir, "boot/"));
            let (more, its) = self.boot_texts_in(&dir, &mut seen)?;
            texts.extend(more);
            limine.extend(its);
        }
        let fstabs = from
            .iter()
            .filter_map(|p| self.read_in(&at(p), "etc/fstab"));
        let slash = fstabs
            .flat_map(|t| crate::mounts::parse_fstab(&t))
            .filter(|e| e.file == "/")
            .map(|e| e.spec)
            .collect::<Vec<_>>();
        let lines = texts.iter().chain(&limine);
        if let Some(text) = self.seed_boots(uuid, lines, &slash) {
            return refuse("two_roots", text);
        }
        let mut named: Vec<(u64, String, bool)> = Vec::new();
        let mut rootless: BTreeSet<String> = BTreeSet::new();
        for b in texts.iter().flat_map(|t| parse::cmdline_root_subvols(t)) {
            // root= on another filesystem: that line boots another system.
            if b.root
                .as_deref()
                .and_then(|r| self.resolve_spec(r))
                .is_some_and(|d| !d.uuid.eq_ignore_ascii_case(uuid))
            {
                continue;
            }
            let hit = roots.iter().find(|r| match (b.subvolid, &b.subvol) {
                (Some(id), _) => r.0 == id,
                (None, Some(p)) => r.1 == *p,
                (None, None) => false,
            });
            match hit {
                Some(r) => {
                    if !named.iter().any(|n| n.0 == r.0) {
                        named.push(r.clone());
                    }
                }
                None => {
                    rootless.insert(b.subvolid.map_or_else(
                        || words(b.subvol.as_deref().unwrap_or_default()),
                        |id| format!("ID {id}"),
                    ));
                }
            }
        }
        for r in rootless {
            self.note(format!(
                "btrfs {uuid}: a kernel command line boots subvolume {r}, which holds no /etc/fstab and os-release: passed over"
            ));
        }
        if named.is_empty() {
            if let [(id, p)] = pick.as_slice() {
                let fstab = self.read_in(&at(p), "etc/fstab").unwrap_or_default();
                let line = crate::mounts::parse_fstab(&fstab)
                    .into_iter()
                    .find(|e| e.file == "/" && e.vfstype == "btrfs")
                    .filter(|e| {
                        self.resolve_spec(&e.spec)
                            .is_none_or(|d| d.uuid.eq_ignore_ascii_case(uuid))
                    });
                if let Some(e) = line {
                    let fs = parse::cmdline_root_subvols(&format!("rootflags={}", e.options));
                    let other = fs.first().and_then(|b| {
                        roots.iter().find(|r| {
                            r.0 != *id
                                && match (b.subvolid, &b.subvol) {
                                    (Some(i), _) => r.0 == i,
                                    (None, Some(s)) => r.1 == *s,
                                    (None, None) => false,
                                }
                        })
                    });
                    if let Some(o) = other {
                        return refuse(
                            "two_roots",
                            format!(
                                "btrfs {uuid}: {} (ID {id}) holds an installed system{}, and its fstab mounts / from {} (ID {}), which holds one too; no kernel command line here names either (rootflags=subvol=), so which of the two boots can't be told",
                                words(p),
                                if *id == def {
                                    " and is the default subvolume"
                                } else {
                                    ""
                                },
                                words(&o.1),
                                o.0
                            ),
                        );
                    }
                }
            }
            return Ok(pick);
        }
        if named.len() == 1 {
            return Ok(named.into_iter().map(|n| (n.0, n.1)).collect());
        }
        let mains: Vec<&(u64, String, bool)> = named.iter().filter(|n| !n.2).collect();
        let mains: Vec<(u64, String)> = mains
            .iter()
            .filter(|s| {
                !mains
                    .iter()
                    .any(|o| o.1 != s.1 && s.1.starts_with(&format!("{}/", o.1)))
            })
            .map(|s| (s.0, s.1.clone()))
            .collect();
        if mains.len() >= 2 {
            return Ok(mains);
        }
        if let Some(d) = named.iter().find(|n| n.0 == def) {
            return Ok(vec![(d.0, d.1.clone())]);
        }
        refuse(
            "two_roots",
            format!(
                "btrfs {uuid}: the kernel command lines boot several subvolumes that hold an installed system ({}), none of them the default subvolume: which one boots can't be told",
                named
                    .iter()
                    .map(|n| words(&n.1))
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        )
    }

    /// The refusal of the btrfs UUID, which holds an installed system and is
    /// built on a seed, where what the seed holds is the one that boots: the
    /// command lines in LINES, or SLASH, what its fstab has for /, name the
    /// seed, and none names UUID.  The kernel mounts either by its own UUID.
    fn seed_boots<'t>(
        &self,
        uuid: &str,
        lines: impl Iterator<Item = &'t String>,
        slash: &[String],
    ) -> Option<String> {
        let f = self.btrfs.iter().find(|f| f.uuid == uuid)?;
        let seeds: Vec<&Dev> = f.seeds.iter().filter_map(|d| self.dev(d)).collect();
        // (A label both have names neither.)
        let named = |spec: &String| {
            let d = self.resolve_spec(spec)?;
            let label = ["LABEL=", "/dev/disk/by-label/"];
            let both = label.iter().any(|p| spec.starts_with(p))
                && seeds.iter().any(|s| s.label == d.label && s.uuid != d.uuid);
            (!both).then_some(d.uuid)
        };
        let boot = lines.flat_map(|t| {
            let t = parse::uncommented(t);
            t.lines()
                .filter_map(parse::cmdline_root)
                .collect::<Vec<_>>()
        });
        let boot: Vec<String> = boot.filter_map(|r| named(&r)).collect();
        let slash: Vec<String> = slash.iter().filter_map(named).collect();
        if boot.iter().chain(&slash).any(|u| u == uuid) {
            return None;
        }
        [
            (boot, "the boot entries name"),
            (slash, "its fstab mounts / from"),
        ]
        .iter()
        .find_map(|(names, by)| {
            let s = seeds.iter().find(|s| names.contains(&s.uuid))?;
            Some(format!(
                "btrfs {uuid} ({}) is built on the seed device {} (btrfs {}), and each may be the installed system: {by} btrfs {}, and nothing names btrfs {uuid}: not opened; to open btrfs {}, leave the disk of btrfs {uuid} out (--disk with the others only), or disconnect it; if btrfs {uuid} is the installed system, put its UUID there in place of the seed's, and try again",
                f.members.join(", "),
                s.name,
                s.uuid,
                s.uuid,
                s.uuid
            ))
        })
    }

    /// The kernel command lines the installed system at DIR keeps in
    /// itself: its configuration's, and those in a /boot of its own.
    fn own_boot_texts(&self, dir: &str) -> Vec<String> {
        let mut out = self.config_texts(dir);
        out.extend(self.own_entries(dir));
        out
    }

    /// Those of its configuration: grub's defaults, /etc/kernel/cmdline.
    fn config_texts(&self, dir: &str) -> Vec<String> {
        ["etc/default/grub", "etc/kernel/cmdline"]
            .iter()
            .filter_map(|f| self.read_in(dir, f))
            .collect()
    }

    /// Those in a /boot of its own: grub.cfg, loader entries.
    fn own_entries(&self, dir: &str) -> Vec<String> {
        let mut files: Vec<String> = ["boot/grub/grub.cfg", "boot/grub2/grub.cfg"]
            .iter()
            .map(ToString::to_string)
            .collect();
        if let Some(d) = self.in_root(dir, "boot/loader/entries") {
            for f in self.h.list(&d) {
                if std::path::Path::new(&f)
                    .extension()
                    .is_some_and(|e| e == "conf")
                {
                    files.push(format!("boot/loader/entries/{f}"));
                }
            }
        }
        files.iter().filter_map(|f| self.read_in(dir, f)).collect()
    }

    /// Limine's lines, without the comments, in the boot directory BOOT (""
    /// or with its `/`) under DIR: limine.conf at the top, in limine/, or
    /// beside the EFI binary.
    fn limine_texts(&self, dir: &str, boot: &str) -> Vec<String> {
        let mut files = vec![
            format!("{boot}limine.conf"),
            format!("{boot}limine/limine.conf"),
        ];
        let efi = format!("{boot}EFI");
        if let Some(d) = self.in_root(dir, &efi) {
            let conf = |e: &String| format!("{efi}/{e}/limine.conf");
            files.extend(self.h.list(&d).iter().map(conf));
        }
        files
            .iter()
            .filter_map(|f| self.read_in(dir, f))
            .map(|t| parse::uncommented(&t))
            .flat_map(|t| t.lines().map(str::to_string).collect::<Vec<_>>())
            .collect()
    }

    /// `ABRoot` (Vanilla OS): the present root's label from `vos-boot`'s
    /// `grub.cfg`.
    fn abroot_present(&mut self) -> R<String> {
        let Some(boot) = self.devs.iter().find(|d| d.label == "vos-boot").cloned() else {
            return refuse(
                "no_root",
                "ABRoot: two roots (vos-a, vos-b) and no vos-boot",
            );
        };
        let probe = self.probe_dir();
        let opts = parse::clean_options(&boot.fstype);
        let cfg = self.probe(
            &["mount", "-t", &boot.fstype, "-o", opts, &boot.name, &probe],
            &probe,
            |s| {
                s.h.read(&format!("{probe}/grub/grub.cfg"))
                    .or_else(|| s.h.read(&format!("{probe}/boot/grub/grub.cfg")))
            },
        )?;
        cfg.flatten()
            .as_deref()
            .and_then(parse::abroot_present)
            .ok_or_else(|| Refusal {
                code: "no_root",
                text: format!(
                    "ABRoot: can't tell the present root from {}'s grub.cfg",
                    boot.name
                ),
                dev: Some(boot.name.clone()),
            })
    }

    fn mount_at(
        &mut self,
        code: &'static str,
        src: &str,
        target: &str,
        argv: &[&str],
        fstype: &str,
        options: &str,
    ) -> R<()> {
        if let Err(o) = self.act(
            Step::Mount {
                target: target.to_string(),
            },
            argv,
        )? {
            return refuse_dev(
                code,
                src,
                format!("{src} won't mount at {target}: {}", o.why()),
            );
        }
        // The document's mounts are the tree's: one of ours on the stick
        // (an ESP copy, E2) isn't among them.
        let Some(rel) = target
            .strip_prefix(&self.o.altroot)
            .filter(|r| r.is_empty() || r.starts_with('/'))
        else {
            return Ok(());
        };
        let rel = if rel.is_empty() { "/" } else { rel };
        self.mounts.push(
            Obj::new()
                .set("target", rel)
                .set("source", src)
                .set("fstype", fstype)
                .set("options", options)
                .build(),
        );
        Ok(())
    }

    fn fstab_text(&self, root: &Root) -> String {
        self.read_in(&self.o.altroot, &self.fstab_path(root))
            .unwrap_or_default()
    }

    fn fstab_path(&self, root: &Root) -> String {
        if let Some(l) = &root.abroot {
            let p = format!("var/lib/abroot/etc/{l}/fstab");
            if self
                .in_root(&self.o.altroot, &p)
                .is_some_and(|x| self.h.lexists(&x))
            {
                return p;
            }
        }
        "etc/fstab".into()
    }

    /// That REL of the installed system, a file that is there, can't be
    /// read, and why, so that WHAT it tells isn't known.
    pub(super) fn unreadable_config(&self, rel: &str, what: &str) -> Option<String> {
        let path = self
            .view_path(rel)
            .unwrap_or_else(|| self.in_root(&self.o.altroot, rel))?;
        let why = self.h.unreadable(&path)?;
        Some(format!(
            "/{rel} of the installed system can't be read ({why}), so {what} can't be told"
        ))
    }

    /// The installed system's own files that say what it mounts and how its
    /// volumes are named, read later as empty when they can't be read: one
    /// that is there and can't be is refused, a note with --allow-uncovered.
    /// To be asked when /etc's layers and /var (`ABRoot`'s fstab) are there.
    fn check_configs(&mut self, root: &Root) -> R<()> {
        let arrays = "the names of its RAID arrays";
        let own = self.fstab_path(root);
        let debian = "etc/mdadm/mdadm.conf";
        let mut files = vec![
            (own.as_str(), "what it mounts"),
            ("etc/crypttab", "the names of its encrypted volumes"),
            (debian, arrays),
        ];
        // Read only without the other (`read_names`).
        if self.read_in(&self.o.altroot, debian).is_none() {
            files.push(("etc/mdadm.conf", arrays));
        }
        for (rel, what) in files {
            let Some(text) = self.unreadable_config(rel, what) else {
                continue;
            };
            if !self.o.allow_uncovered {
                return refuse(
                    "config_unreadable",
                    format!("{text} (--allow-uncovered goes on without it)"),
                );
            }
            self.note(format!("WARNING: {text}: taken as empty"));
        }
        Ok(())
    }

    fn mount_root(&mut self, root: &Root) -> R<()> {
        self.mounted = Some(root.clone());
        let alt = self.o.altroot.clone();
        match &root.at {
            RootAt::Dev { dev, fstype } => {
                let opts = parse::clean_options(fstype);
                self.mount_at(
                    "mount_failed",
                    dev,
                    &alt,
                    &["mount", "-t", fstype, "-o", opts, dev, &alt],
                    fstype,
                    opts,
                )?;
                // fstab's own options for / (errors=remount-ro, noatime),
                // read from the root itself: mounted again with them, as
                // the running system has it, when they add any.
                let fstab_rel = self.fstab_path(root);
                let own = self
                    .read_in(&alt, &fstab_rel)
                    .map(|t| crate::mounts::parse_fstab(&t))
                    .unwrap_or_default()
                    .into_iter()
                    .find(|e| e.file == "/" && (e.vfstype == *fstype || e.vfstype == "auto"))
                    .map(|e| parse::fs_options(fstype, &e.options));
                if let Some(o) = own.filter(|o| o != opts) {
                    self.unmount_last(&alt)?;
                    self.mount_with_fstab(dev, &alt, fstype, &o)?;
                }
            }
            RootAt::Zfs { dataset, legacy } => {
                let argv: Vec<String> = Self::zfs_mount_argv(dataset, *legacy, &alt)
                    .iter()
                    .map(ToString::to_string)
                    .collect();
                let a: Vec<&str> = argv.iter().map(String::as_str).collect();
                self.mount_at("mount_failed", dataset, &alt, &a, "zfs", "ro")?;
            }
            RootAt::Btrfs {
                dev,
                uuid,
                id,
                path,
            } => {
                let top = format!("{}/top-{uuid}", self.o.work);
                let base = if path.is_empty() {
                    top.clone()
                } else {
                    format!("{top}/{path}")
                };
                let fstab = self.read_in(&base, "etc/fstab").unwrap_or_default();
                let own = crate::mounts::parse_fstab(&fstab)
                    .into_iter()
                    .find(|e| e.file == "/" && e.vfstype == "btrfs")
                    .map(|e| e.options)
                    .unwrap_or_default();
                let opts = parse::btrfs_options(&own);
                self.mount_at(
                    "mount_failed",
                    dev,
                    &alt,
                    &["mount", "-t", "btrfs", "-o", &opts, dev, &alt],
                    "btrfs",
                    &opts,
                )?;
                let got = self
                    .cmd(&["btrfs", "inspect-internal", "rootid", &alt])
                    .stdout
                    .trim()
                    .to_string();
                if got != id.to_string() {
                    self.note(format!("fstab's / options mount subvolume {got}, not {id} ({path}): mounted by subvolid"));
                    self.unmount_last(&alt)?;
                    let kept: Vec<&str> = opts
                        .split(',')
                        .filter(|o| !o.starts_with("subvol=") && !o.starts_with("subvolid="))
                        .collect();
                    let opts = format!("{},subvolid={id}", kept.join(","));
                    self.mount_at(
                        "mount_failed",
                        dev,
                        &alt,
                        &["mount", "-t", "btrfs", "-o", &opts, dev, &alt],
                        "btrfs",
                        &opts,
                    )?;
                }
            }
        }
        if root.deepin {
            self.deepin_view()?;
        }
        self.root = Some(root_json(root, &self.os_of(&alt)));
        if let Some(l) = root.abroot.clone() {
            self.note(format!("ABRoot: the present root is {l}"));
            if let Some(var) = self.devs.iter().find(|d| d.label == "vos-var").cloned() {
                if !MOUNTABLE.contains(&var.fstype.as_str()) {
                    return refuse_dev(
                        "fs_unhandled",
                        &var.name,
                        format!(
                            "{} (vos-var) is {}, which isn't mounted read-only here yet",
                            var.name, var.fstype
                        ),
                    );
                }
                let target = format!("{alt}/var");
                let opts = parse::clean_options(&var.fstype);
                self.mount_at(
                    "mount_failed",
                    &var.name,
                    &target,
                    &["mount", "-t", &var.fstype, "-o", opts, &var.name, &target],
                    &var.fstype,
                    opts,
                )?;
            }
        }
        self.check_configs(root)
    }

    fn unmount_last(&mut self, target: &str) -> R<()> {
        let step = Step::Mount {
            target: target.to_string(),
        };
        close::release(self.h, &[target.to_string()]);
        close::undo(self.h, &step).map_err(|e| Refusal {
            code: "close_failed",
            text: e,
            dev: None,
        })?;
        self.unrecord(&step);
        // Only a mount in the tree is in `mounts`: our own (a btrfs top
        // level in WORK) isn't, and must not take the root's "/" with it.
        let Some(rel) = target
            .strip_prefix(&self.o.altroot)
            .filter(|r| r.is_empty() || r.starts_with('/'))
        else {
            return Ok(());
        };
        let rel = if rel.is_empty() { "/" } else { rel }.to_string();
        if let Some(i) = self
            .mounts
            .iter()
            .rposition(|m| m.get_str("target") == Some(&rel))
        {
            self.mounts.remove(i);
        }
        Ok(())
    }

    // names ------------------------------------------------------------------

    /// The installed system's own names (mdadm.conf's arrays, crypttab's
    /// mappings, else the kernel command line's), read off the mounted
    /// root; whether any opened array or mapping has another.
    fn read_names(&mut self) -> R<bool> {
        let alt = self.o.altroot.clone();
        let conf = self
            .read_in(&alt, "etc/mdadm/mdadm.conf")
            .or_else(|| self.read_in(&alt, "etc/mdadm.conf"));
        for (dev, uuid) in parse::mdadm_conf_arrays(conf.as_deref().unwrap_or("")) {
            let ok = dev.strip_prefix("/dev/md/").is_some_and(safe_dev_name)
                || dev
                    .strip_prefix("/dev/md")
                    .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()));
            if ok && !dev.contains('\u{fffd}') {
                self.names_md.insert(norm_uuid(&uuid), dev);
            } else {
                self.note(format!(
                    "mdadm.conf names an array {dev:?}, which isn't used"
                ));
            }
        }
        let crypttab = self.read_in(&alt, "etc/crypttab").unwrap_or_default();
        let crypttab = crate::mounts::parse_crypttab(&crypttab);
        let mut mapped = BTreeMap::new();
        for e in &crypttab {
            if Self::random_key(e) {
                self.note(format!(
                    "crypttab: {} is plain dm-crypt with a random key (swap): left closed",
                    e.name
                ));
                continue;
            }
            let Some(d) = self.resolve_spec(&e.device) else {
                continue;
            };
            if d.fstype != "crypto_LUKS" {
                continue;
            }
            self.kernel_name_note(&format!("crypttab: {}", e.name), &e.device, &d);
            if Self::usable(&e.name) {
                mapped.insert(norm_uuid(&d.uuid), e.name.clone());
            } else {
                self.note(format!(
                    "crypttab names a mapping {:?}, which can't be used",
                    e.name
                ));
            }
        }
        self.names_luks = self.luks_names(crypttab, mapped)?;
        let md = self
            .md_open
            .iter()
            .any(|m| self.names_md.get(&m.uuid).is_some_and(|n| *n != m.dev));
        // (One without a name is `luks-UUID`, also if it had another name by
        // what was read before.)
        let luks = self
            .luks_open
            .iter()
            .any(|l| *self.names_luks.get(&l.uuid).unwrap_or(&l.own) != l.name);
        Ok(md || luks)
    }

    /// Whether crypttab's line E is plain dm-crypt with a random key: swap,
    /// not a LUKS volume.
    fn random_key(e: &crate::mounts::CrypttabEntry) -> bool {
        matches!(e.key.as_str(), "/dev/urandom" | "/dev/random")
    }

    /// Whether the installed system's NAME for a LUKS volume's mapping is
    /// one to open it under.  One that isn't all UTF-8 (U+FFFD,
    /// `Host::read`) isn't known here.
    fn usable(name: &str) -> bool {
        safe_luks_name(name) && !name.contains('\u{fffd}')
    }

    /// The names to open the LUKS volumes under, by UUID: CRYPTTAB's, which
    /// MAPPED has for each volume here, and the kernel command lines'.  One
    /// that isn't certain is left out, and its volume stays `luks-UUID`:
    /// under a wrong one, another disk's files are backed up as the
    /// machine's.
    fn luks_names(
        &mut self,
        crypttab: Vec<crate::mounts::CrypttabEntry>,
        mapped: BTreeMap<String, String>,
    ) -> R<BTreeMap<String, String>> {
        let said = self.luks_said(crypttab, mapped)?;
        let names = self.names_by(&said, false)?;
        let seen = |l: &LuksOpen| {
            let name = said.called(&l.uuid).unwrap_or_else(|| l.own.clone());
            (l.uuid.clone(), name)
        };
        let seen: BTreeMap<_, _> = self.luks_open.iter().map(seen).collect();
        // (What is on an encrypted /boot is read on the second pass only.)
        let before = self.names_seen.get_or_insert_with(|| seen.clone());
        if *before != seen || self.mixed(&said, &names) {
            return self.names_by(&said, true);
        }
        Ok(names)
    }

    /// `luks_names` by what the files say.  MIXED: they are of different days,
    /// and what may be of the old ones doesn't count.
    fn names_by(&self, said: &Said, mixed: bool) -> R<BTreeMap<String, String>> {
        let mut names = BTreeMap::new();
        // What the volume `/` is on is called, and fstab's name for `/`, are
        // no other volume's, whatever crypttab or an old entry has.
        let mut taken: Vec<String> = Vec::new();
        for (l, dev) in &said.roots {
            if !said.mapped.contains_key(&l.uuid) {
                taken.extend(said.first(&l.uuid));
            }
            if let Some(n) = self.root_name(said, l, dev) {
                taken.push(n.clone());
                names.insert(l.uuid.clone(), n);
            }
        }
        self.one_volume_a_name(said, &names)?;
        // Nor is the `luks-UUID` of one that nothing calls otherwise, but
        // where crypttab has it by a tag.
        let nameless = |n: &String, l: &LuksOpen| {
            let mut others = self.luks_open.iter().filter(|o| o.uuid != l.uuid);
            others.any(|o| o.own == *n && said.called(&o.uuid).is_none())
        };
        let mut doubtful = Vec::new();
        for l in self.luks_open.iter().filter(|l| !said.on_root(&l.uuid)) {
            let [tagged, _] = self.crypttab_names(said, &l.uuid);
            let free = |n: &String| {
                !taken.contains(n) && !said.is_slash(n) && (tagged.contains(n) || !nameless(n, l))
            };
            if let Some(n) = self.other_name(said, &taken, l, mixed).filter(free) {
                if self.doubtful(said, &taken, l, &n, mixed) {
                    doubtful.push(l.uuid.clone());
                }
                names.insert(l.uuid.clone(), n);
            }
        }
        // Nor has any that two volumes would have, or one in doubt.
        let given: Vec<String> = names.values().cloned().collect();
        let one = |n: &String| given.iter().filter(|g| *g == n).count() < 2;
        names.retain(|u, n| one(n) && !doubtful.contains(u));
        // A volume without a name isn't opened under one of another's.
        let left = |l: &&LuksOpen| !names.contains_key(&l.uuid);
        let left: Vec<&LuksOpen> = self.luks_open.iter().filter(left).collect();
        let rootless = left.iter().any(|l| said.on_root(&l.uuid));
        for l in left {
            let owns = |d: &Dev| self.owns(said, l, d, rootless);
            let others = said.uses(&l.own) && !self.luks_dev(l).is_some_and(owns);
            if others || given.contains(&l.own) {
                names.insert(l.uuid.clone(), format!("bko-{}", l.own));
            }
        }
        Ok(names)
    }

    /// Refuses where crypttab has a name for one LUKS volume here and a live
    /// line has it, by UUID, for another, or where a tag in crypttab is on two:
    /// one may be an old disk, and nothing says which.  So it is with a name
    /// that fstab uses, where two have it by live lines, or one of them is what
    /// `/` is on, unless a line with that root has it (`its_line`).  ROOTS has
    /// the names of those `/` is on, which no other volume gets.
    fn one_volume_a_name(&self, said: &Said, roots: &BTreeMap<String, String>) -> R<()> {
        let with_dev = |l| self.luks_dev(l).map(|d| (l, d));
        let open: Vec<(&LuksOpen, &Dev)> = self.luks_open.iter().filter_map(with_dev).collect();
        let one = |name: &str, two: &[String]| {
            if two.len() < 2 {
                return Ok(());
            }
            refuse(
                "names_differ",
                format!(
                    "{} LUKS volumes here are called {name}: {}; leave out the disk that isn't the system's any more (--disk), or shut down and disconnect it",
                    two.len(),
                    two.join(", "),
                ),
            )
        };
        for e in &said.crypttab {
            let uuid = self.luks_at(&e.device).unwrap_or_default();
            if said.mapped.get(&uuid) != Some(&e.name) || roots.values().any(|n| *n == e.name) {
                continue;
            }
            let line = format!("in crypttab ({} {})", e.name, e.device);
            let mut two = Vec::new();
            for (l, d) in &open {
                let by = if l.uuid == uuid || self.shared(&e.device) && self.is_at(&e.device, d) {
                    Some(line.clone())
                } else if said.on_root(&uuid) {
                    None
                } else {
                    self.also_called(said, roots, l, &e.name)
                };
                two.extend(by.map(|by| format!("{} {by}", d.name)));
            }
            one(&e.name, &two)?;
        }
        let conf = said.conf.iter().chain(&said.default);
        let conf = conf.flat_map(|t| parse::cmdline_luks_names(t));
        let mut names: BTreeSet<String> = conf.map(|x| x.1).collect();
        let tab = said
            .roots
            .iter()
            .filter_map(|(l, _)| said.mapped.get(&l.uuid));
        names.extend(tab.chain(roots.values()).cloned());
        let sure = |n: &String| roots.values().any(|r| r == n) && self.its_line(said, n);
        names.retain(|n| said.uses(n) && !said.is_slash(n) && !sure(n));
        for name in &names {
            let by = |(l, d): &(&LuksOpen, &Dev)| self.used_as(said, roots, l, d, name);
            one(name, &open.iter().filter_map(by).collect::<Vec<_>>())?;
        }
        Ok(())
    }

    /// Whether a live line has NAME for the volume `/` is on, with its `root=`
    /// on that.
    fn its_line(&self, said: &Said, name: &str) -> bool {
        let mut lines = said.conf.iter().chain(self.boot_entries(said));
        lines.any(|t| {
            let root = parse::cmdline_root(t).unwrap_or_default();
            let at = self.resolve_spec(&root);
            let gives = |(l, d): &(LuksOpen, Dev)| {
                let names = self.line_names(said, t, l, d);
                names[..3].iter().flatten().any(|n| n == name)
            };
            (root == Self::node(name) || at.is_some_and(|d| self.boots_from(&d)))
                && said.roots.iter().any(gives)
        })
    }

    /// The LUKS volume L on DEV with what gives it NAME, which fstab uses: a
    /// live line; crypttab by a tag, for what `/` is on, or if that has NAME
    /// too; or that it is the one `/` is on, which has it in ROOTS.
    fn used_as(
        &self,
        said: &Said,
        roots: &BTreeMap<String, String>,
        l: &LuksOpen,
        dev: &Dev,
        name: &str,
    ) -> Option<String> {
        let is = |n: Option<&String>| n.is_some_and(|n| n == name);
        let its = said.on_root(&l.uuid);
        let tab = |e: &&crate::mounts::CrypttabEntry| {
            e.name == name
                && !(its && Self::numbered(&e.device))
                && self.luks_at(&e.device).as_ref() == Some(&l.uuid)
        };
        let tab = said.crypttab.iter().find(tab);
        let tab = tab
            .filter(|_| is(said.mapped.get(&l.uuid)) && (its || roots.values().any(|n| n == name)));
        if let Some(e) = tab {
            return Some(format!("{} in crypttab ({name} {})", dev.name, e.device));
        }
        let lines = self.live_lines(said, roots, l, name);
        if let Some(t) = lines.into_iter().find(|t| !Self::its_root(t, name)) {
            let word = Self::word(t, &l.uuid, name);
            return Some(format!("{} on the kernel command line ({word})", dev.name));
        }
        is(roots.get(&l.uuid)).then(|| format!("{}, which / is on", dev.name))
    }

    /// What gives the LUKS volume L the name NAME as well, which crypttab has
    /// for another here: a live line.  For one that `/` is on, which has no
    /// sure name in ROOTS, crypttab does, by a kernel's name, or its UUID,
    /// unless fstab mounts NAME: then it is the other's.
    fn also_called(
        &self,
        said: &Said,
        roots: &BTreeMap<String, String>,
        l: &LuksOpen,
        name: &str,
    ) -> Option<String> {
        if !said.on_root(&l.uuid) {
            let word = self.live_word(said, roots, l, name)?;
            return Some(format!("on the kernel command line ({word})"));
        }
        if roots.get(&l.uuid).is_some_and(|n| *n != l.own) || said.uses(name) {
            return None;
        }
        let dev = &self.luks_dev(l)?.name;
        let [_, numbered] = self.crypttab_names(said, &l.uuid);
        if numbered.iter().any(|n| n == name) {
            return Some(format!("in crypttab ({name} {dev})"));
        }
        (l.own == name).then(|| "by its UUID".to_string())
    }

    /// The word of a live kernel command line that gives the LUKS volume L
    /// NAME, by its UUID, where crypttab has none for L but the one of what
    /// `/` is on (in ROOTS).  An entry's counts where the configuration
    /// doesn't name L, or the first of the files that does, by a comment too,
    /// has NAME.  Limine's does in the second case; else where the entries are
    /// all there is (`only_entries`), /etc/default/limine has NAME for L too,
    /// crypttab has L as what `/` is on, or NAME is that one's.
    fn live_word(
        &self,
        said: &Said,
        roots: &BTreeMap<String, String>,
        l: &LuksOpen,
        name: &str,
    ) -> Option<String> {
        let lines = self.live_lines(said, roots, l, name);
        lines.first().map(|t| Self::word(t, &l.uuid, name))
    }

    /// The word of LINE that gives the LUKS volume UUID the name NAME.
    fn word(line: &str, uuid: &str, name: &str) -> String {
        let mut words = line.split(|c: char| c.is_whitespace() || c == '"' || c == '\'');
        let word = words.find(|w| Self::gives(w, uuid, name));
        word.map_or(format!("cryptdm={name}"), str::to_string)
    }

    /// Whether LINE gives the LUKS volume UUID the name NAME, by its UUID.
    fn gives(line: &str, uuid: &str, name: &str) -> bool {
        let names = parse::cmdline_luks_names(line);
        names.iter().any(|(u, n)| u == uuid && n == name)
    }

    /// The live kernel command lines of `live_word`.
    fn live_lines<'s>(
        &self,
        said: &'s Said,
        roots: &BTreeMap<String, String>,
        l: &LuksOpen,
        name: &str,
    ) -> Vec<&'s String> {
        let its = said.on_root(&l.uuid);
        let root_s = |n: &str| !its && roots.values().any(|r| r == n);
        let mapped = said.mapped.get(&l.uuid);
        if mapped.is_some_and(|n| !root_s(n)) {
            return Vec::new();
        }
        let named = |t: &String| {
            let names = parse::cmdline_luks_names(t);
            names.iter().any(|(u, n)| *u == l.uuid && !root_s(n)) && self.boots(said, t)
        };
        let first = said.first(&l.uuid).as_deref() == Some(name);
        let mut lines: Vec<&String> = said.conf.iter().collect();
        if first || !said.conf.iter().any(named) {
            lines.extend(said.entries.iter().filter(|t| self.boots(said, t)));
            let default = said.default.as_ref();
            if first
                || mapped.is_some()
                || root_s(name)
                || default.is_some_and(|t| Self::gives(t, &l.uuid, name))
                || self.only_entries(said, &l.uuid, name)
            {
                lines.extend(said.limine.iter().filter(|t| self.boots(said, t)));
            }
        }
        lines.retain(|t| Self::gives(t, &l.uuid, name));
        lines
    }

    /// Whether the kernel command line LINE has NAME for the volume of its own
    /// `/`.
    fn its_root(line: &str, name: &str) -> bool {
        let hooks = parse::cmdline_crypt_root(line);
        parse::cmdline_root(line).is_some_and(|r| r == Self::node(name))
            || hooks.iter().any(|h| h.1 == name)
    }

    /// Whether the kernel command lines are in the entries only, and each that
    /// boots the installed system, Limine's too, has NAME for the LUKS volume
    /// UUID, and no file has it for another here.
    fn only_entries(&self, said: &Said, uuid: &str, name: &str) -> bool {
        let gives = |t: &String, u: &str| {
            let names = parse::cmdline_luks_names(t);
            names.iter().any(|x| x.0 == u && x.1 == name)
        };
        let ours = self.boot_entries(said);
        let mut files = said.files.iter().chain(&said.limine);
        let others = self.luks_open.iter().filter(|l| l.uuid != uuid);
        let others: Vec<&LuksOpen> = others.collect();
        !ours.is_empty()
            && ours.iter().all(|t| gives(t, uuid))
            && !said.configured()
            && !files.any(|t| others.iter().any(|l| gives(t, &l.uuid)))
    }

    /// The kernel command lines of the entries, Limine's too, that boot the
    /// installed system.
    fn boot_entries<'s>(&self, said: &'s Said) -> Vec<&'s String> {
        let lines = said.entries.iter().chain(&said.limine);
        let ours = |t: &&String| Self::boot_line(t) && self.boots(said, t);
        lines.filter(ours).collect()
    }

    /// Whether LINE is a kernel command line with a root or a LUKS volume.
    fn boot_line(line: &str) -> bool {
        let root = parse::cmdline_root(line).unwrap_or_default();
        let keys = ["rd.luks.", "luks.", "cryptdevice=", "cryptroot="];
        let mut words = line.split(|c: char| c.is_whitespace() || c == '"' || c == '\'');
        root.starts_with("/dev/")
            || root.contains('=')
            || words.any(|w| keys.iter().any(|k| w.starts_with(k)))
    }

    /// What the installed system's files say of the names, with CRYPTTAB's
    /// lines and MAPPED.
    fn luks_said(
        &mut self,
        crypttab: Vec<crate::mounts::CrypttabEntry>,
        mapped: BTreeMap<String, String>,
    ) -> R<Said> {
        let alt = self.o.altroot.clone();
        let fstab = self.mounted.as_ref().map(|r| self.fstab_text(r));
        let fstab = crate::mounts::parse_fstab(&fstab.unwrap_or_default());
        let roots = self.root_volumes();
        let on_it = |(l, _): &(LuksOpen, Dev)| {
            let map = self.dev(&Self::node(&l.name));
            map.is_some_and(|d| self.holds_root(d))
        };
        // (`/` may be on an LV as well: its btrfs has another device there.)
        let lv = |spec: &str| self.dev(spec).is_some_and(|d| d.ty != "crypt");
        let slash = fstab
            .iter()
            .find(|e| e.file == "/" && e.spec.starts_with("/dev/mapper/"))
            .filter(|e| !lv(&e.spec) && roots.iter().any(on_it));
        let mut said = Said {
            slash: slash.map(|e| e.spec.clone()),
            fstab,
            files: self.config_texts(&alt),
            conf: Vec::new(),
            entries: self.own_entries(&alt),
            limine: self.limine_texts(&alt, "boot/"),
            default: self.read_in(&alt, "etc/default/limine"),
            roots,
            crypttab,
            mapped,
        };
        said.conf = said.files.iter().map(|t| parse::uncommented(t)).collect();
        // The rest is read unless crypttab has the volume `/` is on by a tag,
        // and a line for each other, and no name for two.
        let sure = |l: &LuksOpen| {
            let [tagged, numbered] = self.crypttab_names(&said, &l.uuid);
            !tagged.is_empty() || !said.on_root(&l.uuid) && !numbered.is_empty()
        };
        let tab: BTreeSet<&String> = said.mapped.values().collect();
        if !self.luks_open.iter().all(sure) || tab.len() < said.mapped.len() {
            // systemd-boot's entries are on the ESP or XBOOTLDR, grub's
            // config on /boot: separate filesystems, not mounted yet.
            let (texts, limine) = self.boot_texts()?;
            said.entries.extend(texts);
            said.limine.extend(limine);
        }
        said.files.extend(said.entries.iter().cloned());
        let lines = said.entries.iter().flat_map(|t| parse::boot_lines(t));
        said.entries = lines.collect();
        said.default = said.default.map(|t| parse::uncommented(&t));
        if let Some(mut line) = said.default.clone() {
            for (uuid, name) in parse::cmdline_luks_names(&line) {
                if self.left_over(&said, &uuid, &name) {
                    line = line.replace(&Self::word(&line, &uuid, &name), "");
                }
            }
            said.conf.push(line);
        }
        Ok(said)
    }

    /// Whether NAME, which /etc/default/limine has for the LUKS volume UUID,
    /// one that is here, may be left over: that file isn't read at boot.  An
    /// entry or a comment has it for another, or crypttab for one that isn't
    /// here; or the entries that boot the system and name this one have
    /// another.
    fn left_over(&self, said: &Said, uuid: &str, name: &str) -> bool {
        let names = |t: &String| parse::cmdline_luks_names(t);
        let other = |t: &String| names(t).iter().any(|(u, n)| u != uuid && n == name);
        let ours = self.boot_entries(said);
        let its = ours.iter().flat_map(|t| names(t)).filter(|x| x.0 == uuid);
        let its: Vec<String> = its.map(|x| x.1).collect();
        self.luks_open.iter().any(|l| l.uuid == uuid)
            && (ours.iter().any(|t| other(t))
                || !its.is_empty() && its.iter().all(|n| n != name)
                || said.files.iter().any(other) && !said.conf.iter().any(other)
                || !self.gone(said, name).is_empty())
    }

    /// The node of the mapping NAME.
    fn node(name: &str) -> String {
        format!("/dev/mapper/{}", dm_escaped(name))
    }

    /// Whether SPEC is a name by which the kernel found a disk or a
    /// partition, `/dev/sda2`: another may have it on the next start.
    fn numbered(spec: &str) -> bool {
        spec.strip_prefix("/dev/").is_some_and(|k| !k.contains('/'))
    }

    /// The UUID of the LUKS volume here that SPEC in crypttab names.
    fn luks_at(&self, spec: &str) -> Option<String> {
        let dev = self.resolve_spec(spec);
        dev.filter(|d| d.fstype == "crypto_LUKS")
            .map(|d| norm_uuid(&d.uuid))
    }

    /// Whether SPEC, a tag or a link in crypttab, is on two LUKS volumes here.
    fn shared(&self, spec: &str) -> bool {
        let luks = self.devs.iter().filter(|d| d.fstype == "crypto_LUKS");
        !Self::numbered(spec) && luks.filter(|d| self.is_at(spec, d)).count() > 1
    }

    /// crypttab's names for the LUKS volume UUID, the last line first: by a
    /// tag or a link that only it has, and by a kernel's name.
    fn crypttab_names(&self, said: &Said, uuid: &str) -> [Vec<String>; 2] {
        let mut out = [Vec::new(), Vec::new()];
        for e in said.crypttab.iter().rev() {
            if Self::usable(&e.name)
                && !Self::random_key(e)
                && self.luks_at(&e.device).as_deref() == Some(uuid)
                && !self.shared(&e.device)
            {
                out[usize::from(Self::numbered(&e.device))].push(e.name.clone());
            }
        }
        out
    }

    /// The names that the kernel command line LINE gives the LUKS volume L on
    /// DEV, which `/` is on: by its UUID; by another tag or a link that only
    /// it has, and `luks-UUID`, if its `root=` is that; by what may be
    /// another's too; and `luks-UUID`, if LINE opens it without a name.
    fn line_names(&self, said: &Said, line: &str, l: &LuksOpen, dev: &Dev) -> [Vec<String>; 4] {
        let mut out = [Vec::new(), Vec::new(), Vec::new(), Vec::new()];
        for (uuid, name) in parse::cmdline_luks_names(line) {
            if uuid == l.uuid {
                out[0].push(name);
            }
        }
        // Arch's and Alpine's hooks open this volume and no other (as load
        // has it, `encrypt_hook_key`); of two that `/` is on, one, and which
        // isn't said.
        for (spec, name) in parse::cmdline_crypt_root(line) {
            if said.roots.len() > 1 {
                break;
            }
            if !Self::numbered(&spec) && self.may_be(&spec, dev) {
                out[1].push(name);
            } else if self.matches(&spec, dev) {
                out[2].push(name);
            }
        }
        if line.contains(&Self::node(&l.own)) {
            out[1].push(l.own.clone());
        }
        if parse::cmdline_luks_unnamed(line, &l.uuid) {
            out[3].push(l.own.clone());
        }
        out.map(|mut names| {
            names.retain(|n| Self::usable(n));
            names
        })
    }

    /// The name of the LUKS volume L on DEV, which `/` is on: fstab's for
    /// `/`.  Where that is a tag, the surest there is: the initramfs opens L,
    /// so crypttab may have a line of other days.  First crypttab's by a tag,
    /// and the configuration's by L's UUID; `luks-UUID`, if fstab uses it;
    /// crypttab's by a kernel's name, if a command line has it too; and the
    /// configuration's by another tag.  A line that boots the system without
    /// a name for L leaves it to crypttab: next is that one's by a kernel's
    /// name, unless something has it for another.  Where a line opens L
    /// without a name, an entry's by L's UUID, or `luks-UUID`.  Then the
    /// configuration's by a path, if an entry has it too, and that of the
    /// first of the files, if a command line has it; any line's that crypttab
    /// has for no other volume; one that crypttab has for another here, if it
    /// is the configuration's by a path, with its `root=` on it, or an
    /// entry's by a tag; and a comment's last, if crypttab has it for no
    /// other here.  None that fstab mounts as another filesystem than `/`, if
    /// crypttab or a live line has it for another here, or it is the
    /// `luks-UUID` of one.
    fn root_name(&self, said: &Said, l: &LuksOpen, dev: &Dev) -> Option<String> {
        let names = |t: &String| self.line_names(said, t, l, dev);
        let ours = |lines: &[String]| -> Vec<[Vec<String>; 4]> {
            let lines = lines.iter().filter(|t| self.boots(said, t));
            lines.map(names).collect()
        };
        let conf = ours(&said.conf);
        let (entries, limine) = (ours(&said.entries), ours(&said.limine));
        let by = |lines: &[&Vec<[Vec<String>; 4]>], how: usize| -> Vec<String> {
            let all = lines.iter().flat_map(|x| x.iter());
            all.flat_map(|names| names[how].clone()).collect()
        };
        let told = [by(&[&entries], 0), by(&[&entries, &limine], 1)].concat();
        let maybe = [by(&[&limine], 0), by(&[&conf, &entries, &limine], 2)].concat();
        let live = [told.clone(), maybe].concat();
        let by_uuid = by(&[&entries], 0);
        let unnamed = by(&[&conf, &entries, &limine], 3);
        let [tagged, numbered] = self.crypttab_names(said, &l.uuid);
        let first = said.first(&l.uuid);
        let own = said.waits(&l.own) && self.owns(said, l, dev, false);
        let own = own.then(|| l.own.clone());
        let lives = |n: &&String| live.contains(n);
        let [sure, likely, numbers] = [0, 1, 2].map(|how| by(&[&conf], how));
        let mut paths = numbers.clone();
        let root = said.conf.iter().filter_map(|t| parse::cmdline_root(t));
        let root: Vec<String> = root.collect();
        paths.retain(|n| root.contains(&Self::node(n)));
        // crypttab has it for one that isn't here: L, if a kernel's name may
        // be L's.
        let away = |n: &&String| !self.gone(said, n).iter().all(|d| self.may_be(d, dev));
        let free = |n: &&String| !said.maps_other(n, &l.uuid) && !away(n);
        // A line that has no name for L leaves it to crypttab.
        let silent = |t: &&String| names(t)[..3].iter().all(Vec::is_empty);
        let ours = self.boot_entries(said);
        let silent = !unnamed.is_empty() || ours.is_empty() || ours.iter().any(silent);
        // One that opens L has the name for another.
        let theirs = |n: &&String| {
            let lines = said.conf.iter().chain(&said.entries).chain(&said.limine);
            let mut lines = lines.filter(|t| names(t).iter().any(|x| !x.is_empty()));
            let other = |(u, x): &(String, String)| *u != l.uuid && x == *n;
            lines.any(|t| parse::cmdline_luks_names(t).iter().any(other))
        };
        let tab = numbered
            .iter()
            .filter(|n| silent && !said.uses(n) && !said.maps_other(n, &l.uuid) && !theirs(n));
        let named = by_uuid.iter().filter(free);
        let named = named.filter(|_| !unnamed.is_empty());
        let others = |n: &&String| {
            let mut others = self.luks_open.iter().filter(|o| o.uuid != l.uuid);
            let live = |o| self.live_word(said, &BTreeMap::new(), o, n).is_some();
            said.other_fs(n)
                && !said.is_slash(n)
                && (said.maps_other(n, &l.uuid) || others.any(|o| o.own == **n || live(o)))
        };
        // The configuration's, by a path, that an entry has too.
        let by_path = by(&[&entries, &limine], 2);
        let both = numbers.iter().filter(|n| by_path.contains(n));
        let mut all = tagged
            .iter()
            .chain(&sure)
            .chain(&own)
            .chain(numbered.iter().filter(lives))
            .chain(&likely)
            .chain(tab)
            .chain(named)
            .chain(&unnamed)
            .chain(both)
            .chain(first.iter().filter(lives))
            .chain(live.iter().chain(&numbered).filter(free))
            .chain(paths.iter().chain(&told).filter(|n| !away(n)))
            .chain(first.iter().filter(|n| !said.maps_other(n, &l.uuid)))
            .filter(|n| !others(n));
        if let Some(slash) = &said.slash {
            let on_it = all.clone().find(|n| said.is_slash(n));
            if on_it.is_some() || said.roots.len() == 1 {
                let name = slash.strip_prefix("/dev/mapper/").map(str::to_string);
                return on_it.cloned().or(name).filter(|n| Self::usable(n));
            }
        }
        all.next().cloned()
    }

    /// The devices of crypttab's lines for NAME that aren't here.
    fn gone<'s>(&self, said: &'s Said, name: &str) -> Vec<&'s String> {
        let lines = said.crypttab.iter().filter(|e| e.name == name);
        let devs = lines.map(|e| &e.device);
        devs.filter(|d| self.luks_at(d).is_none()).collect()
    }

    /// Whether the name `luks-UUID`, which fstab uses, is that of the LUKS
    /// volume L on DEV: a system copied to another disk keeps its names.  It
    /// isn't, where crypttab or a command line has it for another volume, or
    /// crypttab has another for L.  It may not be, where a file calls L
    /// otherwise, if crypttab has it for one that isn't here, or if the
    /// volume `/` is on has no name (ROOTLESS).
    fn owns(&self, said: &Said, l: &LuksOpen, dev: &Dev, rootless: bool) -> bool {
        let gone = self.gone(said, &l.own);
        let others = |t: &String| {
            let names = parse::cmdline_luks_names(t);
            names.iter().any(|(u, n)| *u != l.uuid && *n == l.own)
        };
        let mut lines = said.conf.iter().chain(&said.entries).chain(&said.limine);
        let called = said.first(&l.uuid).is_some_and(|n| n != l.own);
        !said.mapped.contains_key(&l.uuid)
            && !said.maps_other(&l.own, &l.uuid)
            && gone.iter().all(|d| self.may_be(d, dev))
            && !lines.any(others)
            && (!called || !rootless && gone.is_empty())
    }

    /// Whether the files are of different days.  At first sight a LUKS volume
    /// is called as crypttab has it, else as the first file has.  If two here
    /// are called the same, as with an old disk of the system's, or one that
    /// NAMES has otherwise is of another type than fstab has for that, or is
    /// waited for by its name in NAMES, some of the files are old.
    fn mixed(&self, said: &Said, names: &BTreeMap<String, String>) -> bool {
        let lines = |name: &String| {
            let node = Self::node(name);
            let lines = said.fstab.iter().filter(|e| e.file != "/");
            lines.filter(move |e| e.spec == node)
        };
        let auto = |o: &str| !o.split(',').any(|o| matches!(o, "nofail" | "noauto"));
        let mut seen = BTreeSet::new();
        self.luks_open.iter().any(|l| {
            let name = names.get(&l.uuid).unwrap_or(&l.own);
            let first = said.called(&l.uuid).unwrap_or_else(|| l.own.clone());
            let fs = self.dev(&Self::node(&l.name)).map(|d| &d.fstype);
            let other = |t: &String| t != "auto" && fs != Some(t);
            *name != first
                && (lines(name).any(|e| auto(&e.options))
                    || lines(&first).any(|e| other(&e.vfstype)))
                || !seen.insert(first)
        })
    }

    /// Whether NAME, crypttab's for the LUKS volume L, which `/` isn't on, may
    /// be another's.  It may, if L has it by a kernel's name, and one that
    /// fstab uses by a tag.  Where the files are MIXED, crypttab may be old:
    /// L may have NAME by a kernel's name; crypttab or a line that boots the
    /// system may have it for one that isn't here as well; crypttab may have
    /// a name of the volume `/` is on, which are in TAKEN, for another, and
    /// no file a name for one of those here; or any file has NAME for
    /// another, here or not, and there is no configuration.
    fn doubtful(
        &self,
        said: &Said,
        taken: &[String],
        l: &LuksOpen,
        name: &str,
        mixed: bool,
    ) -> bool {
        if said.mapped.get(&l.uuid).is_none_or(|n| n != name) {
            return false;
        }
        let [tagged, _] = self.crypttab_names(said, &l.uuid);
        let number = !tagged.iter().any(|n| n == name);
        let slash = |n: &String| taken.contains(n) || said.is_slash(n);
        if number && tagged.iter().any(|n| said.uses(n) && !slash(n)) {
            return true;
        }
        let gives = |t: &String, to: &dyn Fn(&str) -> bool| {
            let names = parse::cmdline_luks_names(t);
            names.iter().any(|(u, n)| n == name && to(u))
        };
        let here = |u: &str| self.luks_open.iter().any(|o| o.uuid == u);
        let data = |o: &&LuksOpen| o.uuid != l.uuid && !said.on_root(&o.uuid);
        let others: Vec<&LuksOpen> = self.luks_open.iter().filter(data).collect();
        let mut live = self.boot_entries(said).into_iter().chain(&said.conf);
        let mut files = said.files.iter().chain(&said.limine);
        mixed
            && (number
                || !self.gone(said, name).is_empty()
                || live.any(|t| gives(t, &|u| !here(u)))
                || others.iter().any(|o| said.called(&o.uuid).is_none())
                    && others
                        .iter()
                        .any(|o| said.mapped.get(&o.uuid).is_some_and(slash))
                || !said.configured() && files.any(|t| gives(t, &|u| u != l.uuid)))
    }

    /// The number of the partition that the LUKS volume L is on.
    fn part(&self, l: &LuksOpen) -> Option<u32> {
        parse::partition_number(&self.luks_dev(l)?.kname)
    }

    /// The name of the LUKS volume L, which `/` isn't on: crypttab's, else
    /// that of a line of the configuration.  An entry may be of other days or
    /// another system's: its name counts only where nothing is against it,
    /// and a comment's never.  MIXED: the files are of different days.
    fn other_name(
        &self,
        said: &Said,
        taken: &[String],
        l: &LuksOpen,
        mixed: bool,
    ) -> Option<String> {
        if let Some(n) = said.mapped.get(&l.uuid) {
            return Some(n.clone());
        }
        let names = |t: &String| {
            let mut names = parse::cmdline_luks_names(t);
            names.retain(|(_, n)| Self::usable(n));
            names
        };
        // (Nor is a line of this system what calls another volume here as the
        // one `/` is on.)
        let data = |u: &String| !said.on_root(u) && self.luks_open.iter().any(|o| o.uuid == *u);
        let old = |t: &&String| names(t).iter().any(|(u, n)| taken.contains(n) && data(u));
        let conf = said.conf.iter().filter(|t| self.boots(said, t) && !old(t));
        let conf: Vec<(String, String)> = conf.flat_map(names).collect();
        let sure = conf.iter().find(|x| x.0 == l.uuid).map(|x| x.1.clone());
        let first = said.first(&l.uuid);
        let tab = |n: &String| -> Vec<&crate::mounts::CrypttabEntry> {
            said.crypttab.iter().filter(|e| e.name == *n).collect()
        };
        // Entries that agree are the configuration, but where the files are
        // MIXED, or crypttab has the name by a number that isn't this one's,
        // or, with one entry only, that another may have had.
        let dev = self.luks_dev(l)?;
        let only = |n: &String| {
            let mut numbers = tab(n);
            numbers.retain(|e| Self::numbered(&e.device));
            let its = |o: &LuksOpen| o.uuid == l.uuid || said.on_root(&o.uuid);
            let mut others = self.luks_open.iter().filter(|o| !its(o));
            self.only_entries(said, &l.uuid, n)
                && numbers.iter().all(|e| self.may_be(&e.device, dev))
                && (numbers.is_empty()
                    || self.boot_entries(said).len() > 1
                    || !others.any(|o| self.part(o) == self.part(l)))
        };
        let sure = sure.or_else(|| first.clone().filter(|n| !mixed && only(n)));
        // Against a name: the configuration has it for another volume, which
        // crypttab doesn't call otherwise; or crypttab has it for another, be
        // that here or, if the name isn't the configuration's, not.
        let theirs = |n: &String| {
            let other = |u: &String| *u != l.uuid && !said.mapped.contains_key(u);
            conf.iter().any(|(u, c)| c == n && other(u))
        };
        if sure.is_some() {
            let gone = |n: &String| tab(n).iter().all(|e| self.luks_at(&e.device).is_none());
            return sure.filter(|n| gone(n) && !theirs(n));
        }
        let (mut all, mut found) = (Vec::new(), Vec::new());
        for t in &said.entries {
            // What another system calls the volume of its own `/` is
            // nothing to this one.
            for (_, n) in names(t).into_iter().filter(|x| x.0 == l.uuid) {
                if !Self::its_root(t, &n) {
                    found.push(n.clone());
                }
                all.push(n);
            }
        }
        // Where they differ, the name stands only if the first file has it;
        // and where the files are MIXED, only if every entry has it, and no
        // file for another, be that here or not.
        let differ = all.iter().any(|n| *n != all[0]);
        let another = |n: &String| {
            let other = |t: &String| names(t).iter().any(|(u, c)| *u != l.uuid && c == n);
            said.files.iter().any(other)
        };
        let good = |n: &String| {
            !theirs(n)
                && tab(n).is_empty()
                && (!differ || first.as_ref() == Some(n))
                && (!mixed || self.only_entries(said, &l.uuid, n) && !another(n))
        };
        found.into_iter().find(good)
    }

    /// Whether the kernel command line LINE may boot the installed system: its
    /// `root=` isn't on another volume, or a mapping that isn't what it calls
    /// the one `/` is on.  A seed of the root's btrfs is another volume.
    fn boots(&self, said: &Said, line: &str) -> bool {
        let root = parse::cmdline_root(line).unwrap_or_default();
        let (its, others): (Vec<_>, Vec<_>) = parse::cmdline_luks_names(line)
            .into_iter()
            .partition(|(_, n)| Self::node(n) == root);
        if !its.is_empty() {
            let seed = |l: &LuksOpen| {
                let map = self.dev(&Self::node(&l.name));
                map.is_some_and(|d| self.is_seed(d))
            };
            let mut roots = said.roots.iter().filter(|(l, _)| !seed(l));
            return roots.any(|(l, _)| its.iter().any(|x| x.0 == l.uuid));
        }
        let tags = ["UUID=", "LABEL=", "PARTUUID=", "PARTLABEL="];
        let tagged = tags.iter().any(|k| root.starts_with(k));
        let otherwise =
            root.starts_with("/dev/mapper/") && others.iter().any(|(uuid, _)| said.on_root(uuid));
        // (A LUKS volume may have that name from the first reading.)
        let ours = self.luks_open.iter().any(|l| Self::node(&l.name) == root);
        !tagged && !otherwise
            || !ours
                && self
                    .resolve_spec(&root)
                    .is_some_and(|d| self.boots_from(&d))
    }

    /// Whether `/` is on D itself, with no layer between.
    fn holds_root(&self, d: &Dev) -> bool {
        self.mounted.as_ref().is_some_and(|r| self.is_on(r, d))
    }

    /// Whether the installed system boots with its `root=` on D: `/` is on D
    /// itself, and D is no seed of its btrfs, which Linux mounts by itself.
    fn boots_from(&self, d: &Dev) -> bool {
        self.holds_root(d) && !self.is_seed(d)
    }

    /// Whether ROOT is on D itself, with no layer between: D may be any device
    /// of its btrfs, a seed of that, or any of its pool.
    fn is_on(&self, root: &Root, d: &Dev) -> bool {
        match &root.at {
            RootAt::Dev { dev, .. } => d.name == *dev,
            RootAt::Btrfs { uuid, .. } => d.fstype == "btrfs" && self.of_btrfs(d, uuid),
            RootAt::Zfs { dataset, .. } => {
                d.fstype == "zfs_member" && dataset.split('/').next() == Some(d.label.as_str())
            }
        }
    }

    /// The device of the open LUKS volume L.
    fn luks_dev(&self, l: &LuksOpen) -> Option<&Dev> {
        let map = Self::node(&l.name);
        self.devs.iter().find(|d| d.children.contains(&map))
    }

    /// The LUKS volumes `/` is on, each with its device.
    fn root_volumes(&self) -> Vec<(LuksOpen, Dev)> {
        let on = |l: &LuksOpen| {
            let dev = self.luks_dev(l)?;
            Self::subtree(&self.devs, &Self::node(&l.name))
                .into_iter()
                .any(|d| self.holds_root(d))
                .then(|| (l.clone(), dev.clone()))
        };
        self.luks_open.iter().filter_map(on).collect()
    }

    /// Whether SPEC, on the kernel command line or in crypttab, may be the
    /// LUKS volume on DEV.  The kernel numbers /dev/sda2 and its like as it
    /// finds the disks, here maybe in another order: only the partition's
    /// number is the same.  A tag, a link or an LV's path has to be DEV's,
    /// and no other LUKS volume's.
    fn may_be(&self, spec: &str, dev: &Dev) -> bool {
        if let Some(k) = spec.strip_prefix("/dev/").filter(|k| !k.contains('/')) {
            return parse::partition_number(k) == parse::partition_number(&dev.kname);
        }
        self.devs
            .iter()
            .filter(|d| d.fstype == "crypto_LUKS")
            .all(|d| self.is_at(spec, d) == (d.name == dev.name))
    }

    /// Whether SPEC is a name of DEV's, be it another's too.
    fn is_at(&self, spec: &str, dev: &Dev) -> bool {
        self.resolve_among(std::slice::from_ref(dev), spec)
            .is_some_and(|d| d.name == dev.name)
    }

    /// Whether SPEC may be DEV's, be it another volume's as well: the
    /// partition table of a copied disk has the same tags.
    fn matches(&self, spec: &str, dev: &Dev) -> bool {
        self.may_be(spec, dev) || self.is_at(spec, dev)
    }

    /// The kernel command lines on the installed system's /boot, /efi and
    /// /boot/efi filesystems (loader entries, grub.cfg), and Limine's there,
    /// each mounted read-only at the probe directory for the look.
    fn boot_texts(&mut self) -> R<(Vec<String>, Vec<String>)> {
        let alt = self.o.altroot.clone();
        self.boot_texts_in(&alt, &mut BTreeSet::new())
    }

    /// `boot_texts` for the installed system at DIR (its fstab names the
    /// filesystems), each device once: those in SEEN are passed over, and
    /// those looked at are added.
    fn boot_texts_in(
        &mut self,
        dir: &str,
        seen: &mut BTreeSet<String>,
    ) -> R<(Vec<String>, Vec<String>)> {
        let fstab = self.read_in(dir, "etc/fstab").unwrap_or_default();
        let probe = self.probe_dir();
        let (mut out, mut limine) = (Vec::new(), Vec::new());
        for e in crate::mounts::parse_fstab(&fstab) {
            if !matches!(e.file.as_str(), "/boot" | "/efi" | "/boot/efi") {
                continue;
            }
            let Some(d) = self.resolve_spec(&e.spec) else {
                continue;
            };
            let mounted = self
                .mounts
                .iter()
                .any(|m| m.get_str("source") == Some(&d.name));
            if mounted
                || !matches!(d.fstype.as_str(), "vfat" | "ext2" | "ext3" | "ext4" | "xfs")
                || !seen.insert(d.name.clone())
            {
                continue;
            }
            self.h.mkdir(&probe).map_err(|e| Refusal {
                code: "mount_failed",
                text: format!("can't make {e}"),
                dev: None,
            })?;
            let opts = parse::clean_options(&d.fstype);
            let got = self.probe(
                &["mount", "-t", &d.fstype, "-o", opts, &d.name, &probe],
                &probe,
                |s| {
                    let mut t: Vec<String> = ["grub/grub.cfg", "grub2/grub.cfg"]
                        .iter()
                        .filter_map(|f| s.read_in(&probe, f))
                        .collect();
                    if let Some(dir) = s.in_root(&probe, "loader/entries") {
                        for f in s.h.list(&dir) {
                            if std::path::Path::new(&f)
                                .extension()
                                .is_some_and(|x| x == "conf")
                            {
                                t.extend(s.read_in(&probe, &format!("loader/entries/{f}")));
                            }
                        }
                    }
                    (t, s.limine_texts(&probe, ""))
                },
            )?;
            let (texts, more) = got.unwrap_or_default();
            out.extend(texts);
            limine.extend(more);
        }
        Ok((out, limine))
    }

    /// The device of ours an fstab or crypttab SPEC names.
    fn resolve_spec(&self, spec: &str) -> Option<Dev> {
        self.resolve_among(&self.devs, spec)
    }

    /// `resolve_spec`, a tag looked for on DEVS only.
    fn resolve_among(&self, devs: &[Dev], spec: &str) -> Option<Dev> {
        // KEY=VALUE, or KEY="VALUE" (libblkid takes off a pair of quotes
        // only: a GPT name may end in a quote, debian13-hostile's `data, "x"`).
        let tag = |key: &str| -> Option<(String, String)> {
            let v = spec.strip_prefix(&format!("{key}="))?;
            let v = v
                .strip_prefix('"')
                .and_then(|x| x.strip_suffix('"'))
                .unwrap_or(v);
            Some((key.to_string(), v.to_string()))
        };
        let by = |k: &str, v: &str| -> Option<Dev> {
            let mut all = devs.iter().filter(|d| {
                let f = match k {
                    "UUID" => &d.uuid,
                    "LABEL" => &d.label,
                    "PARTUUID" => &d.partuuid,
                    _ => &d.partlabel,
                };
                !f.is_empty() && (f == v || (k.contains("UUID") && f.eq_ignore_ascii_case(v)))
            });
            // (A btrfs has the label of the seed it is built on.)
            let first = all.clone().next();
            all.find(|d| !self.is_seed(d)).or(first).cloned()
        };
        for k in ["UUID", "LABEL", "PARTUUID", "PARTLABEL"] {
            if let Some((k, v)) = tag(k) {
                return by(&k, &v);
            }
        }
        for (dir, k) in [
            ("/dev/disk/by-uuid/", "UUID"),
            ("/dev/disk/by-label/", "LABEL"),
            ("/dev/disk/by-partuuid/", "PARTUUID"),
            ("/dev/disk/by-partlabel/", "PARTLABEL"),
        ] {
            if let Some(v) = spec.strip_prefix(dir) {
                return by(k, &parse::unhex_udev(v));
            }
        }
        if !spec.starts_with("/dev/") {
            return None;
        }
        if let Some(d) = self.dev(spec) {
            return Some(d.clone());
        }
        let rest = &spec[5..];
        if let Some((vg, lv)) = rest.split_once('/') {
            if !["mapper", "md", "disk", "zvol"].contains(&vg) && !lv.contains('/') {
                if let Some(d) = self.dev(&format!("/dev/mapper/{}", parse::dm_name(vg, lv))) {
                    return Some(d.clone());
                }
            }
        }
        let real = self.h.realpath(spec)?;
        // A link two devices ask for (by the WWN, of a disk by two paths or
        // a copy) is to one of them, maybe the one left out.
        let asks = |d: &&Dev| {
            self.h
                .read(&format!("/run/udev/data/b{}", d.majmin))
                .is_some_and(|t| {
                    crate::blockdev::parse_udev(&t)
                        .links
                        .iter()
                        .any(|l| l == spec)
                })
        };
        self.devs
            .iter()
            .find(|d| d.name == real || format!("/dev/{}", d.kname) == real)
            .or_else(|| self.devs.iter().find(asks))
            .cloned()
    }

    /// open-5: fstab's or crypttab's SPEC (for WHAT: "fstab: /srv/a"), a
    /// disk's kernel name, is read in this system's numbering of the disks,
    /// which the installed system's need not be: said, with the disk it
    /// took (a full restore puts each filesystem back where it was read
    /// from, but the backup's paths may be another disk's).
    fn kernel_name_note(&mut self, what: &str, spec: &str, d: &Dev) {
        if !crate::load::misread::kernel_disk_name(spec) {
            return;
        }
        let serial = self
            .devs
            .iter()
            .filter(|x| x.ty == "disk" && x.children.contains(&d.name))
            .flat_map(|x| self.serials(x))
            .next()
            .map_or_else(String::new, |s| format!(", on the disk with serial {s}"));
        self.note(format!(
            "{what} names {spec}, a kernel name, read as this system numbers the disks ({}{serial}); the installed system may number them otherwise, so check that this is the device it means (UUID=, LABEL= or PARTUUID= don't depend on the numbering)",
            d.name
        ));
    }

    /// open-5: fstab's `/` line, by a disk's kernel name (SPEC), names
    /// another device than the one the root was found on: this system
    /// numbers the disks otherwise than the installed one, and the dump
    /// would record / as that device's, so a restore would mount another
    /// filesystem at /.  Refused; there is no way past but fstab by UUID=.
    fn root_line(&self, spec: &str, root: &Root) -> R<()> {
        if !crate::load::misread::kernel_disk_name(spec) {
            return Ok(());
        }
        let (dev, uuid) = match &root.at {
            RootAt::Dev { dev, .. } => (
                dev.clone(),
                self.dev(dev).map(|d| d.uuid.clone()).unwrap_or_default(),
            ),
            RootAt::Btrfs { dev, uuid, .. } => (dev.clone(), uuid.clone()),
            RootAt::Zfs { .. } => return Ok(()),
        };
        // A name no device has here is no device: the dump resolves it to
        // nothing, and load mounts / from what was mounted there.
        let named = match self.resolve_spec(spec) {
            Some(d) => d.name,
            None => match self.h.realpath(spec) {
                Some(r) => r,
                None => return Ok(()),
            },
        };
        let same = named == dev
            || (!uuid.is_empty()
                && self
                    .dev(&named)
                    .is_some_and(|d| norm_uuid(&d.uuid) == norm_uuid(&uuid)));
        if same {
            return Ok(());
        }
        refuse_dev(
            "root_line_elsewhere",
            spec,
            format!(
                "fstab mounts / from {spec}, which is {named} as this system numbers the disks, but the installed system's root is on {dev}: the disks are numbered otherwise here, and the backup would record / on the wrong device; change fstab's / line to UUID= (or LABEL=, PARTUUID=) on the installed system, then back up again"
            ),
        )
    }

    // the rest of the tree ---------------------------------------------------

    /// Whether every directory on the way to TARGET (absolute, in the
    /// installed system) is a real directory under the altroot: a mount
    /// over a symbolic link would follow it, maybe out of the tree.
    fn safe_target(&self, target: &str) -> bool {
        let mut p = self.o.altroot.clone();
        for c in target.split('/').filter(|c| !c.is_empty()) {
            if c == "." || c == ".." {
                return false;
            }
            p.push('/');
            p.push_str(c);
            if !self.h.is_real_dir(&p) {
                return false;
            }
        }
        true
    }

    /// The pools' datasets to mount (dataset, its mount point under the
    /// altroot, the path in the installed system) and those with
    /// mountpoint `legacy` or `none` (dataset, mountpoint, key status) to
    /// look into when nothing mounts them (`look_into_unmounted`); what
    /// isn't backed up is listed in `unmounted` here.  Mounted by
    /// `mount_rest`, in one list with fstab's lines.
    #[allow(clippy::too_many_lines, clippy::type_complexity)]
    fn dataset_plan(
        &mut self,
        root: &Root,
    ) -> R<(Vec<(String, String, String)>, Vec<(String, String, String)>)> {
        let mut plan = Vec::new();
        let mut looks = Vec::new();
        if self.pools.is_empty() {
            return Ok((plan, looks));
        }
        let alt = self.o.altroot.clone();
        let root_ds = match &root.at {
            RootAt::Zfs { dataset, .. } => dataset.clone(),
            _ => String::new(),
        };
        let mut rows = self.zfs_rows(&["canmount", "keystatus", "mounted"], &["mountpoint"])?;
        // ZFS keeps a mountpoint's extra slashes, the kernel doesn't.
        for mp in rows.iter_mut().filter_map(|r| r.get_mut(4)) {
            *mp = crate::mounts::mount_point(mp);
        }
        rows.sort_by(|a, b| a.get(4).cmp(&b.get(4)));
        // The other boot environments (another dataset at / that can be
        // mounted): neither they nor their children (the HOWTO layout's
        // ROOT/ubuntu_X/var/lib) are the installed system's.  A canmount=off
        // dataset at / is a container, never mounted itself (Ubuntu's rpool
        // and rpool/USERDATA), and the root's own ancestors are none: their
        // children (the root's var, USERDATA's home) are the installed
        // system's.
        let inside = |ds: &str, b: &str| ds == b || ds.starts_with(&format!("{b}/"));
        let other_bes: Vec<String> = rows
            .iter()
            .filter(|r| {
                r.first()
                    .is_some_and(|d| *d != root_ds && !(root_ds.starts_with(&format!("{d}/"))))
                    && r.get(1).is_some_and(|c| c != "off")
                    && r.get(4).is_some_and(|m| *m == alt || m == "/")
            })
            .filter_map(|r| r.first().cloned())
            .collect();
        for r in rows {
            let [ds, cm, ks, mounted, mp] = r.as_slice() else {
                continue;
            };
            if *ds == root_ds {
                continue;
            }
            let real_mp = !matches!(mp.as_str(), "none" | "legacy" | "-");
            // The nearest boot environment above DS, the root's own children
            // being the root's (a BE nested in the root wins, being nearer).
            if let Some(be) = other_bes
                .iter()
                .filter(|b| inside(ds, b))
                .max_by_key(|b| b.len())
                .filter(|b| root_ds.is_empty() || !inside(ds, &root_ds) || b.len() > root_ds.len())
            {
                if real_mp {
                    let why = if be == ds {
                        format!(
                            "canmount={cm}, mountpoint /: another boot environment, not backed up"
                        )
                    } else {
                        format!("inside another boot environment ({be}): not backed up")
                    };
                    self.unmounted.push(
                        Obj::new()
                            .set("kind", "dataset")
                            .set("name", ds.as_str())
                            .set("why", why)
                            .build(),
                    );
                }
                continue;
            }
            // canmount=noauto with a legacy or none mountpoint is looked
            // into below like canmount=on (mount(8) takes it either way).
            if cm == "off" || (cm == "noauto" && real_mp) {
                if real_mp {
                    let why = if cm == "noauto" && *mp == alt {
                        format!(
                            "canmount={cm}, mountpoint /: another boot environment, not backed up"
                        )
                    } else {
                        format!("canmount={cm}: not mounted, not backed up")
                    };
                    self.unmounted.push(
                        Obj::new()
                            .set("kind", "dataset")
                            .set("name", ds.as_str())
                            .set("why", why)
                            .build(),
                    );
                }
                continue;
            }
            if !real_mp {
                // legacy: mounted by fstab, else by whatever mounts it
                // (a .mount unit, a script, Docker); none: by nothing.
                if matches!(mp.as_str(), "legacy" | "none") {
                    looks.push((ds.clone(), mp.clone(), ks.clone()));
                }
                continue;
            }
            if mounted == "yes" {
                continue;
            }
            if ks == "unavailable" {
                return refuse_dev("no_key", ds, format!("ZFS {ds}'s key isn't loaded"));
            }
            let Some(rel) = mp.strip_prefix(&alt).filter(|r| r.starts_with('/')) else {
                self.note(format!(
                    "ZFS {ds}'s mountpoint {mp} isn't under {alt}: not mounted"
                ));
                continue;
            };
            plan.push((ds.clone(), mp.clone(), rel.to_string()));
        }
        Ok((plan, looks))
    }

    /// The pools' ZFS volumes (a VM's disk, a swap), but a keystore, which
    /// `keystores` opened: each is listed in `unmounted`, as a backup holds
    /// files and load makes a volume again empty.  Nothing here needs them,
    /// so volumes that can't be listed stop nothing.  Their names.
    fn volumes(&mut self) -> Vec<String> {
        let mut names = Vec::new();
        if self.pools.is_empty() {
            return names;
        }
        let mut argv = vec![
            "zfs",
            "list",
            "-r",
            "-H",
            "-p",
            "-o",
            "name,volsize",
            "-t",
            "volume",
        ];
        let pools = self.pools.clone();
        argv.extend(pools.iter().map(String::as_str));
        let o = self.cmd(&argv);
        if !o.ok() {
            self.note(format!(
                "the pools' ZFS volumes can't be listed ({}): any there are aren't backed up",
                o.why()
            ));
        }
        for r in parse::tab_rows(&o.stdout) {
            let [name, size] = r.as_slice() else {
                continue;
            };
            if pools.iter().any(|p| *name == format!("{p}/keystore")) {
                continue;
            }
            let size = size.parse().map_or_else(
                |_| String::new(),
                |b| format!(" of {}", crate::report::human(b)),
            );
            self.unmounted.push(
                Obj::new()
                    .set("kind", "volume")
                    .set("name", name.as_str())
                    .set(
                        "why",
                        format!(
                            "a ZFS volume{size}: not backed up; a restore makes it again, empty"
                        ),
                    )
                    .build(),
            );
            names.push(name.clone());
        }
        names
    }

    /// The one of VOLUMES (`volumes`) that the device fstab's SPEC names
    /// is, or is a partition of: by the volume's own link, or by where
    /// udev's link of a tag leads.  A LUKS mapping's device is what
    /// crypttab has for it.
    fn volume_of(&self, spec: &str, volumes: &[String]) -> Option<String> {
        let tab = self.read_in(&self.o.altroot, "etc/crypttab");
        let tab = crate::mounts::parse_crypttab(&tab.unwrap_or_default());
        let luks = spec
            .strip_prefix("/dev/mapper/")
            .and_then(|n| tab.iter().find(|c| dm_escaped(&c.name) == n));
        let link = parse::udev_link(luks.map_or(spec, |c| &c.device));
        let real = self.h.realpath(&link);
        let on = |path: &str, dev: &str, part: &str| {
            path.strip_prefix(dev).is_some_and(|r| {
                r.is_empty()
                    || r.strip_prefix(part)
                        .is_some_and(|n| n.parse::<u32>().is_ok())
            })
        };
        volumes
            .iter()
            .find(|v| {
                // (udev's link has a + for a space.)
                let dev = format!("/dev/zvol/{}", v.replace(' ', "+"));
                on(&link, &dev, "-part")
                    || real
                        .as_ref()
                        .is_some_and(|r| self.h.realpath(&dev).is_some_and(|d| on(r, &d, "p")))
            })
            .cloned()
    }

    /// fstab's LINES whose device is no device (`parse::names_device`),
    /// passed over with a note, once the rest is mounted.  An image file or
    /// a directory of the installed system, or the directories mergerfs
    /// pools, are in the tree as they are; one the tree hasn't is listed in
    /// `unmounted`.  The others are shares and kernel views of a type
    /// `NOT_MOUNTED` hasn't.
    fn no_devices(&mut self, lines: &[crate::mounts::FstabEntry]) {
        let alt = self.o.altroot.clone();
        for e in lines {
            if !e.spec.starts_with('/')
                || e.spec.starts_with("//")
                || SHARES.contains(&e.vfstype.as_str())
            {
                self.note(format!(
                    "fstab: {} ({}, {}) is on no disk of this machine: not mounted, not backed up",
                    e.file, e.spec, e.vfstype
                ));
                continue;
            }
            let there = |p: &str| {
                self.view_path(p)
                    .unwrap_or_else(|| self.in_root(&alt, p))
                    .filter(|p| self.h.lexists(p))
            };
            let from = if e.vfstype == "mergerfs" {
                parse::mergerfs_branches(&e.spec)
            } else {
                vec![(e.spec.as_str(), e.spec.as_str())]
            };
            let gone: Vec<&str> = from
                .iter()
                .filter(|(_, at)| there(at).is_none())
                .map(|(name, _)| *name)
                .collect();
            if !gone.is_empty() {
                self.unmounted.push(
                    Obj::new()
                        .set("kind", "missing")
                        .set("name", e.file.as_str())
                        .set(
                            "why",
                            format!(
                                "fstab mounts it from {}, which isn't in the tree: not backed up",
                                gone.join(", ")
                            ),
                        )
                        .build(),
                );
                continue;
            }
            if from != [(e.spec.as_str(), e.spec.as_str())] {
                self.note(format!(
                    "fstab: {} is a mount of the directories {}: not mounted (they are in the tree, and backed up as such)",
                    e.file, e.spec
                ));
                continue;
            }
            let what = if there(&e.spec).is_some_and(|at| self.h.is_real_dir(&at)) {
                "directory"
            } else {
                "file"
            };
            self.note(format!(
                "fstab: {} is a mount of the {what} {}: not mounted (the {what} is in the tree, and backed up as one)",
                e.file, e.spec
            ));
        }
    }

    /// The dataset DS mounted at MP (REL in the installed system), once
    /// its parents are.
    fn mount_dataset(&mut self, ds: &str, mp: &str, rel: &str) -> R<()> {
        if is_mounted(self.h, mp) {
            self.note(format!(
                "ZFS {ds}: {rel} is mounted already, not mounted again"
            ));
            return Ok(());
        }
        if !self.safe_target(rel) {
            return refuse_dev(
                "target_unsafe",
                ds,
                format!(
                    "ZFS {ds}'s mount point {rel} isn't a directory in the installed system (or goes through a link)"
                ),
            );
        }
        self.mount_at("mount_failed", ds, mp, &["zfs", "mount", ds], "zfs", "ro")
    }

    /// The datasets with mountpoint `legacy` or `none` (canmount on or
    /// noauto) that no fstab line mounted: nothing here knows where the
    /// installed system has them (a .mount unit, a script, Docker's or
    /// LXD's own), so they aren't backed up.  Each is looked into
    /// read-only at the probe directory: one holding files is listed in
    /// `unmounted`, so the run doesn't pass over it in silence (load makes
    /// it empty); an empty one gets a note.
    fn look_into_unmounted(&mut self, looks: &[(String, String, String)]) -> R<()> {
        let probe = self.probe_dir();
        for (ds, mp, ks) in looks {
            if self
                .mounts
                .iter()
                .any(|m| m.get_str("source") == Some(ds.as_str()))
            {
                continue;
            }
            let what = if mp == "legacy" {
                "mountpoint=legacy and no fstab line (a .mount unit or a script mounts it?)"
            } else {
                "mountpoint=none"
            };
            let unmounted = |s: &mut Self, why: String| {
                s.unmounted.push(
                    Obj::new()
                        .set("kind", "dataset")
                        .set("name", ds.as_str())
                        .set("why", why)
                        .build(),
                );
            };
            if ks == "unavailable" {
                unmounted(
                    self,
                    format!("{what}, and its key isn't loaded: not mounted, not backed up"),
                );
                continue;
            }
            self.h.mkdir(&probe).map_err(|e| Refusal {
                code: "mount_failed",
                text: format!("can't make {e}"),
                dev: None,
            })?;
            let opts = if mp == "legacy" { "ro" } else { "ro,zfsutil" };
            let got = self.probe(
                &["mount", "-t", "zfs", "-o", opts, ds, &probe],
                &probe,
                |s| s.h.list(&probe).is_empty(),
            )?;
            match got {
                Some(true) => self.note(format!(
                    "ZFS {ds} ({what}) isn't mounted and holds no files: nothing to back up"
                )),
                Some(false) => unmounted(
                    self,
                    format!("{what}: not mounted, not backed up; it holds files"),
                ),
                None => unmounted(
                    self,
                    format!("{what}: won't mount to look into, not mounted, not backed up"),
                ),
            }
        }
        Ok(())
    }

    #[allow(clippy::too_many_lines)]
    fn mount_rest(&mut self, root: &Root) -> R<()> {
        let (datasets, looks) = self.dataset_plan(root)?;
        let volumes = self.volumes();
        let alt = self.o.altroot.clone();
        self.etc_upper(root)?;
        let fstab_rel = self.fstab_path(root);
        let text = self.read_in(&alt, &fstab_rel).unwrap_or_default();
        let root_dev = match &root.at {
            RootAt::Dev { dev, .. } => dev.clone(),
            _ => String::new(),
        };
        // The datasets and fstab's lines in one list, in path order, so
        // that a parent is mounted before what is below it, whichever
        // kind each is (a dataset at /home/media below an fstab /home is
        // mounted over /home's filesystem, not hidden under it).  At the
        // same path the dataset is mounted, the line passed over.  A
        // dataset whose mount point the line's filesystem hasn't is
        // mounted before it instead (`mount_hidden_first`).
        let lines = crate::mounts::parse_fstab(&text);
        let mut all_ds = datasets.clone();
        all_ds.sort_by(|a, b| a.2.cmp(&b.2));
        let line_files: Vec<String> = lines.iter().map(|e| e.file.clone()).collect();
        let mut early: BTreeSet<String> = BTreeSet::new();
        let mut items: Vec<(String, Item)> = datasets
            .into_iter()
            .map(|(ds, mp, rel)| (rel, Item::Dataset(ds, mp)))
            .collect();
        items.extend(lines.into_iter().map(|e| (e.file.clone(), Item::Line(e))));
        items.sort_by(|a, b| a.0.cmp(&b.0));
        let mut no_devices = Vec::new();
        for (rel, item) in items {
            let e = match item {
                Item::Dataset(ds, mp) => {
                    if !early.contains(&ds) {
                        self.mount_dataset(&ds, &mp, &rel)?;
                    }
                    continue;
                }
                Item::Line(e) => e,
            };
            let opts: Vec<&str> = e.options.split(',').collect();
            if e.file == "/" {
                self.root_line(&e.spec, root)?;
            }
            if e.file == "/" || e.file == "none" || !e.file.starts_with('/') {
                continue;
            }
            if root.abroot.is_some() && e.file == "/var" {
                continue;
            }
            if NOT_MOUNTED.contains(&e.vfstype.as_str())
                || e.vfstype.starts_with("fuse")
                || e.vfstype.starts_with("nfs")
            {
                continue;
            }
            if opts.iter().any(|o| *o == "bind" || *o == "rbind") {
                self.note(format!(
                    "fstab: {} is a bind mount: not mounted (what it shows is in the tree)",
                    e.file
                ));
                continue;
            }
            let target = format!("{alt}{}", e.file);
            if is_mounted(self.h, &target) {
                continue;
            }
            if e.vfstype == "zfs" {
                let pool = e.spec.split('/').next().unwrap_or("");
                if !self.pools.iter().any(|p| p == pool) {
                    return refuse_dev(
                        "not_internal",
                        &e.spec,
                        format!(
                            "fstab: {} is ZFS {}, which isn't in a pool on the internal disks",
                            e.file, e.spec
                        ),
                    );
                }
                if !self.safe_target(&e.file) {
                    return refuse_dev("target_unsafe", &e.spec, no_mount_point(&e.file));
                }
                self.mount_at(
                    "mount_failed",
                    &e.spec,
                    &target,
                    &["mount", "-t", "zfs", "-o", "ro", &e.spec, &target],
                    "zfs",
                    "ro",
                )?;
                early.extend(self.mount_hidden_first(
                    &e.file,
                    (e.spec.as_str(), "zfs", "ro"),
                    &all_ds,
                    &line_files,
                )?);
                continue;
            }
            let Some(d) = self.resolve_spec(&e.spec) else {
                if !parse::names_device(&e.spec) {
                    no_devices.push(e);
                    continue;
                }
                // On a ZFS volume, which is here but never opened, or in
                // LUKS on one: passed over where a device that isn't here is.
                if let Some(vol) = self.volume_of(&e.spec, &volumes) {
                    let why = format!("is on the ZFS volume {vol}, and volumes aren't opened");
                    if !self.o.allow_uncovered
                        && self.degraded.is_empty()
                        && !opts.iter().any(|o| matches!(*o, "nofail" | "noauto"))
                    {
                        return refuse_dev(
                            "zfs_unhandled",
                            &e.spec,
                            format!(
                                "fstab: {} ({}) {why}: it wouldn't be backed up",
                                e.file, e.spec
                            ),
                        );
                    }
                    self.unmounted.push(
                        Obj::new()
                            .set("kind", "filesystem")
                            .set("name", e.spec.as_str())
                            .set("fstype", e.vfstype.as_str())
                            .set("why", format!("fstab: {} {why}: not backed up", e.file))
                            .build(),
                    );
                    continue;
                }
                let mut why = format!("fstab: {} ({}) isn't on the internal disks", e.file, e.spec);
                // nofail, or noauto (never mounted at boot: an external
                // disk's line): its device away is no fault.
                if let Some(o) = ["nofail", "noauto"].into_iter().find(|o| opts.contains(o)) {
                    self.unmounted.push(
                        Obj::new()
                            .set("kind", "missing")
                            .set("name", e.file.as_str())
                            .set("why", format!("{} isn't here; {o}, so not mounted", e.spec))
                            .build(),
                    );
                    continue;
                }
                if !self.degraded.is_empty() {
                    self.note(format!(
                        "WARNING: {why}, and the machine is degraded: not mounted, not backed up"
                    ));
                    self.unmounted.push(
                        Obj::new()
                            .set("kind", "missing")
                            .set("name", e.file.as_str())
                            .set(
                                "why",
                                format!(
                                    "{} isn't here (a degraded machine's missing disk?)",
                                    e.spec
                                ),
                            )
                            .build(),
                    );
                    continue;
                }
                let here = (e.spec.starts_with('/')).then(|| self.h.realpath(&e.spec));
                let code = if let Some(real) = here.flatten() {
                    why += &format!(": it is {real}, on a disk left out (not given with --disk)");
                    "not_internal"
                } else {
                    let md = ["/dev/md", "/dev/disk/by-id/md-"];
                    let md = md.iter().any(|p| e.spec.starts_with(p));
                    if let Some(d) = self.marked.iter().find(|d| md && d.half()) {
                        why += &format!(
                            "; it may be a partition of the RAID1 that {} is a disk of, which isn't opened as that: in the installed system, name it by its UUID in /etc/fstab, shut down and try again",
                            d.dev
                        );
                    }
                    "fstab_device_missing"
                };
                return refuse_dev(code, &e.spec, why);
            };
            self.kernel_name_note(&format!("fstab: {}", e.file), &e.spec, &d);
            if d.name == root_dev {
                self.note(format!(
                    "fstab: {} is the root's own device: not mounted again",
                    e.file
                ));
                continue;
            }
            self.check_internal(&d.name)?;
            if let Some((why, way)) = self.seed_line(&d, &e.file, root, &text) {
                if !self.o.allow_uncovered {
                    return refuse_dev(
                        "btrfs_unhandled",
                        &d.name,
                        format!(
                            "{why}: not opened; {way}, or go on without what is on {} (--allow-uncovered), and try again",
                            e.file
                        ),
                    );
                }
                self.unmounted.push(
                    Obj::new()
                        .set("kind", "filesystem")
                        .set("name", d.name.as_str())
                        .set("fstype", d.fstype.as_str())
                        .set("why", format!("{why}: not backed up"))
                        .build(),
                );
                continue;
            }
            let fstype = if e.vfstype == "auto" {
                d.fstype.clone()
            } else {
                e.vfstype.clone()
            };
            if !MOUNTABLE.contains(&fstype.as_str()) {
                let why = format!(
                    "fstab mounts it at {} as {fstype}, which isn't mounted read-only here yet (no write-free mount of it proved)",
                    e.file
                );
                if !self.o.allow_uncovered {
                    return refuse_dev("fs_unhandled", &d.name, format!("{}: {why}", d.name));
                }
                self.unmounted.push(
                    Obj::new()
                        .set("kind", "filesystem")
                        .set("name", d.name.as_str())
                        .set("fstype", fstype.as_str())
                        .set("why", format!("{why}: not backed up"))
                        .build(),
                );
                continue;
            }
            if !self.safe_target(&e.file) {
                return refuse_dev("target_unsafe", &d.name, no_mount_point(&e.file));
            }
            let fat = if fstype == "vfat" {
                self.fat_defaults(&alt)
            } else {
                None
            };
            let o = parse::fs_options_fat(&fstype, &e.options, fat.as_ref());
            let used = self.mount_with_fstab(&d.name, &target, &fstype, &o)?;
            early.extend(self.mount_hidden_first(
                &e.file,
                (d.name.as_str(), fstype.as_str(), used.as_str()),
                &all_ds,
                &line_files,
            )?);
        }
        self.no_devices(&no_devices);
        self.look_into_unmounted(&looks)
    }

    /// After fstab's line at FILE was mounted from SRC (its type and the
    /// options it was mounted with): the datasets right below it whose
    /// mount point isn't a directory on its filesystem, and those below
    /// them.  `zfs mount` makes a missing mount point, so the installed
    /// system mounted those before FILE, which hides them there (a
    /// dataset mounted by zfs-mount.service, then an ext4 at its parent).
    /// They are mounted the same way here: FILE's mount undone, they
    /// mounted (refused, as ever, where the filesystem below has no
    /// directory either), FILE mounted again over them, and a note.  The
    /// backup then holds what the installed system shows at their path,
    /// as before audit open-4, instead of a refusal of the whole open.
    /// Their names, for `mount_rest` to pass over.
    fn mount_hidden_first(
        &mut self,
        file: &str,
        (src, fstype, opts): (&str, &str, &str),
        datasets: &[(String, String, String)],
        lines: &[String],
    ) -> R<Vec<String>> {
        let below = |r: &str, p: &str| r.starts_with(&format!("{}/", p.trim_end_matches('/')));
        let mut hidden: Vec<&(String, String, String)> = Vec::new();
        for d in datasets.iter().filter(|d| below(&d.2, file)) {
            if hidden.iter().any(|h| below(&d.2, &h.2)) {
                hidden.push(d);
                continue;
            }
            // Below another mount below FILE: on that one's filesystem.
            let between = datasets
                .iter()
                .map(|o| &o.2)
                .chain(lines)
                .any(|o| below(&d.2, o) && below(o, file));
            if !between && !is_mounted(self.h, &d.1) && !self.safe_target(&d.2) {
                hidden.push(d);
            }
        }
        if hidden.is_empty() {
            return Ok(Vec::new());
        }
        let target = format!("{}{file}", self.o.altroot);
        let step = Step::Mount {
            target: target.clone(),
        };
        if let Err(e) = close::undo(self.h, &step) {
            return refuse("close_failed", e);
        }
        self.unrecord(&step);
        if let Some(i) = self
            .mounts
            .iter()
            .rposition(|m| m.get_str("target") == Some(file))
        {
            self.mounts.remove(i);
        }
        for (ds, mp, rel) in &hidden {
            self.mount_dataset(ds, mp, rel)?;
            if hidden.iter().any(|h| below(rel, &h.2)) {
                continue;
            }
            let files = !self.h.list(mp).is_empty();
            self.note(format!(
                "{}ZFS {ds}'s mount point {rel} isn't a directory on fstab's {file} ({src}), so the installed system mounts {file} over it: mounted before {file}, as there, its files are hidden under {file}{}",
                if files { "WARNING: " } else { "" },
                if files {
                    " and not backed up"
                } else {
                    " (it holds none)"
                }
            ));
        }
        self.mount_at(
            "mount_failed",
            src,
            &target,
            &["mount", "-t", fstype, "-o", opts, src, &target],
            fstype,
            opts,
        )?;
        Ok(hidden.iter().map(|h| h.0.clone()).collect())
    }

    /// The installed kernel's vfat defaults (`parse::fat_defaults`), from
    /// the config of the newest kernel the root holds (/boot/config-*,
    /// /usr/lib/modules/*/config, /lib/modules/*/config; /boot is mounted
    /// before an ESP below it, fstab's lines go in path order); None when
    /// none is there (Arch keeps it in /proc/config.gz only).
    fn fat_defaults(&self, alt: &str) -> Option<parse::FatDefaults> {
        let mut found: Vec<(String, String)> = Vec::new();
        if let Some(dir) = self.in_root(alt, "boot") {
            for f in self.h.list(&dir) {
                if let Some(v) = f.strip_prefix("config-") {
                    found.push((v.to_string(), format!("boot/{f}")));
                }
            }
        }
        for m in ["usr/lib/modules", "lib/modules"] {
            if let Some(dir) = self.in_root(alt, m) {
                for v in self.h.list(&dir) {
                    found.push((v.clone(), format!("{m}/{v}/config")));
                }
            }
        }
        found.sort_by(|a, b| crate::sys::natural_cmp(&b.0, &a.0));
        found
            .iter()
            .find_map(|(_, rel)| parse::fat_defaults(&self.read_in(alt, rel)?))
    }

    /// `ABRoot`'s /etc overlay: the running system mounts its present
    /// root's upper directory (/var/lib/abroot/etc/LABEL, on /var, mounted
    /// by now) over /etc; this mounts nothing over the tree (the backup
    /// reads the lower /etc, the tree load restores, abroot.rs' ROOT_NOTE)
    /// but records the upper in the state file, through which a dump
    /// chrooted into the altroot reads /etc as the running system's
    /// (`crate::sys::SourceChroot`).
    fn etc_upper(&mut self, root: &Root) -> R<()> {
        let Some(l) = &root.abroot else {
            return Ok(());
        };
        let rel = format!("var/lib/abroot/etc/{l}");
        let at = format!("{}/{rel}", self.o.altroot);
        if self.in_root(&self.o.altroot, &rel).as_deref() != Some(at.as_str())
            || !self.h.is_real_dir(&at)
        {
            self.note(format!(
                "ABRoot: no /etc overlay upper {rel} (a real directory) in the root: a dump reads the lower /etc"
            ));
            return Ok(());
        }
        self.state.etc_upper = Some(rel.clone());
        self.save()?;
        self.note(format!(
            "ABRoot: /etc's overlay upper is {rel}: a dump in the altroot reads /etc through it"
        ));
        Ok(())
    }

    /// SRC mounted at TARGET with OPTS, fstab's options for it
    /// (`parse::fs_options`); when that mount fails and OPTS aren't
    /// `parse::fallback_options`' (an option the stick's kernel doesn't
    /// take), with those, and a note.  btrfs's are its own either way.
    /// The options it was mounted with.
    fn mount_with_fstab(&mut self, src: &str, target: &str, fstype: &str, opts: &str) -> R<String> {
        let clean = parse::fallback_options(fstype, opts);
        let clean = clean.as_str();
        let first = self.mount_at(
            "mount_failed",
            src,
            target,
            &["mount", "-t", fstype, "-o", opts, src, target],
            fstype,
            opts,
        );
        match first {
            Err(r) if fstype != "btrfs" && opts != clean => {
                self.note(format!(
                    "{src} won't mount at {target} with fstab's options ({}): mounted with {clean} alone",
                    r.text
                ));
                self.mount_at(
                    "mount_failed",
                    src,
                    target,
                    &["mount", "-t", fstype, "-o", clean, src, target],
                    fstype,
                    clean,
                )
                .map(|()| clean.to_string())
            }
            r => r.map(|()| opts.to_string()),
        }
    }

    /// Every disk under DEV (`lsblk -s`, through every layer) is one of
    /// the internal disks.
    fn check_internal(&self, dev: &str) -> R<()> {
        let out = self.must(
            "command_failed",
            &["lsblk", "-J", "-s", "-p", "-o", "NAME,KNAME,TYPE", dev],
        )?;
        let disks = parse::disks_under(&out).unwrap_or_default();
        if disks.is_empty() || disks.iter().any(|d| !self.disks.contains(d)) {
            return refuse_dev(
                "not_internal",
                dev,
                format!(
                    "{dev} stands on {}, not only on the internal disks given",
                    if disks.is_empty() {
                        "no disk".into()
                    } else {
                        disks.join(" ")
                    }
                ),
            );
        }
        Ok(())
    }

    /// D8: btrfs subvolumes neither mounted nor inside a mounted one are
    /// named; then the top-level mounts go, so the dump sees only the tree.
    fn subvolumes_and_tops(&mut self) -> R<()> {
        let alt = self.o.altroot.clone();
        let mi = crate::mounts::parse_mountinfo(
            &self.h.read("/proc/self/mountinfo").unwrap_or_default(),
        );
        for f in self.btrfs.clone() {
            let mounted: Vec<String> = mi
                .iter()
                .filter(|m| {
                    m.fstype == "btrfs"
                        && (m.target == alt || m.target.starts_with(&format!("{alt}/")))
                })
                .filter(|m| {
                    self.resolve_spec(&m.source)
                        .is_some_and(|d| d.uuid == f.uuid)
                })
                .map(|m| m.root.trim_start_matches('/').to_string())
                .collect();
            for s in &f.subvols {
                let shown = mounted
                    .iter()
                    .any(|m| m.is_empty() || s.path == *m || s.path.starts_with(&format!("{m}/")));
                if !shown {
                    self.unmounted.push(
                        Obj::new()
                            .set("kind", "subvolume")
                            .set("name", s.path.as_str())
                            .set("fs", f.uuid.as_str())
                            .set("id", s.id)
                            .set("why", "neither mounted nor inside a mounted subvolume: not backed up (D8)")
                            .build(),
                    );
                }
            }
            if let Some(top) = &f.top {
                self.unmount_last(top)?;
            }
        }
        Ok(())
    }

    /// Every filesystem on the internal disks, through the stack, is
    /// mounted in the tree, but swap; else the run stops naming them (or,
    /// with --allow-uncovered, they are listed).
    fn coverage(&mut self) -> R<()> {
        let alt = self.o.altroot.clone();
        let mi = crate::mounts::parse_mountinfo(
            &self.h.read("/proc/self/mountinfo").unwrap_or_default(),
        );
        let ours: Vec<&crate::mounts::Mount> = mi
            .iter()
            .filter(|m| m.target == alt || m.target.starts_with(&format!("{alt}/")))
            .collect();
        let abroot = self
            .root
            .as_ref()
            .and_then(|r| r.get_str("abroot"))
            .map(str::to_string);
        for h in &self.unshown {
            self.unmounted.push(
                Obj::new()
                    .set("kind", "filesystem")
                    .set("name", h.name.as_str())
                    .set("fstype", h.fstype)
                    .set("why", format!("{}: not opened, not backed up", h.what))
                    .build(),
            );
        }
        let mut missing = Vec::new();
        // What to do about the halves of an array among them.
        let mut ways = BTreeSet::new();
        for d in self.devs.clone() {
            if d.fstype.is_empty() || CONTAINERS.contains(&d.fstype.as_str()) {
                continue;
            }
            // ABRoot's other root: the next update's, written over then;
            // listed like another boot environment (stick-stacks.md's
            // coverage exceptions).
            if let Some(present) = &abroot {
                if matches!(d.label.as_str(), "vos-a" | "vos-b") && d.label != *present {
                    self.unmounted.push(
                        Obj::new()
                            .set("kind", "filesystem")
                            .set("name", d.name.as_str())
                            .set("fstype", d.fstype.as_str())
                            .set(
                                "why",
                                format!(
                                    "ABRoot's other root ({}; the present one is {present}): not backed up",
                                    d.label
                                ),
                            )
                            .build(),
                    );
                    continue;
                }
            }
            if self.unmounted.iter().any(|u| {
                u.get_str("kind") == Some("filesystem") && u.get_str("name") == Some(&d.name)
            }) {
                continue;
            }
            if self.old_fat(&d) {
                continue;
            }
            // An ESP copy (D9, E2): mounted on the stick, outside the tree,
            // and backed up from there.
            if self.state.tree_esps.iter().any(|e| e.dev == d.kname) {
                continue;
            }
            if d.fstype == "swap" {
                self.unmounted.push(
                    Obj::new()
                        .set("kind", "swap")
                        .set("name", d.name.as_str())
                        .set("why", "swap: nothing to back up")
                        .build(),
                );
                continue;
            }
            let covers = |d: &Dev| {
                ours.iter().any(|m| {
                    if d.fstype == "btrfs" {
                        m.fstype == "btrfs"
                            && self
                                .resolve_spec(&m.source)
                                .is_some_and(|x| self.of_btrfs(d, &x.uuid))
                    } else {
                        m.source == d.name
                            || m.devno == d.majmin
                            || self
                                .h
                                .realpath(&m.source)
                                .is_some_and(|r| r == format!("/dev/{}", d.kname))
                    }
                })
            };
            if covers(&d) {
                continue;
            }
            // A copy of one that is, or another path to it.
            let twin = self
                .devs
                .iter()
                .find(|x| x.name != d.name && !d.uuid.is_empty() && x.uuid == d.uuid && covers(x))
                .map(|x| x.name.clone());
            let of = twin.map_or_else(String::new, |x| {
                let how = if let Pair::Halves(words) = self.pair(&x, &d.name) {
                    ways.insert(format!("; {}", words.way));
                    words.why
                } else {
                    self.copy_words(&x, &d.name)
                };
                format!(", with {x}'s UUID: {how}")
            });
            if self.o.allow_uncovered {
                self.unmounted.push(
                    Obj::new()
                        .set("kind", "filesystem")
                        .set("name", d.name.as_str())
                        .set("fstype", d.fstype.as_str())
                        .set(
                            "why",
                            format!("the installed system doesn't mount it{of}: not backed up"),
                        )
                        .build(),
                );
            } else {
                missing.push(format!("{} ({}{of})", d.name, d.fstype));
            }
        }
        if missing.is_empty() {
            return Ok(());
        }
        refuse(
            "uncovered",
            format!(
                "the installed system doesn't mount {}, so it wouldn't be backed up{} (--allow-uncovered lists it instead)",
                missing.join(", "),
                ways.into_iter().collect::<String>()
            ),
        )
    }

    /// Nothing started on an array while the rest opened; the state saved.
    fn final_checks(&mut self) -> R<()> {
        for m in self.md_open.clone() {
            let k = self
                .h
                .realpath(&m.dev)
                .and_then(|r| r.rsplit('/').next().map(str::to_string))
                .unwrap_or_default();
            let st = self
                .h
                .read(&format!("/sys/block/{k}/md/array_state"))
                .unwrap_or_default();
            let sa = self
                .h
                .read(&format!("/sys/block/{k}/md/sync_action"))
                .unwrap_or_default();
            if st.trim() != "readonly" || !matches!(sa.trim(), "" | "idle" | "frozen") {
                return refuse_dev(
                    "md_busy",
                    &m.dev,
                    format!(
                        "md {} is {}/{}: something started on it",
                        m.dev,
                        st.trim(),
                        sa.trim()
                    ),
                );
            }
        }
        self.save()
    }
}

fn root_words(r: &Root) -> String {
    match &r.at {
        RootAt::Dev { dev, fstype } => format!("{dev} ({fstype})"),
        RootAt::Btrfs { dev, path, .. } => format!(
            "{dev} subvolume {}",
            if path.is_empty() { "<top>" } else { path }
        ),
        RootAt::Zfs { dataset, .. } => format!("ZFS {dataset}"),
    }
}

fn root_json(r: &Root, os: &Value) -> Value {
    let o = match &r.at {
        RootAt::Dev { dev, fstype } => Obj::new()
            .set("kind", "dev")
            .set("dev", dev.as_str())
            .set("fstype", fstype.as_str()),
        RootAt::Btrfs {
            dev,
            uuid,
            id,
            path,
        } => Obj::new()
            .set("kind", "btrfs")
            .set("dev", dev.as_str())
            .set("fstype", "btrfs")
            .set("uuid", uuid.as_str())
            .set("subvol", path.as_str())
            .set("subvol_id", *id),
        RootAt::Zfs { dataset, .. } => Obj::new()
            .set("kind", "zfs")
            .set("dataset", dataset.as_str())
            .set("fstype", "zfs"),
    };
    o.set("abroot", r.abroot.clone())
        .set("os", os.clone())
        .build()
}
