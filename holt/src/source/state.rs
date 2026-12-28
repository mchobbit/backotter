//! The state file, `/run/bko-holt/source.json`: every step `source open`
//! took, in order, each recorded before it is taken, so `close` (or open's
//! own clean-up) undoes them last first, after a crash too.

use super::host::Host;
use crate::json::{Obj, Value};

pub const FORMAT: &str = "bko-holt-source-state";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    /// `blockdev --setro` on a disk; undone by `--setrw`, last of all.
    SetRo { dev: String },
    /// `btrfs device scan --forget`, then the internal members scanned;
    /// undone by forgetting again.
    BtrfsScan,
    /// An md array assembled read-only; `mdadm --stop`.  MEMBERS (the
    /// devices given to `--assemble`) find it when DEV's link isn't there:
    /// udev makes no `/dev/md/NAME` for an array left inactive.  DEV is
    /// empty where something had that name before (`Opener::act`).
    Md { dev: String, members: Vec<String> },
    /// A LUKS mapping opened read-only; `cryptsetup close`.
    Luks { name: String },
    /// A volume group's LVs activated read-only; `vgchange -an` with the
    /// same `--config` (only the internal PVs seen).
    Vg { vg: String, config: String },
    /// A device-mapper device made by hand (a read-only thin pool or thin
    /// LV); `dmsetup remove`.
    Dm { name: String },
    /// A pool imported read-only; `zpool export`, only while the pool of
    /// that name here has this ID (its GUID; empty in an older state file).
    Pool { pool: String, id: String },
    /// A read-only mount; `umount`.
    Mount { target: String },
    /// `FreeBSD`'s (`super::freebsd`), which says what was mounted there: the
    /// close undoes that one, and nothing else at the same place.  FSID is the
    /// file system's ID (`fsstat::Mounted`), empty until it is mounted.
    MountOf {
        target: String,
        source: String,
        fsid: String,
    },
}

impl Step {
    pub fn to_json(&self) -> Value {
        match self {
            Self::SetRo { dev } => Obj::new().set("kind", "set_ro").set("dev", dev.as_str()),
            Self::BtrfsScan => Obj::new().set("kind", "btrfs_scan"),
            Self::Md { dev, members } => Obj::new()
                .set("kind", "md")
                .set("dev", dev.as_str())
                .set("members", members.clone()),
            Self::Luks { name } => Obj::new().set("kind", "luks").set("name", name.as_str()),
            Self::Vg { vg, config } => Obj::new()
                .set("kind", "vg")
                .set("vg", vg.as_str())
                .set("config", config.as_str()),
            Self::Dm { name } => Obj::new().set("kind", "dm").set("name", name.as_str()),
            Self::Pool { pool, id } => Obj::new()
                .set("kind", "pool")
                .set("pool", pool.as_str())
                .set("id", id.as_str()),
            Self::Mount { target } => Obj::new()
                .set("kind", "mount")
                .set("target", target.as_str()),
            Self::MountOf {
                target,
                source,
                fsid,
            } => Obj::new()
                .set("kind", "mount")
                .set("target", target.as_str())
                .set("source", source.as_str())
                .set("fsid", fsid.as_str()),
        }
        .build()
    }

    pub fn from_json(v: &Value) -> Option<Self> {
        let s = |k: &str| v.get_str(k).map(str::to_string);
        Some(match v.get_str("kind")? {
            "set_ro" => Self::SetRo { dev: s("dev")? },
            "btrfs_scan" => Self::BtrfsScan,
            "md" => Self::Md {
                dev: s("dev")?,
                members: v
                    .get_arr("members")
                    .map(|a| {
                        a.iter()
                            .filter_map(|m| m.as_str().map(str::to_string))
                            .collect()
                    })
                    .unwrap_or_default(),
            },
            "luks" => Self::Luks { name: s("name")? },
            "vg" => Self::Vg {
                vg: s("vg")?,
                config: s("config")?,
            },
            "dm" => Self::Dm { name: s("name")? },
            "pool" => Self::Pool {
                pool: s("pool")?,
                id: s("id").unwrap_or_default(),
            },
            "mount" => match s("source") {
                Some(source) => Self::MountOf {
                    target: s("target")?,
                    source,
                    fsid: s("fsid").unwrap_or_default(),
                },
                None => Self::Mount {
                    target: s("target")?,
                },
            },
            _ => return None,
        })
    }

    /// The command that undoes it, as the log and the documents show it.
    pub fn undo_words(&self) -> String {
        match self {
            Self::SetRo { dev } => format!("blockdev --setrw {dev}"),
            Self::BtrfsScan => "btrfs device scan --forget".into(),
            Self::Md { dev, members } if dev.is_empty() => {
                format!("mdadm --stop (the array on {})", members.join(" "))
            }
            Self::Md { dev, .. } => format!("mdadm --stop {dev}"),
            Self::Luks { name } => format!("cryptsetup close {name}"),
            Self::Vg { vg, .. } => format!("vgchange -an {vg}"),
            Self::Dm { name } => format!("dmsetup remove {name}"),
            Self::Pool { pool, .. } => format!("zpool export {pool}"),
            Self::Mount { target } => format!("umount {target}"),
            Self::MountOf { target, .. } => super::shell_words(&["umount", target]),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct State {
    pub path: String,
    pub altroot: String,
    /// The installed system's /etc overlay upper directory, relative to
    /// its root (`ABRoot`'s var/lib/abroot/etc/LABEL): a dump chrooted into
    /// the altroot reads /etc through it (`crate::sys::SourceChroot`).
    pub etc_upper: Option<String>,
    /// The ESPs the installed system never mounts, mounted on the stick
    /// outside the tree (`at`) for the backup to put under
    /// `crate::boot::TREE_ESP_DIR` (D9, E2): what a dump chrooted into the
    /// altroot lists there (`crate::sys::SourceChroot::tree_esps`).
    pub tree_esps: Vec<crate::sys::TreeEsp>,
    /// The inactive ZFS boot environments' datasets, mounted on the stick
    /// outside the tree (`at`) for the backup to put under
    /// `crate::zfs_be::BE_DIR` (F6, the user 2026-12-16): what a dump
    /// chrooted into the altroot takes for unmounted
    /// (`crate::sys::SourceChroot::tree_bes`).
    pub tree_bes: Vec<crate::sys::TreeBe>,
    /// What the installed system mounts over its own root from directories
    /// of it (deepin 25's layers, `open`'s `deepin`): a dump chrooted into
    /// the altroot mounts them for itself (`super::view::enter`).  Empty on
    /// every other system.
    pub view: Vec<View>,
    /// The open that wrote this hasn't finished (FreeBSD's, `super::freebsd`):
    /// with nobody holding the lock it was killed, and the next open closes
    /// what it left.
    pub opening: bool,
    pub steps: Vec<Step>,
}

/// One mount the installed system makes over its root from directories
/// already in it: at AT, DIRS as an overlay's read-only layers, the upper
/// first, or a bind mount when there is one.  Paths are from its root, with
/// no `/` at either end.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct View {
    pub at: String,
    pub dirs: Vec<String>,
}

/// A state document's `view`; empty when there is none, or when any path in
/// it isn't a plain one of the bytes deepin's names have (an overlay's
/// options are a list by `,` and `:`).
pub fn view_of(v: &Value) -> Vec<View> {
    let ok = |p: &str| {
        p.split('/').all(|c| {
            !matches!(c, "" | "." | "..")
                && c.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'))
        })
    };
    v.get_arr("view")
        .map(Vec::as_slice)
        .unwrap_or_default()
        .iter()
        .map(|x| {
            let at = x.get_str("at").filter(|p| ok(p))?.to_string();
            let dirs = x
                .get_arr("dirs")?
                .iter()
                .map(|d| d.as_str().filter(|p| ok(p)).map(str::to_string))
                .collect::<Option<Vec<String>>>()?;
            (!dirs.is_empty()).then_some(View { at, dirs })
        })
        .collect::<Option<Vec<View>>>()
        .unwrap_or_default()
}

/// The state's `tree_esps` as JSON.
pub fn tree_esps_json(e: &[crate::sys::TreeEsp]) -> Vec<Value> {
    e.iter()
        .map(|x| {
            Obj::new()
                .set("dev", x.dev.as_str())
                .set("path", x.path.as_str())
                .set("options", x.options.as_str())
                .set("at", x.at.as_str())
                .build()
        })
        .collect()
}

/// The state's `tree_bes` as JSON.
pub fn tree_bes_json(e: &[crate::sys::TreeBe]) -> Vec<Value> {
    e.iter()
        .map(|x| {
            Obj::new()
                .set("dataset", x.dataset.as_str())
                .set("path", x.path.as_str())
                .set("options", x.options.as_str())
                .set("at", x.at.as_str())
                .build()
        })
        .collect()
}

/// Whether a `tree_bes` entry, dataset DATASET backed up as PATH from AT,
/// is one the state keeps: each of them a path of components that are
/// printable ASCII without a comma or backslash, none empty, `.` or `..`,
/// PATH right under `crate::zfs_be::BE_DIR` and AT absolute.  Source open
/// mounts no other (`Opener::inactive_bes`), so its dump and its state
/// agree.
pub fn tree_be_kept(dataset: &str, path: &str, at: &str) -> bool {
    let plain = |p: &str| {
        !p.is_empty()
            && p.split('/').all(|c| {
                !matches!(c, "" | "." | "..")
                    && c.bytes().all(|b| b.is_ascii_graphic() && b != b',' && b != b'\\')
            })
    };
    plain(dataset)
        && path
            .strip_prefix(crate::zfs_be::BE_DIR)
            .and_then(|p| p.strip_prefix('/'))
            .is_some_and(plain)
        && at.strip_prefix('/').is_some_and(plain)
}

/// A state document's `tree_bes`: the entries with a dataset name of
/// plain components, a path under `crate::zfs_be::BE_DIR` and an `at` that
/// are absolute paths of plain components (no `.` or `..`); anything else
/// is left out.
pub fn tree_bes_of(v: &Value) -> Vec<crate::sys::TreeBe> {
    v.get_arr("tree_bes")
        .map(Vec::as_slice)
        .unwrap_or_default()
        .iter()
        .filter_map(|x| {
            let dataset = x.get_str("dataset")?;
            let path = x.get_str("path")?;
            let at = x.get_str("at")?;
            tree_be_kept(dataset, path, at).then(|| crate::sys::TreeBe {
                dataset: dataset.to_string(),
                path: path.to_string(),
                options: x.get_str("options").unwrap_or("ro").to_string(),
                at: at.to_string(),
            })
        })
        .collect()
}

/// A state document's `tree_esps`: the entries with a device that is a
/// plain kernel name, a path right under `crate::boot::TREE_ESP_DIR` and,
/// when there is one, an `at` that is an absolute path with no `.` or `..`
/// in it; anything else is left out.
pub fn tree_esps_of(v: &Value) -> Vec<crate::sys::TreeEsp> {
    let dir = format!("{}/", crate::boot::TREE_ESP_DIR);
    v.get_arr("tree_esps")
        .map(Vec::as_slice)
        .unwrap_or_default()
        .iter()
        .filter_map(|x| {
            let dev = x.get_str("dev")?;
            let path = x.get_str("path")?;
            let key = path.strip_prefix(&dir)?;
            let ok = |s: &str| {
                !s.is_empty()
                    && s != "."
                    && s != ".."
                    && s.bytes()
                        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
            };
            let at = x.get_str("at").unwrap_or_default();
            let at_ok = at.is_empty()
                || (at.starts_with('/') && at[1..].split('/').all(&ok));
            (ok(dev) && ok(key) && at_ok).then(|| crate::sys::TreeEsp {
                dev: dev.to_string(),
                path: path.to_string(),
                options: x.get_str("options").unwrap_or("ro").to_string(),
                at: at.to_string(),
            })
        })
        .collect()
}

impl State {
    pub fn to_json(&self) -> Value {
        Obj::new()
            .set("format", FORMAT)
            .set("schema", 1u64)
            .set("version", env!("CARGO_PKG_VERSION"))
            .set("altroot", self.altroot.as_str())
            .set_some("etc_upper", self.etc_upper.as_deref())
            .set_some(
                "tree_esps",
                (!self.tree_esps.is_empty()).then(|| tree_esps_json(&self.tree_esps)),
            )
            .set_some(
                "tree_bes",
                (!self.tree_bes.is_empty()).then(|| tree_bes_json(&self.tree_bes)),
            )
            .set_some(
                "view",
                (!self.view.is_empty()).then(|| {
                    self.view
                        .iter()
                        .map(|v| {
                            Obj::new()
                                .set("at", v.at.as_str())
                                .set("dirs", v.dirs.clone())
                                .build()
                        })
                        .collect::<Vec<_>>()
                }),
            )
            .set_some("opening", self.opening.then_some(true))
            .set(
                "steps",
                self.steps.iter().map(Step::to_json).collect::<Vec<_>>(),
            )
            .build()
    }

    /// PATH's state; Ok(None) when there is no file.
    ///
    /// # Errors
    ///
    /// Why the file there can't be read as one.
    pub fn load(h: &dyn Host, path: &str) -> Result<Option<Self>, String> {
        if !h.lexists(path) {
            return Ok(None);
        }
        let text = h
            .read(path)
            .ok_or_else(|| format!("{path} can't be read"))?;
        let v =
            crate::json::parse(&text).map_err(|e| format!("{path} isn't JSON: {}", e.message))?;
        if v.get_str("format") != Some(FORMAT) || v.get_u64("schema") != Some(1) {
            return Err(format!("{path} isn't a {FORMAT} document of schema 1"));
        }
        let altroot = v
            .get_str("altroot")
            .ok_or_else(|| format!("{path} names no altroot"))?
            .to_string();
        let mut steps = Vec::new();
        for s in v.get_arr("steps").map(Vec::as_slice).unwrap_or_default() {
            steps.push(Step::from_json(s).ok_or_else(|| {
                format!(
                    "{path} has a step this bko-holt doesn't know: {}",
                    s.compact()
                )
            })?);
        }
        Ok(Some(Self {
            path: path.to_string(),
            altroot,
            etc_upper: v.get_str("etc_upper").map(str::to_string),
            tree_esps: tree_esps_of(&v),
            tree_bes: tree_bes_of(&v),
            view: view_of(&v),
            opening: v.get_bool("opening") == Some(true),
            steps,
        }))
    }

    /// Writes the file.  NEW: the first write, which fails when a file is
    /// there already (another open).
    ///
    /// # Errors
    ///
    /// Why it couldn't be written.
    pub fn save(&self, h: &dyn Host, new: bool) -> Result<(), String> {
        h.write_private(&self.path, &self.to_json().pretty(), new)
    }
}
