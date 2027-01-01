//! The machine `load` runs on: its disks, what's on them and what's in use,
//! and which of them each source disk goes to (layload.md, "Safety" and
//! "Mapping disks").

use super::codes::{Note, NoteCode, Notes, Problem, ProblemCode, Problems};
use super::fit::{self, Fit};
use super::layout::{Disk, Layout};
use super::{Options, RUN_DIR, Stage};
use crate::blockdev::{self, BlockDev, Kind};
use crate::mounts::{self, Mount};
use crate::parttable::{self, Table};
use crate::sys::Sys;
use std::borrow::Cow;

/// Where a live system mounts the medium it booted from.
const MEDIUM_MOUNTS: [&str; 4] = [
    "/cdrom",
    "/run/live/medium",
    "/lib/live/mount/medium",
    "/run/initramfs/live",
];
/// The rescue stick's config partition (stick-config.md).
const STICK_CONFIG_LABEL: &str = "BACKOTTER";

pub struct TargetDisk {
    pub b: BlockDev,
    pub parts: Vec<BlockDev>,
    pub table: Option<Table>,
    /// Signatures found on the disk or its partitions (filesystems,
    /// containers, pool labels), as "vdb1: ext4 UUID=...".
    pub signatures: Vec<String>,
    /// Filesystem and container UUIDs on the disk or its partitions.
    pub uuids: Vec<String>,
    /// Why the disk is busy: mounts, swap, holders, pool vdevs.
    pub in_use: Vec<String>,
    /// The part of it --erase can't let go of: mounts and swap (holders and
    /// pools, release.rs works out).
    pub hard_use: Vec<String>,
    pub boot_medium: bool,
    pub holds_root: bool,
    /// Why it isn't known whether something on it is in use (mounted, swap,
    /// an imported pool's): the listing that gives no answer.  Never a
    /// target then, --erase or not, but for a disk load wrote itself.
    pub use_unknown: Option<String>,
    /// Why what is on it isn't known: the first of its devices that can't
    /// be opened, or read where the scan looks ("vdb can't be read at byte
    /// 0 (Input/output error (os error 5))").  None when not root, where
    /// nothing is read (`not_root`).
    pub unread: Option<String>,
    /// The mounts (device, mount point) of what is on it, through what's
    /// stacked on it, as the scan of the other systems finds them
    /// (other/load.rs: softraid, cgd, `RAIDframe`, GEOM, a pool's datasets):
    /// there no device numbers or device tree say so, for `holds_mount` and
    /// `foreign_disk`.  Empty on Linux, whose `holds_on` reads its device tree.
    pub mounted: Vec<(String, String)>,
}

/// A partition table's identifier as the dump writes it: the disk GUID, or
/// the MBR signature as "0x1234abcd".
pub fn table_id(t: &Table) -> String {
    match t {
        Table::Gpt { gpt, .. } => gpt.disk_guid.to_ascii_lowercase(),
        Table::Mbr(m) => format!("0x{:08x}", m.disk_signature),
    }
}

impl TargetDisk {
    /// Whether an earlier stage of this layout wrote what's here: the
    /// source's partition table identifier, or only the source's own
    /// filesystem and container UUIDs (on a member of one of its md arrays
    /// what is in the array too: `LayoutUuids`).
    pub fn is_ours(&self, src: &Disk, layout: &LayoutUuids) -> bool {
        // An MBR's signature of 0 is no identity: a FAT boot sector has one.
        let table = match (
            &self.table,
            src.table
                .as_ref()
                .and_then(|t| t.id.as_ref())
                .filter(|id| id.as_str() != "0x00000000"),
        ) {
            (Some(t), Some(id)) => table_id(t).eq_ignore_ascii_case(id),
            _ => false,
        };
        table
            || (!self.uuids.is_empty()
                && (self.uuids.iter()).all(|u| layout.contains(u) || layout.in_array(u, self)))
    }

    pub fn path(&self) -> String {
        self.b.dev_path()
    }

    /// Nothing on it, as far as it could be read.
    fn nothing_found(&self) -> bool {
        self.table.is_none()
            && self.signatures.is_empty()
            && self.in_use.is_empty()
            && self.parts.is_empty()
    }

    /// Nothing on it, and it could be read: a disk with a read error may
    /// be the failing one somebody wants to save, so it needs --erase.
    pub fn blank(&self) -> bool {
        self.nothing_found() && self.unread.is_none()
    }

    pub fn describe(&self) -> String {
        let mut s = format!(
            "{} ({}",
            self.path(),
            crate::report::human(self.b.size_bytes)
        );
        if let Some(m) = &self.b.model {
            s += &format!(", {m}");
        }
        if let Some(n) = &self.b.serial {
            s += &format!(", serial {n}");
        }
        s + ")"
    }
}

pub struct System {
    pub disks: Vec<TargetDisk>,
    pub mounts: Vec<Mount>,
    pub pools: Vec<ImportedPool>,
    /// The LVM physical volumes this system's block devices hold.
    pub pvs: Vec<HostPv>,
    /// Every block device (Linux; empty elsewhere), for release.rs.
    pub devs: Vec<BlockDev>,
    /// The kernel names of the devices in use as swap.
    pub swaps: Vec<String>,
}

/// An LVM physical volume on the system load runs on: its device's kernel
/// name, its own UUID, its volume group's name and UUID, and the whole disks
/// it sits on (through partitions, md arrays and device-mapper).
#[derive(Debug, Clone, PartialEq)]
pub struct HostPv {
    pub dev: String,
    pub uuid: String,
    pub vg: String,
    pub vg_uuid: String,
    pub disks: Vec<String>,
}

/// The PVs among ALL, each with the whole disks it sits on.
pub(crate) fn host_pvs(sys: &Sys, all: &[BlockDev]) -> Vec<HostPv> {
    let mut out = Vec::new();
    // Not optical, floppy, zram or RAM disks: no PV there, and opening an
    // empty drive is slow and warns.
    for b in all
        .iter()
        .filter(|b| !matches!(b.kind, Kind::Rom | Kind::Floppy | Kind::Zram | Kind::Ram))
    {
        let Some(src) = sys.open_dev(&b.dev_path()) else {
            continue;
        };
        for c in crate::probe::probe_all(&src)
            .into_iter()
            .filter(|c| c.kind == "LVM2_member")
        {
            let vg = |k: &str| {
                c.extra
                    .as_ref()
                    .and_then(|v| v.get(k))
                    .and_then(crate::json::Value::as_str)
                    .map(str::to_string)
            };
            if let Some(name) = vg("name") {
                let disks = super::release::bases(all, &b.name);
                out.push(HostPv {
                    dev: b.name.clone(),
                    uuid: c.uuid.clone().unwrap_or_default(),
                    vg: name,
                    vg_uuid: vg("id").unwrap_or_default(),
                    disks,
                });
            }
        }
    }
    out
}

/// A ZFS pool imported on the system load runs on.
#[derive(Debug, Clone, PartialEq)]
pub struct ImportedPool {
    pub name: String,
    /// "-" when none: the pool is mounted where its datasets say.
    pub altroot: String,
    /// Kernel names of its vdevs' devices.
    pub devices: Vec<String>,
}

impl ImportedPool {
    /// A pool assemble made: one of the layout's, imported under --target.
    pub fn is_ours(&self, layout_pools: &[String], target: &str) -> bool {
        layout_pools.contains(&self.name) && self.altroot == target
    }
}

/// The device paths in `zpool status -P` output, per pool.
pub fn parse_zpool_status(text: &str) -> Vec<(String, Vec<String>)> {
    let mut out: Vec<(String, Vec<String>)> = Vec::new();
    for l in text.lines() {
        let t = l.trim_start();
        // The name as it is: ZFS allows spaces in one, at its end too.
        if let Some(n) = t.strip_prefix("pool: ") {
            out.push((n.to_string(), vec![]));
        } else if let (Some(first), Some(cur)) = (t.split_whitespace().next(), out.last_mut()) {
            // illumos prints a vdev's device bare (c3t0d0s1) even with -P.
            let bare = first.len() > 3
                && first.starts_with('c')
                && first[1..].starts_with(|c: char| c.is_ascii_digit())
                && first.contains('d')
                && !first.contains('-');
            if first.starts_with("/dev/") || bare {
                cur.1.push(first.to_string());
            }
        }
    }
    out
}

/// The pools imported here, on the system FAM (None: Linux).  Err: ZFS is
/// loaded, so there may be some, and zpool gives no answer.
pub fn imported_pools(
    fam: Option<crate::other::Family>,
    sys: &Sys,
) -> Result<Vec<ImportedPool>, String> {
    let loaded = sys.installed("zpool")
        && match fam {
            None => sys.exists("/sys/module/zfs"),
            // Its /dev has the node without the module too.
            Some(crate::other::Family::NetBsd) => {
                let mods = sys.run("modstat", &["zfs"]);
                sys.exists("/dev/zfs")
                    && mods.is_none_or(|t| t.lines().any(|l| l.starts_with("zfs ")))
            }
            Some(_) => sys.exists("/dev/zfs"),
        };
    let ask = |args: &[&str]| {
        if !loaded {
            return Ok(sys.run("zpool", args).unwrap_or_default());
        }
        let none = || format!("`zpool {}` gives no answer", args.join(" "));
        sys.ask("zpool", args).ok_or_else(none)
    };
    let roots: Vec<(String, String)> = ask(&["list", "-H", "-o", "name,altroot"])?
        .lines()
        .filter_map(|l| l.split_once('\t'))
        .map(|(a, b)| (a.to_string(), b.trim().to_string()))
        .collect();
    if loaded && roots.is_empty() {
        return Ok(Vec::new());
    }
    let status = ask(&["status", "-P"])?;
    // FreeBSD: a vdev may go by a label (/dev/gpt/zfs0, /dev/label/tank),
    // which is no link to what it is on.
    let geom = match fam {
        Some(crate::other::Family::FreeBsd) if loaded => sys.run("sysctl", &["-n", "kern.geom.conftxt"]).unwrap_or_default(),
        _ => String::new(),
    };
    let device = |p: &String| {
        p.strip_prefix("/dev/")
            .and_then(|n| crate::other::freebsd::under_label(&geom, n))
            .unwrap_or_else(|| resolve_name(sys, p))
    };
    Ok(parse_zpool_status(&status)
        .into_iter()
        .map(|(name, paths)| ImportedPool {
            altroot: roots
                .iter()
                .find(|(n, _)| *n == name)
                .map_or_else(|| "-".into(), |(_, a)| a.clone()),
            devices: paths.iter().map(device).collect(),
            name,
        })
        .collect())
}

/// Whether a disk with KIND on it (a probe's type) may be an imported
/// pool's as far as its content tells: a vdev, or a container that may hold
/// one.  One that can't be read (`TargetDisk::unread`) may be too.
pub(crate) fn may_hold_vdev(kind: &str) -> bool {
    matches!(kind, "zfs_member" | "geli" | "crypto_LUKS")
}

/// The names of the pools a layout makes.
pub fn layout_pools(layout: &Layout) -> Vec<String> {
    let names = layout_pool_names(layout);
    names
        .iter()
        .cloned()
        .chain(names.iter().map(|n| temp_pool_name(n)))
        .collect()
}

fn layout_pool_names(layout: &Layout) -> Vec<String> {
    layout
        .v
        .at(&["storage", "zfs", "tools", "imported_pools"])
        .and_then(crate::json::Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|p| {
            p.get("name")
                .and_then(crate::json::Value::as_str)
                .map(str::to_string)
        })
        .collect()
}

/// What LOOK finds on device D (None: it can't be opened), and why what is
/// on it isn't known where it can't be opened or a read failed
/// (`TargetDisk::unread`).
pub(crate) fn read_dev<T>(
    sys: &Sys,
    d: &BlockDev,
    look: impl FnOnce(&crate::bytes::FileSource) -> T,
) -> (Option<T>, Option<String>) {
    let (found, why) = match sys.try_open_dev(&d.dev_path()) {
        None => (None, None),
        Some(Ok(src)) => (Some(look(&src)), src.read_error()),
        Some(Err(e)) => (None, Some(format!("can't be opened ({e})"))),
    };
    (found, why.map(|w| format!("{} {w}", d.name)))
}

/// What is on device D: its signatures into OUT, their UUIDs into UUIDS;
/// udev's word for it where it can't be read.  UNREAD takes the first
/// reason that something couldn't be.
fn signatures_of(
    sys: &Sys,
    d: &BlockDev,
    out: &mut Vec<String>,
    uuids: &mut Vec<String>,
    unread: &mut Option<String>,
) {
    let (found, why) = read_dev(sys, d, |src| crate::probe::probe_all(src));
    let found = found.filter(|f| !f.is_empty() || why.is_none());
    *unread = unread.take().or(why);
    if let Some(found) = found {
        for c in found {
            let mut s = format!("{}: {}", d.name, c.kind);
            if let Some(u) = &c.uuid {
                s += &format!(" UUID={u}");
                uuids.push(u.to_ascii_lowercase());
            }
            if let Some(l) = &c.label {
                s += &format!(" LABEL={l}");
            }
            out.push(s);
        }
    } else if let Some(t) = d.udev.get("ID_FS_TYPE") {
        out.push(format!("{}: {t} (from udev)", d.name));
        if let Some(u) = d.udev.get("ID_FS_UUID") {
            uuids.push(u.to_ascii_lowercase());
        }
    }
}

/// The kernel name a /dev path (or a by-id/by-path link) stands for.
pub fn resolve_name(sys: &Sys, spec: &str) -> String {
    resolve_name_on(crate::other::Family::current(), sys, spec)
}

/// `resolve_name` on the system FAM (None: Linux).  Haiku's /dev/disk
/// nodes are no links, so a path's last component ("0" of
/// /dev/disk/scsi/2/3/0/0) is no name: there the scan's own names are
/// given (`haiku::dev_name`: `scsi_2_3_0_0`), so the backup's disk is
/// told by its partition's mount (RT14: the disk holding the repository
/// was offered as a target).
///
/// A path that leads to no device keeps all of itself, so it is no disk's
/// name: a file or a directory can have one too (`/mnt/backups/sda`).
pub(crate) fn resolve_name_on(
    fam: Option<crate::other::Family>,
    sys: &Sys,
    spec: &str,
) -> String {
    if !spec.starts_with('/') {
        return spec.to_string();
    }
    // illumos' /dev/dsk names are links into /devices: the name is the one.
    if let Some(n) = spec
        .strip_prefix("/dev/dsk/")
        .or_else(|| spec.strip_prefix("/dev/rdsk/"))
    {
        return n.to_string();
    }
    if fam == Some(crate::other::Family::Haiku) {
        if let Some(n) = crate::other::haiku::dev_name(spec) {
            return n;
        }
    }
    match std::fs::canonicalize(sys.p(spec)) {
        Ok(real) => (real.file_name())
            .filter(|_| is_device(sys, &real))
            .map_or_else(|| spec.to_string(), |n| n.to_string_lossy().into_owned()),
        Err(_) => spec.trim_start_matches("/dev/").to_string(),
    }
}

/// Every device (kernel name) among ALL of the mount M of a btrfs or a
/// bcachefs, which may be on several: mountinfo names one of a btrfs's, and a
/// bcachefs's in one word (`/dev/sda2:/dev/sdb2`), and no holder in sysfs says
/// so.  Nothing for any other filesystem, or on a system FAM that isn't Linux.
pub(super) fn fs_devices(
    fam: Option<crate::other::Family>,
    sys: &Sys,
    all: &[BlockDev],
    m: &Mount,
) -> Vec<String> {
    if fam.is_some() || !matches!(m.fstype.as_str(), "btrfs" | "bcachefs") {
        return Vec::new();
    }
    // (mdev's /dev/mapper/<dm_name> is no link: sysfs has it as dm-N.)
    let kernel_name = |name: String| {
        let mapped = all.iter().find(|b| b.dm_name.as_ref() == Some(&name));
        mapped.map_or(name, |b| b.name.clone())
    };
    let mut devs: Vec<String> = crate::report::devices_of(sys, all, m)
        .into_iter()
        .map(kernel_name)
        .collect();
    for d in crate::report::fs_members(sys, &m.fstype, &devs) {
        if !devs.contains(&d) {
            devs.push(d);
        }
    }
    devs
}

/// Whether REAL, a path with no link left in it, is a device's: what is in
/// /dev (but for /dev/shm, which has ordinary files) or in /sys
/// (/sys/block/sda), and a device node anywhere (in a chroot's /dev, in
/// illumos' /devices).
fn is_device(sys: &Sys, real: &std::path::Path) -> bool {
    use std::os::unix::fs::FileTypeExt;
    let is_in = |dir: &str| std::fs::canonicalize(sys.p(dir)).is_ok_and(|d| real.starts_with(d));
    let is_node = || {
        std::fs::metadata(real)
            .map(|m| m.file_type())
            .is_ok_and(|t| t.is_block_device() || t.is_char_device())
    };
    is_in("/dev") && !is_in("/dev/shm") || is_in("/sys") || is_node()
}

/// OPTS with --only-disk's and --exclude-disk's disks as kernel names
/// (`crate::disksel`): a /dev path, a /dev/disk/by-* link or a serial
/// resolved among the whole disks here; a partition, a name that is no
/// whole disk here, a serial of none or of two, or a disk in both lists is
/// refused (a bad argument).
///
/// # Errors
///
/// Why a spec names no whole disk here, or the disk both lists name.
pub fn choose_disks(sys: &Sys, opts: &Options) -> Result<Options, String> {
    if opts.only_disks.is_empty() && opts.exclude_disks.is_empty() {
        return Ok(opts.clone());
    }
    let system = scan(sys, opts, &[]);
    let here: Vec<crate::disksel::Here<'_>> = system
        .disks
        .iter()
        .map(|d| crate::disksel::Here {
            name: &d.b.name,
            serials: crate::disksel::linux_serials(sys, &d.b),
            parts: d.parts.iter().map(|p| p.name.as_str()).collect(),
        })
        .collect();
    let (only, exclude) =
        crate::disksel::resolve_lists(sys, &opts.only_disks, &opts.exclude_disks, &here)?;
    Ok(Options {
        only_disks: only,
        exclude_disks: exclude,
        ..opts.clone()
    })
}

/// Reads every whole disk on the system `load` runs on.  `ours` are the
/// pools the layout makes, which don't make their disks busy once imported
/// under --target.  A path the kernel hides (`disksel::hidden_path`) isn't
/// among them: it is the disk shown again.
pub fn scan(sys: &Sys, opts: &Options, ours: &[String]) -> System {
    if let Some(fam) = crate::other::Family::current() {
        return crate::other::load::scan(sys, fam, opts, ours);
    }
    let all = blockdev::scan(sys);
    let mut mounts = sys
        .read("/proc/self/mountinfo")
        .map(|t| mounts::parse_mountinfo(&t))
        .unwrap_or_default();
    // A device mounted through a loop device (`mount -o loop`, as the stick
    // looks for backups on every disk) is mounted: taken for its own mount,
    // or its disk, the backup's, would be free to erase.
    for m in &mut mounts {
        let back = all.iter().find(|b| b.devno == m.devno);
        let back = back.and_then(|b| b.loop_backing_file.as_deref());
        if let Some(back) = back.filter(|f| f.starts_with("/dev/")) {
            let name = resolve_name(sys, back);
            if let Some(b) = all.iter().find(|b| b.name == name) {
                (m.source, m.devno) = (b.dev_path(), b.devno.clone());
            }
        }
    }
    let several: Vec<Vec<String>> = mounts
        .iter()
        .map(|m| fs_devices(None, sys, &all, m))
        .collect();
    let swaps: Vec<String> = sys
        .read("/proc/swaps")
        .map(|t| mounts::parse_swaps(&t))
        .unwrap_or_default()
        .into_iter()
        .map(|s| resolve_name(sys, &s.file))
        .collect();
    // (Not off Linux alone: with ZFS loaded, a zpool that hangs hides the
    // rescue system's pools here too.  The mounts and swap are /proc's.)
    let (pools, no_pools) = match imported_pools(None, sys) {
        Ok(p) => (p, None),
        Err(why) => (Vec::new(), Some(why)),
    };
    let mut disks = Vec::new();
    for b in all
        .iter()
        .filter(|b| matches!(b.kind, Kind::Disk | Kind::Nbd))
        .filter(|b| !crate::disksel::hidden_path(sys, &b.name))
    {
        let parts: Vec<BlockDev> = all
            .iter()
            .filter(|p| p.parent.as_deref() == Some(b.name.as_str()))
            .cloned()
            .collect();
        let (table, mut unread) = read_dev(sys, b, |src| {
            parttable::read_table(src, b.logical_block_size.max(512))
        });
        let table = table.flatten();
        let mut signatures = Vec::new();
        let mut uuids = Vec::new();
        if table.is_none() {
            signatures_of(sys, b, &mut signatures, &mut uuids, &mut unread);
        }
        for p in &parts {
            signatures_of(sys, p, &mut signatures, &mut uuids, &mut unread);
        }
        let mut in_use = Vec::new();
        let mut hard_use = Vec::new();
        let mut boot_medium = false;
        let mut holds_root = false;
        for d in std::iter::once(b).chain(parts.iter()) {
            for (m, _) in mounts.iter().zip(&several).filter(|(m, devs)| {
                m.devno == d.devno
                    || resolve_name(sys, &m.source) == d.name
                    || devs.contains(&d.name)
            }) {
                if m.target == "/" {
                    holds_root = true;
                }
                if MEDIUM_MOUNTS.contains(&m.target.as_str()) {
                    boot_medium = true;
                }
                // Mounts under the target tree are load's own (mount stage).
                if !(m.target == opts.target || m.target.starts_with(&format!("{}/", opts.target)))
                {
                    hard_use.push(format!("{} is mounted at {}", d.name, m.target));
                }
            }
            if swaps.contains(&d.name) {
                hard_use.push(format!("{} is in use as swap", d.name));
            }
            if !d.holders.is_empty() {
                in_use.push(format!("{} is held by {}", d.name, d.holders.join(", ")));
            }
            // ZFS takes no holders, and its mounts name datasets, not devices.
            for p in pools.iter().filter(|p| p.devices.contains(&d.name)) {
                if !p.is_ours(ours, &opts.target) {
                    in_use.push(format!(
                        "{} is a vdev of the imported pool {}",
                        d.name, p.name
                    ));
                }
                if mounts.iter().any(|m| {
                    m.target == "/"
                        && m.fstype == "zfs"
                        && m.source.split('/').next() == Some(p.name.as_str())
                }) {
                    holds_root = true;
                }
            }
            if d.udev.get("ID_FS_LABEL") == Some(STICK_CONFIG_LABEL) {
                boot_medium = true;
            }
        }
        // Walk stacked md, LUKS, and LVM holders above the disk (matching both
        // kernel names and mdev `dm_name` nodes) so disks backing `/` or the
        // boot medium are always marked busy.
        for name in super::release::stack(&all, &b.name) {
            let Some(d) = all.iter().find(|x| x.name == name) else {
                continue;
            };
            let matches_dev = |x: &str| x == d.name || d.dm_name.as_deref() == Some(x);
            for (m, _) in mounts.iter().zip(&several).filter(|(m, devs)| {
                m.devno == d.devno
                    || matches_dev(&resolve_name(sys, &m.source))
                    || devs.contains(&d.name)
            }) {
                holds_root |= m.target == "/";
                boot_medium |= MEDIUM_MOUNTS.contains(&m.target.as_str());
            }
            if d.udev.get("ID_FS_LABEL") == Some(STICK_CONFIG_LABEL) {
                boot_medium = true;
            }
            for p in pools
                .iter()
                .filter(|p| p.devices.iter().any(|x| matches_dev(x)))
            {
                if mounts.iter().any(|m| {
                    m.target == "/"
                        && m.fstype == "zfs"
                        && m.source.split('/').next() == Some(p.name.as_str())
                }) {
                    holds_root = true;
                }
            }
        }
        if signatures
            .iter()
            .any(|s| s.contains(&format!("LABEL={STICK_CONFIG_LABEL}")))
        {
            boot_medium = true;
        }
        in_use.splice(0..0, hard_use.iter().cloned());
        let use_unknown = no_pools.clone().filter(|_| {
            let mut kinds = signatures.iter().filter_map(|s| s.split(' ').nth(1));
            unread.is_some() || kinds.any(may_hold_vdev)
        });
        disks.push(TargetDisk {
            b: b.clone(),
            parts,
            table,
            signatures,
            uuids,
            in_use,
            hard_use,
            boot_medium,
            holds_root,
            use_unknown,
            unread,
            mounted: Vec::new(),
        });
    }
    let pvs = host_pvs(sys, &all);
    System {
        disks,
        mounts,
        pools,
        pvs,
        devs: all,
        swaps,
    }
}

impl System {
    pub fn disk(&self, name: &str) -> Option<&TargetDisk> {
        self.disks.iter().find(|d| d.b.name == name)
    }
}

/// Which target disk each used source disk goes to, and what's wrong.
#[derive(Debug, Default)]
pub struct Mapping {
    /// (source disk name, target disk kernel name)
    pub pairs: Vec<(String, String)>,
    /// The targets --erase names, by whatever path (`is_erased`), for the
    /// builder, which has no scan to resolve one by.
    pub erased: Vec<String>,
    /// Source disks whose table ends where the target does, not where the
    /// source's did, so a GPT's backup header and last usable LBA go there:
    /// a bigger target, or one --fit-largest sized the table to.  A bigger
    /// target the plan refuses (held, in use, a fit that can't be made) is
    /// one too.
    pub bigger: Vec<String>,
    pub problems: Problems,
    pub notes: Notes,
    /// (the layout's pool name, its in-core name here) where a pool of the
    /// system load runs on has the layout's name.
    pub pool_names: Vec<(String, String)>,
    /// Targets named with --erase that are busy only with holders and
    /// imported pools: what holds them, let go of before the partition
    /// stage's wipefs (release.rs), top of each stack first.
    pub held: Vec<String>,
    pub release: Vec<super::release::Step>,
    /// Targets named with --erase that are busy and hold this layout's own
    /// identifiers (`TargetDisk::is_ours)`: what's there may be an earlier
    /// stage's, or the old system's on its own disk, started at boot.
    /// `release_holders` tells them apart once the layout the stages build
    /// from is known.
    pub ours_busy: Vec<String>,
    /// (path, text) of each target's table record (`table_record`), which the
    /// partition stage writes once its commands have run: what lets a later
    /// run with --erase tell the table load wrote from the source's own
    /// disk as found.
    pub records: Vec<(String, String)>,
    /// (target kernel name, transport: `BlockDev::transport`) of each
    /// target in `pairs` whose transport could be told: what an initramfs
    /// built for the source's disk alone needs to find it (initramfs-tools'
    /// MODULES=dep on openKylin's ostree, load/ostree.rs).
    pub transports: Vec<(String, String)>,
    /// The layout's NTFS and exFAT devices (which the format stage leaves
    /// empty) whose target node holds that filesystem now, on a disk this
    /// run doesn't partition: the source's own disk in place (a resume, an
    /// `--only mount`), where the mount stage mounts it as found, so the
    /// backup's files under it go back into it (`windows_found`; audit
    /// r2stacks-2).
    pub windows_found: Vec<String>,
    /// The volume groups whose metadata the fit changed (`fit::Fit::vgs`):
    /// load writes them at the dump's seqno, not the source's.
    pub fitted_vgs: Vec<String>,
    /// (source disk name, its target's size in bytes), as found: where a
    /// GPT's protective MBR entry reaches the end of a bigger target
    /// (`hybrid_mbr`, load/biosboot.rs).
    pub target_bytes: Vec<(String, u64)>,
    /// Whether this run's partition stage runs (`partition_runs`), and so
    /// writes each disk's table (load/unmakeable.rs, other/haiku.rs); of the
    /// plan and status, given with --only too, whether the whole run's would.
    pub partition_runs: bool,
}

/// The in-core name a layout's pool takes when the name is taken here.
pub fn temp_pool_name(name: &str) -> String {
    format!("{name}_bko")
}

impl Mapping {
    pub fn target_of(&self, src_disk: &str) -> Option<&str> {
        self.pairs
            .iter()
            .find(|(s, _)| s == src_disk)
            .map(|(_, t)| t.as_str())
    }

    /// Where source disk SRC's table ends on its target, in bytes, where
    /// that moves (`bigger`; `commands::sfdisk_script`'s NEW_END): the
    /// target's size as found, or OWN (the dump's) where the scan gave none.
    /// None where the table stays the source's length.
    pub fn new_end(&self, src: &str, own: u64) -> Option<u64> {
        self.bigger.iter().any(|b| b == src).then(|| {
            self.target_bytes
                .iter()
                .find(|(s, _)| s == src)
                .map_or(own, |&(_, b)| b)
        })
    }

    /// The transport of target TGT (a kernel name), when it was told.
    pub fn transport_of(&self, tgt: &str) -> Option<&str> {
        self.transports
            .iter()
            .find(|(t, _)| t == tgt)
            .map(|(_, x)| x.as_str())
    }
}

pub(crate) fn same_identity(src: &Disk, t: &BlockDev) -> bool {
    match (&src.wwid, &t.wwid) {
        (Some(a), Some(b)) if !a.is_empty() => return a == b,
        _ => {}
    }
    matches!((&src.serial, &t.serial, &src.model, &t.model), (Some(a), Some(b), Some(m), Some(n)) if !a.is_empty() && a == b && m == n)
}

/// Whether T is SRC by its identity, or by its serial alone where a model isn't known
/// (a virtio disk of bhyve has none): enough to ask about what is on it, not to map it.
pub(crate) fn same_disk(src: &Disk, t: &BlockDev) -> bool {
    let serial = known(&src.serial).is_some() && known(&src.serial) == known(&t.serial);
    let no_model = known(&src.model).is_none() || known(&t.model).is_none();
    same_identity(src, t) || serial && no_model && !other_disk(src, t)
}

/// Whether SRC and T are known to be two disks: both have a WWID and
/// they differ, or both a serial and those differ.  Where either side
/// lacks them (a virtio disk with no serial, a USB bridge that hides it,
/// a dump that has none), they can't be told apart, and the open stage
/// takes the target for the source's own disk (J14, J19).
pub(crate) fn other_disk(src: &Disk, t: &BlockDev) -> bool {
    if let (Some(a), Some(b)) = (known(&src.wwid), known(&t.wwid)) {
        return a != b;
    }
    matches!((known(&src.serial), known(&t.serial)), (Some(a), Some(b)) if a != b)
}

/// Whether SRC and T are known to be the same disk: both have a WWID, or both
/// a serial, and that is the same one.
pub(crate) fn known_same(src: &Disk, t: &BlockDev) -> bool {
    if let (Some(a), Some(b)) = (known(&src.wwid), known(&t.wwid)) {
        return a == b;
    }
    matches!((known(&src.serial), known(&t.serial)), (Some(a), Some(b)) if a == b)
}

/// An identity field with something in it.
fn known(x: &Option<String>) -> Option<&str> {
    x.as_deref().map(str::trim).filter(|v| !v.is_empty())
}

/// Maps source disks to target disks: by --map, else by identity
/// (WWID, or serial and model); never by size or order.  `ours` says
/// whether the layout's own identifiers on a target (from an earlier stage)
/// explain why it's busy or not blank.
pub fn map(layout: &Layout, opts: &Options, system: &System, sys: &Sys) -> Mapping {
    let mut m = map_disks(layout, opts, system, sys);
    release_holders(layout, opts, system, sys, &mut m);
    m.records = records(layout, system, &m, sys, &Fit::default());
    m
}

/// map without what holds the targets worked out: prepare does that once
/// --fit-largest has made the layout the stages build from.
fn map_disks(layout: &Layout, opts: &Options, system: &System, sys: &Sys) -> Mapping {
    let mut m = Mapping::default();
    for (src, _) in &opts.maps {
        if layout.disk(src).is_none() {
            m.problems.push(
                Problem::new(
                    ProblemCode::MapUnknownSource,
                    format!(
                        "--map {src}=...: the layout has no disk {src} (it has {})",
                        names(layout)
                    ),
                )
                .with("disk", src),
            );
        }
    }
    let ours = layout_uuids(layout);
    let pools = layout_pools(layout);
    let left_alone: Vec<&TargetDisk> = system
        .disks
        .iter()
        .filter(|t| opts.bystander(&t.b.name).is_some())
        .collect();
    if !left_alone.is_empty() {
        m.notes.push(
            Note::new(
                NoteCode::Bystanders,
                format!(
                    "left alone (--only-disk, --exclude-disk): {}; never a target, never written",
                    left_alone
                        .iter()
                        .map(|t| t.describe())
                        .collect::<Vec<_>>()
                        .join("; ")
                ),
            )
            .with(
                "disks",
                left_alone
                    .iter()
                    .map(|t| t.b.name.clone())
                    .collect::<Vec<_>>(),
            ),
        );
    }
    for d in &layout.disks {
        if !d.used {
            let holds = match super::apart::on_disk(layout, &d.name) {
                Some(what) => format!("{what}, and a restore makes nothing of it"),
                None => "nothing".into(),
            };
            m.notes.push(
                Note::new(
                    NoteCode::SourceEmpty,
                    format!(
                        "source disk {} holds {holds}; it needs no target",
                        d.describe()
                    ),
                )
                .with("disk", &d.name),
            );
            continue;
        }
        let target = match opts.maps.iter().find(|(s, _)| *s == d.name) {
            Some((_, spec)) => {
                let name = resolve_name(sys, spec);
                match system.disk(&name) {
                    Some(t) if opts.bystander(&name).is_some() => {
                        let by = opts.bystander(&name).unwrap_or_default();
                        let why = if by == "--exclude-disk" {
                            "--exclude-disk names it"
                        } else {
                            "--only-disk doesn't name it"
                        };
                        m.problems.push(
                            Problem::new(
                                ProblemCode::TargetBystander,
                                format!(
                                    "--map {}={spec}: {} is left alone ({why}), so it is never a target; map {} to another disk, or give the same --only-disk and --exclude-disk as meant",
                                    d.name,
                                    t.describe(),
                                    d.name
                                ),
                            )
                            .with("disk", &d.name)
                            .with("target", &name)
                            .with("flag", by),
                        );
                        continue;
                    }
                    Some(t) => Some(t),
                    None => {
                        m.problems.push(
                            Problem::new(
                                ProblemCode::NoSuchDisk,
                                format!("--map {}={spec}: no whole disk {name} here", d.name),
                            )
                            .with("disk", &d.name)
                            .with("target", &name),
                        );
                        continue;
                    }
                }
            }
            // By identity, never a bystander: the source's own disk named
            // with --exclude-disk stays as it is.
            None => system
                .disks
                .iter()
                .find(|t| opts.bystander(&t.b.name).is_none() && same_identity(d, &t.b)),
        };
        let Some(t) = target else {
            let own = system
                .disks
                .iter()
                .find(|t| opts.bystander(&t.b.name).is_some() && same_identity(d, &t.b))
                .map(|t| {
                    format!(
                        "; its own disk, {}, is left alone ({})",
                        t.path(),
                        opts.bystander(&t.b.name).unwrap_or_default()
                    )
                })
                .unwrap_or_default();
            m.problems.push(
                Problem::new(
                    ProblemCode::NotMapped,
                    format!(
                        "source disk {} has no target: give --map {}=DISK (disks here: {}){own}",
                        d.describe(),
                        d.name,
                        system
                            .disks
                            .iter()
                            .filter(|t| opts.bystander(&t.b.name).is_none())
                            .map(TargetDisk::describe)
                            .collect::<Vec<_>>()
                            .join("; ")
                    ),
                )
                .with("disk", &d.name),
            );
            continue;
        };
        if let Some((other, _)) = m.pairs.iter().find(|(_, tn)| *tn == t.b.name) {
            m.problems.push(
                Problem::new(
                    ProblemCode::TargetTwice,
                    format!("{} is the target of both {other} and {}", t.path(), d.name),
                )
                .with("disk", &d.name)
                .with("target", &t.b.name),
            );
            continue;
        }
        let own = loads_own(sys, system, opts, &pools, &t.b.name);
        let boot = crate::sys::boot_id().and_then(Result::ok);
        let recorded = recorded_ours(
            crate::other::Family::current(),
            boot.as_ref(),
            layout,
            d,
            t,
            sys,
        );
        let wrote = load_wrote(layout, d, t, sys)
            && (has_kernel_identity(sys, t) || still_as_recorded(layout, d, t, sys));
        // (A later stage goes on: load wiped the disk in this session.
        // `wiped_again` refuses what would wipe it once more.)
        let unknown = t.use_unknown.as_deref();
        let unknown = unknown.filter(|_| !load_wiped(layout, d, t, sys));
        let can_fit = crate::other::Family::of_layout(&layout.v).is_none();
        check_target(
            d, t, opts, &ours, own, recorded, wrote, unknown, can_fit, &mut m, sys,
        );
        m.pairs.push((d.name.clone(), t.b.name.clone()));
        if is_erased(opts, t, sys) {
            m.erased.push(t.b.name.clone());
        }
        if let Some(x) = t.b.transport() {
            m.transports.push((t.b.name.clone(), x));
        }
        m.target_bytes.push((d.name.clone(), t.b.size_bytes));
    }
    // A pool of the layout's name imported here, but not from the targets
    // (the rescue system's own): the layout's goes by another name here.
    let targets: Vec<String> = m.pairs.iter().map(|(_, t)| t.clone()).collect();
    // A volume group of the layout's name, or with its UUID or one of its
    // PVs' UUIDs, on a disk that isn't a target (the source's own disk,
    // still attached, most often).  load's own LVM commands see the targets
    // only (--devices), but the restored system's tools in the boot stage
    // (its initramfs's, GRUB's, which finds LVs by UUID) see every disk, and
    // so would its first boot: two groups of one name, or duplicate PVs.
    // LVM has no in-core name to give the layout's, as ZFS has.
    let s = |v: &crate::json::Value, k: &str| {
        v.get(k)
            .and_then(crate::json::Value::as_str)
            .unwrap_or_default()
            .to_string()
    };
    for vg in layout
        .v
        .at(&["storage", "lvm", "volume_groups"])
        .and_then(crate::json::Value::as_array)
        .into_iter()
        .flatten()
    {
        let (n, id) = (s(vg, "name"), s(vg, "id"));
        let pv_ids: Vec<String> = vg
            .get("physical_volumes")
            .and_then(crate::json::Value::as_array)
            .into_iter()
            .flatten()
            .map(|p| s(p, "id"))
            .filter(|u| !u.is_empty())
            .collect();
        for pv in system
            .pvs
            .iter()
            .filter(|pv| !pv.disks.iter().all(|d| targets.contains(d)))
        {
            let why = if !n.is_empty() && pv.vg == n {
                format!("a volume group named {n}")
            } else if !id.is_empty() && pv.vg_uuid == id {
                format!("volume group {n}'s UUID (as {})", pv.vg)
            } else if pv_ids.contains(&pv.uuid) {
                format!("the UUID of one of {n}'s PVs (in {})", pv.vg)
            } else {
                continue;
            };
            m.problems.push(
                Problem::new(
                    ProblemCode::DuplicateVg,
                    format!(
                        "{why} is on {} ({}), which isn't a target: the restored system's boot tools and its first boot would find it twice; disconnect that disk, or give its group a new name and UUIDs (vgimportclone) first{}",
                        pv.dev,
                        pv.disks.join(", "),
                        if pv.disks.iter().any(|d| opts.bystander(d).is_some()) {
                            " (--exclude-disk is no help here: those tools see every disk attached, left alone or not)"
                        } else {
                            ""
                        }
                    ),
                )
                .with("vg", &n)
                .with("dev", &pv.dev)
                .with("disks", pv.disks.clone()),
            );
        }
    }
    // A pool with no vdev devices read (zpool status unparsed) can't be
    // shown to be on the targets, so it's renamed too: before, an empty
    // list passed (all() of nothing) and the layout's pool kept its name.
    let target_refs: Vec<&str> = targets.iter().map(String::as_str).collect();
    for n in layout
        .v
        .at(&["storage", "zfs", "tools", "imported_pools"])
        .and_then(crate::json::Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|p| p.get("name").and_then(crate::json::Value::as_str))
    {
        if let Some(ip) = system.pools.iter().find(|ip| ip.name == n) {
            if ip.devices.is_empty()
                || !ip
                    .devices
                    .iter()
                    .all(|d| vdev_on_targets(system, &target_refs, d))
            {
                m.pool_names.push((n.to_string(), temp_pool_name(n)));
                m.notes.push(
                    Note::new(NoteCode::PoolRenamed, format!("ZFS pool {n}: a pool of that name is imported here, so it's {} here until close exports it", temp_pool_name(n)))
                        .with("pool", n)
                        .with("as", temp_pool_name(n)),
                );
            }
        }
    }
    for e in &opts.erase {
        let name = resolve_name(sys, e);
        if let Some(by) = opts.bystander(&name).filter(|_| system.disk(&name).is_some()) {
            m.problems.push(
                Problem::new(
                    ProblemCode::EraseBystander,
                    format!("--erase {e}: {name} is left alone ({by}), so it is never erased; drop one or the other"),
                )
                .with("target", &name)
                .with("flag", by),
            );
            continue;
        }
        if !m.pairs.iter().any(|(_, t)| *t == name) {
            m.problems.push(
                Problem::new(
                    ProblemCode::EraseNotTarget,
                    format!("--erase {e}: that isn't a target of this layout, so it isn't erased"),
                )
                .with("target", &name),
            );
        }
    }
    m
}

/// What the stages would touch on a disk that is no target and that their
/// commands can't be kept off, as plan problems (`bystander_touched`):
///   - a node this layout makes (MADE: /dev/md/NAME, /dev/mapper/NAME,
///     /dev/VG/LV; its POOLS, by their names here) that is there already,
///     not wholly on MAPPING's targets: assemble would find its name taken,
///     status would take it for made, and format, mount and close (mdadm
///     --stop, cryptsetup close) would act on it;
///   - a Proxmox ESP's volume ID on a bystander (a disk --only-disk or
///     --exclude-disk leaves alone): proxmox-boot-tool init and refresh find
///     their ESPs by /dev/disk/by-uuid, whichever disk that link points to.
///
/// Everything else load runs names its targets' devices (load/commands.rs),
/// or keeps LVM to them (--devices), or a pool's name here (`pool_names`).
pub fn bystander_problems(
    layout: &Layout,
    opts: &Options,
    system: &System,
    sys: &Sys,
    mapping: &Mapping,
    made: &[(String, String)],
    pools: &[String],
) -> Vec<Problem> {
    let mut out = Vec::new();
    let targets: Vec<&str> = mapping.pairs.iter().map(|(_, t)| t.as_str()).collect();
    if targets.is_empty() && opts.only_disks.is_empty() && opts.exclude_disks.is_empty() {
        return out;
    }
    // OpenBSD names a softraid volume's partitions by its DUID (DUID.a),
    // no /dev path: a disk here with that DUID is what format and mount
    // would act on, and so is the softraid volume on another disk's chunk.
    let mut volumes = None;
    let mut seen: Vec<&str> = Vec::new();
    for (src, node) in made {
        if let Some(duid) = duid_of(node).filter(|_| !seen.contains(&node.as_str())) {
            seen.push(node);
            out.extend(duid_problems(
                opts,
                system,
                sys,
                &targets,
                &mut volumes,
                (src.as_str(), node.as_str()),
                duid,
            ));
        }
    }
    // The volumes of a group are closed together, and one on another disk is
    // refused by its name already.
    let twice = |vg: &str| {
        let mut all = mapping.problems.iter();
        all.any(|p| p.code == ProblemCode::DuplicateVg && p.str_field("vg") == Some(vg))
    };
    let mut said: Vec<String> = Vec::new();
    for Elsewhere {
        src,
        node,
        name,
        disk,
    } in elsewhere(opts, system, sys, &targets, made)
    {
        let way = way_past(sys, system, node, &name);
        if said.contains(&way)
            || dev_named(system, &name)
                .and_then(lvm_group)
                .is_some_and(|vg| twice(&vg))
        {
            continue;
        }
        let (why, flag) = no_target(opts, &disk);
        out.push(
            Problem::new(
                ProblemCode::BystanderTouched,
                format!(
                    "{node} ({src} of the layout) is here already, as {name} on /dev/{disk}, which {why}: assemble would find the name taken, and format, mount and close would act on that one; {way}, then plan again"
                ),
            )
            .with("target", &disk)
            .with("flag", flag)
            .with("dev", node),
        );
        said.push(way);
    }
    // (A pool that isn't on the targets leaves its own name to it, but the
    // one the layout's has here instead, `pool_names`, may be taken too.)
    for pool in system
        .pools
        .iter()
        .filter(|p| pools.contains(&p.name) && !targets.is_empty())
    {
        let Some(dev) = pool
            .devices
            .iter()
            .find(|d| !vdev_on_targets(system, &targets, d))
        else {
            continue;
        };
        let name = &pool.name;
        let mut on = super::release::bases(&system.devs, dev).into_iter();
        let disk = on.find(|d| !targets.contains(&d.as_str()));
        out.push(
            Problem::new(
                ProblemCode::BystanderTouched,
                format!(
                    "ZFS pool {name} (the layout's, by its name here) is imported already, with {dev}, which isn't on a target: assemble would find the name taken, and format, mount and close would act on that one; close it (zpool export {name}) or disconnect that disk, then plan again"
                ),
            )
            .with("target", disk.as_ref().unwrap_or(dev))
            .with("flag", None::<&str>)
            .with("dev", name.as_str()),
        );
    }
    for u in layout
        .v
        .at(&["boot", "proxmox_boot", "uuids"])
        .and_then(crate::json::Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(crate::json::Value::as_str)
    {
        for t in system.disks.iter().filter(|t| {
            opts.bystander(&t.b.name).is_some() && t.uuids.contains(&u.to_ascii_lowercase())
        }) {
            let flag = opts.bystander(&t.b.name).unwrap_or_default();
            out.push(
                Problem::new(
                    ProblemCode::BystanderTouched,
                    format!(
                        "Proxmox: ESP {u} has its volume ID on {} too, which is left alone ({flag}): the boot stage's proxmox-boot-tool finds its ESPs by /dev/disk/by-uuid and could write to that one; disconnect that disk, then plan again",
                        t.describe()
                    ),
                )
                .with("target", &t.b.name)
                .with("flag", flag)
                .with("dev", format!("/dev/disk/by-uuid/{u}")),
            );
        }
    }
    out
}

/// A node the layout makes (NODE, for its SRC) that is there already, as the
/// device NAME, on DISK, which is no target.
pub(crate) struct Elsewhere<'m> {
    src: &'m str,
    pub(crate) node: &'m str,
    name: String,
    disk: String,
}

/// Those of MADE, the nodes the layout makes, that are there already and
/// aren't wholly on TARGETS (with none, those on a disk --only-disk or
/// --exclude-disk leaves alone).  Not one nothing here tells the disks of.
pub(crate) fn elsewhere<'m>(
    opts: &Options,
    system: &System,
    sys: &Sys,
    targets: &[&str],
    made: &'m [(String, String)],
) -> Vec<Elsewhere<'m>> {
    // The whole disks under NAME; for an md array the scan passed by
    // (inactive, so of size 0), by its members in sysfs: slaves/ and md/dev-*.
    let under = |name: &str| -> Vec<String> {
        if dev_named(system, name).is_some() {
            return super::release::bases(&system.devs, name);
        }
        sys.list(&format!("/sys/block/{name}/slaves"))
            .into_iter()
            .chain(
                sys.list(&format!("/sys/block/{name}/md"))
                    .into_iter()
                    .filter_map(|e| e.strip_prefix("dev-").map(str::to_string)),
            )
            .flat_map(|m| super::release::bases(&system.devs, &m))
            .collect()
    };
    let zvols = made_zvols(sys, made);
    let no_target = |b: &String| {
        system.disk(b).is_some_and(|_| opts.bystander(b).is_some())
            || !targets.is_empty() && !targets.contains(&b.as_str())
    };
    let mut out: Vec<Elsewhere> = Vec::new();
    for (src, node) in made {
        if out.iter().any(|e| e.node == node) || duid_of(node).is_some() || !sys.exists(node) {
            continue;
        }
        let name = resolve_name(sys, node);
        let itself = system.disk(&name).map(|_| name.clone());
        let mut on = under(&name)
            .into_iter()
            .chain(itself)
            .flat_map(|b| zvol_disks(system, &zvols, b));
        if let Some(disk) = on.find(no_target) {
            out.push(Elsewhere {
                src,
                node,
                name,
                disk,
            });
        }
    }
    out
}

/// What DISK, which is no target, is to load, and the flag that says so.
fn no_target(opts: &Options, disk: &str) -> (String, Option<&'static str>) {
    let flag = opts.bystander(disk);
    let why = flag.map_or("is no target".into(), |f| format!("is left alone ({f})"));
    (why, flag)
}

/// The block device with the kernel or device-mapper name NAME.
fn dev_named<'s>(system: &'s System, name: &str) -> Option<&'s BlockDev> {
    let mut all = system.devs.iter();
    all.find(|b| b.name == name || b.dm_name.as_deref() == Some(name))
}

/// The volume group of B, an LVM volume.
fn lvm_group(b: &BlockDev) -> Option<String> {
    b.dm_uuid.as_deref().filter(|u| u.starts_with("LVM-"))?;
    crate::blockdev::split_lvm_dm_name(b.dm_name.as_deref()?).map(|(vg, _)| vg)
}

/// What to do about NODE, which is the device NAME of a disk that is no
/// target: close it, with what is on it (the top of the stack first), but
/// for what the system itself runs from.
fn way_past(sys: &Sys, system: &System, node: &str, name: &str) -> String {
    let quoted = super::shell_quote;
    let itself = dev_named(system, name);
    // The volumes of a group are closed together.
    let vg = itself.and_then(lvm_group);
    let with = system
        .devs
        .iter()
        .filter(|b| vg.is_some() && lvm_group(b) == vg);
    let mut stack: Vec<String> = Vec::new();
    for b in std::iter::once(itself.map_or(name, |b| b.name.as_str()))
        .chain(with.map(|b| b.name.as_str()))
    {
        let on = super::release::stack(&system.devs, b);
        stack.extend(
            on.into_iter()
                .filter(|n| !stack.contains(n))
                .collect::<Vec<_>>(),
        );
    }
    let on_it = |x: &str| dev_named(system, x).is_some_and(|b| stack.contains(&b.name));
    let mut out: Vec<String> = Vec::new();
    let mut mounted: Vec<&str> = Vec::new();
    for m in system
        .mounts
        .iter()
        .filter(|m| {
            on_it(&resolve_name(sys, &m.source))
                || fs_devices(crate::other::Family::current(), sys, &system.devs, m)
                    .iter()
                    .any(|d| on_it(d))
        })
    {
        if m.target == "/" {
            return "it holds the running system's /, so start a rescue system".into();
        }
        if !mounted
            .iter()
            .any(|t| std::path::Path::new(&m.target).starts_with(t))
        {
            mounted.push(&m.target);
            out.push(format!("umount --recursive {}", quoted(&m.target)));
        }
    }
    let swaps = system.swaps.iter().filter(|s| on_it(s));
    out.extend(swaps.map(|s| format!("swapoff /dev/{s}")));
    let pools = system
        .pools
        .iter()
        .filter(|p| p.devices.iter().any(|d| on_it(d)));
    out.extend(pools.map(|p| format!("zpool export {}", quoted(&p.name))));
    for n in stack.iter().rev() {
        // (An array of no size, inactive, isn't in the scan.)
        let b = dev_named(system, n);
        let close = match b.and_then(|b| Some((b, quoted(b.dm_name.as_deref()?)))) {
            Some((b, dm)) => match lvm_group(b) {
                Some(vg) => format!("vgchange --activate n {}", quoted(&vg)),
                None if b
                    .dm_uuid
                    .as_deref()
                    .is_some_and(|u| u.starts_with("CRYPT-")) =>
                {
                    format!("cryptsetup close {dm}")
                }
                None => format!("dmsetup remove {dm}"),
            },
            None if b.map_or(n.starts_with("md"), |b| b.kind == Kind::Md) => {
                format!("mdadm --stop /dev/{n}")
            }
            None => continue,
        };
        if !out.contains(&close) {
            out.push(close);
        }
    }
    let zvol = super::commands::zvol_of(node);
    if let Some(pool) = zvol.as_deref().and_then(|z| z.split('/').next()) {
        out.push(format!("zpool export {}", quoted(pool)));
    }
    if out.is_empty() {
        return "close it or disconnect that disk".into();
    }
    format!("close it ({}) or disconnect that disk", out.join(", then "))
}

/// The ZFS volumes among MADE (the nodes the layout makes) that are here
/// (Linux's zdN), each by its kernel name, with its pool's name: a zvol is
/// no disk but its pool's, on that pool's vdevs (stick-stacks.md N2: the
/// boot stage's run of load found the restore's own keystore zvol, and the
/// LUKS mapping on it, "left alone").  A pool of that name on a bystander
/// is `pool_names`' too.
fn made_zvols(sys: &Sys, made: &[(String, String)]) -> Vec<(String, String)> {
    made.iter()
        .filter_map(|(_, node)| {
            let vol = super::commands::zvol_of(node)?;
            let pool = vol.split('/').next()?.to_string();
            sys.exists(node).then(|| (resolve_name(sys, node), pool))
        })
        .collect()
}

/// B's whole disks for `elsewhere`: B itself, unless it is one of
/// ZVOLS (`made_zvols`), whose pool's vdevs' disks are.  A zvol whose pool
/// shows no vdev disk here (`zpool status` unread or unparsed: the pool
/// can't be shown to be on the targets) stays B itself, as before N2: a
/// bystander's pool of that name must not pass unseen.
fn zvol_disks(system: &System, zvols: &[(String, String)], b: String) -> Vec<String> {
    let Some((_, pool)) = zvols.iter().find(|(z, _)| *z == b) else {
        return vec![b];
    };
    let disks: Vec<String> = system
        .pools
        .iter()
        .filter(|p| p.name == *pool)
        .flat_map(|p| p.devices.iter())
        .flat_map(|d| super::release::bases(&system.devs, d))
        .collect();
    if disks.is_empty() { vec![b] } else { disks }
}

/// `bystander_problems` for NODE, an OpenBSD DUID partition name (DUID.a)
/// the layout's SRC is made as: each disk here with that disklabel UID that
/// is none of TARGETS, or that is a softraid volume (VOLUMES, `bioctl
/// softraid0`, read once, None where it can't be) on a chunk of such a disk.
fn duid_problems(
    opts: &Options,
    system: &System,
    sys: &Sys,
    targets: &[&str],
    volumes: &mut Option<Option<Vec<crate::other::softraid::Volume>>>,
    (src, node): (&str, &str),
    duid: &str,
) -> Vec<Problem> {
    let mut out = Vec::new();
    for t in system
        .disks
        .iter()
        .filter(|t| t.b.serial.as_deref().is_some_and(|d| d.eq_ignore_ascii_case(duid)))
    {
        let vols = volumes.get_or_insert_with(|| {
            let said = sys.run("bioctl", &["softraid0"])?;
            Some(crate::other::softraid::parse_bioctl(&said))
        });
        // A softraid volume is judged by its chunks' disks (one load
        // made on a target is no bystander, whatever --only-disk
        // says of its own sdN); any other disk by itself.
        let vol: Vec<&crate::other::softraid::Volume> = vols
            .iter()
            .flatten()
            .filter(|v| v.device == t.b.name)
            .collect();
        let candidates: Vec<String> = if vol.is_empty() {
            vec![t.b.name.clone()]
        } else {
            vol.iter()
                .flat_map(|v| v.chunks.iter().chain(&v.key_disk))
                .map(|c| c.trim_end_matches(|x: char| x.is_ascii_lowercase()).to_string())
                .collect()
        };
        // (Whether it is a volume of a target's isn't known without bioctl.)
        let foreign =
            |d: &String| !targets.is_empty() && vols.is_some() && !targets.contains(&d.as_str());
        let mut candidates = candidates.into_iter();
        let Some(disk) = candidates.find(|d| opts.bystander(d).is_some() || foreign(d)) else {
            continue;
        };
        let (on, detach) = if disk == t.b.name {
            (String::new(), String::new())
        } else {
            let detach = format!("detach it (bioctl -d {}) or ", t.b.name);
            (format!(" (a softraid volume on /dev/{disk})"), detach)
        };
        let (why, flag) = no_target(opts, &disk);
        out.push(
            Problem::new(
                ProblemCode::BystanderTouched,
                format!(
                    "{node} ({src} of the layout) names the disklabel UID {duid}, which {}{on} has here already, and that {why}: format and mount, which go by the UID, would act on that one; {detach}disconnect that disk, then plan again",
                    t.b.name
                ),
            )
            .with("target", &disk)
            .with("flag", flag)
            .with("dev", node),
        );
    }
    out
}

/// The disklabel UID of an OpenBSD DUID partition name (0123456789abcdef.a).
fn duid_of(node: &str) -> Option<&str> {
    let (d, letter) = node.split_once('.')?;
    (d.len() == 16
        && d.bytes().all(|c| c.is_ascii_hexdigit())
        && letter.len() == 1
        && letter.bytes().all(|c| (b'a'..=b'p').contains(&c)))
    .then_some(d)
}

/// Whether a pool's vdev device `dev` sits exclusively on `targets`: a target
/// whole disk, one of its partitions (or FreeBSD `.eli` provider on one), or a
/// Linux md/dm stack whose underlying whole disks are all in `targets`.
/// Names match exactly: sdaa1 isn't on sda.  illumos' slices (c3t0d0s1)
/// are its disks' parts (other/load.rs names EFI label entries so).
pub fn vdev_on_targets(system: &System, targets: &[&str], dev: &str) -> bool {
    let raw = dev.strip_suffix(".eli").unwrap_or(dev);
    if system.disks.iter().any(|d| {
        targets.contains(&d.b.name.as_str())
            && (d.b.name == raw || d.parts.iter().any(|p| p.name == raw))
    }) {
        return true;
    }
    if system.devs.is_empty() {
        return false;
    }
    // Under mdev (Alpine) /dev/mapper/NAME is a node of its own, not a link
    // to dm-N, so resolve_name gives the mapper name: its kernel name is the
    // device whose dm/name that is.
    let raw = if system.devs.iter().any(|b| b.name == raw) {
        raw
    } else {
        system
            .devs
            .iter()
            .find(|b| b.dm_name.as_deref() == Some(raw))
            .map_or(raw, |b| b.name.as_str())
    };
    let bs = super::release::bases(&system.devs, raw);
    !bs.is_empty()
        && bs.iter().all(|b| {
            system
                .disks
                .iter()
                .any(|d| d.b.name == *b && targets.contains(&d.b.name.as_str()))
        })
}

/// Whether T holds D's partition table as the partition stage writes it, by
/// status's check: the source's identifier (when it has one) and each
/// partition at its sectors, and each GPT name the stage sets after the
/// table (`commands::sfdisk_late_names`: one stopped between the two left
/// the name blank, and a --through rerun would skip the stage).  A source
/// disk with no table gives the stage nothing to check.
pub fn partition_done(d: &Disk, t: &TargetDisk) -> bool {
    let Some(want) = &d.table else { return true };
    let Some(have) = &t.table else { return false };
    let ext = have.extents();
    let named = |p: &super::layout::Part| match (have, &p.label) {
        (Table::Gpt { gpt, .. }, Some(l)) if super::commands::gpt_name_set_late(l) => gpt
            .parts
            .iter()
            .any(|g| g.number == p.number && g.name == *l),
        _ => true,
    };
    want.id
        .as_ref()
        .is_none_or(|id| table_id(have).eq_ignore_ascii_case(id))
        && d.parts.iter().all(|p| {
            ext.iter()
                .any(|&(n, s, len)| n == p.number && s == p.start_lba && len == p.sectors)
                && named(p)
        })
}

/// Haiku and NetBSD (a GPT): the problems of a run that leaves the targets'
/// tables as they are, where one isn't the dump's, entry for entry.  Haiku
/// numbers every partition in a table, and NetBSD names a wedge by its GPT
/// name unless another has it, so one made since the dump could be taken for
/// one of the dump's, and be formatted or mounted (QA 28).  The table load
/// wrote is the dump's, after a reboot too.  Status, partition and close write
/// to no partition, and a blank target has none (a dry run of a later stage).
fn kept_table_problems(
    layout: &Layout,
    opts: &Options,
    system: &System,
    sys: &Sys,
    m: &Mapping,
) -> Vec<Problem> {
    use crate::other::Family;
    let fam = Family::of_layout(&layout.v);
    let stages = opts.stages();
    if m.partition_runs
        || !matches!(fam, Some(Family::Haiku | Family::NetBsd))
        || (stages.iter()).all(|s| matches!(s, Stage::Status | Stage::Partition | Stage::Close))
    {
        return Vec::new();
    }
    let mut out = Vec::new();
    for (src, tgt) in &m.pairs {
        let (Some(d), Some(t)) = (layout.disk(src), system.disk(tgt)) else {
            continue;
        };
        let kind = d.table.as_ref().map(|t| t.kind);
        let netbsd = fam == Some(Family::NetBsd);
        if t.blank() || kind.is_none() || (netbsd && kind != Some(super::layout::TableKind::Gpt)) {
            continue;
        }
        let mut want: Vec<_> = (d.parts.iter())
            .map(|p| (p.number, p.start_lba, p.sectors))
            .collect();
        let mut have = t.table.as_ref().map(Table::extents).unwrap_or_default();
        want.sort_unstable();
        have.sort_unstable();
        let named = |p: &super::layout::Part| match &t.table {
            Some(Table::Gpt { gpt, .. }) => gpt.parts.iter().any(|g| {
                g.number == p.number
                    && g.name == p.label.as_deref().unwrap_or_default()
                    && (p.uuid.as_ref()).is_none_or(|u| u.eq_ignore_ascii_case(&g.uuid))
            }),
            _ => false,
        };
        // (Load's scan names one Haiku makes no partition of so.)
        let skipped = format!("{tgt}_part");
        let why = if want != have || (netbsd && !d.parts.iter().all(named)) {
            "its partition table isn't the dump's (it was changed since)"
        } else if !netbsd && t.parts.iter().any(|p| p.name.starts_with(&skipped)) {
            "Haiku makes no partition of an entry of its partition table"
        } else if netbsd && crate::other::load::stale_wedges(d, tgt, sys) {
            out.push(
                Problem::new(
                    ProblemCode::Other,
                    format!("{src} -> /dev/{tgt}: NetBSD's wedges of it aren't those of its partition table, so this run could format or mount a wrong one: remove them (`dkctl {tgt} delwedge dkN` for each that `dkctl {tgt} listwedges` shows), make them anew with `dkctl {tgt} makewedges`, then run this again"),
                )
                .with("disk", src)
                .with("target", tgt),
            );
            continue;
        } else {
            continue;
        };
        // (Not --erase where load can't write that table.)
        let unfit = (layout.device(src))
            .and_then(|v| super::unmakeable::misfit(&layout.v, v, t.b.size_bytes));
        let way = if d.parts.iter().any(|p| p.extended || p.logical) {
            "load can't write the dump's table, which has an extended partition, on Haiku: undo the change to the table there, or dump and back up again".to_string()
        } else if let Some((_, way)) = unfit {
            format!("load can't write the dump's table to this disk: {way}")
        } else {
            format!("write the dump's table there first with --only partition --erase /dev/{tgt} (which loses what is on that disk now), then run the stages after it")
        };
        out.push(
            Problem::new(
                ProblemCode::Other,
                format!("{src} -> /dev/{tgt}: {why}, and this run leaves the table as it is, so it could format or mount a wrong partition: {way}"),
            )
            .with("disk", src)
            .with("target", tgt),
        );
    }
    out
}

/// Where the partition stage records what it did to target disk TGT (a
/// kernel name): the table it wrote, or, for a source disk with no table,
/// the wipe its content goes on.  `RUN_DIR` is the rescue system's tmpfs: a
/// reboot forgets the record along with the session's mounts, imports and
/// activations, so a record always speaks of what this session did.  Not
/// on Haiku, whose `RUN_DIR` is on the boot volume (/var is the boot
/// volume's): there records last across boots, as the restart between
/// partition and format needs (RT14), until a partition stage onto the
/// disk writes it anew; `recorded_ours` says what they count for there.
pub fn table_record(tgt: &str) -> String {
    format!("{RUN_DIR}/partitioned/{tgt}")
}

/// What the record of D on T says: the layout (its host and dump time), the
/// source disk, the target, and the table and partitions written (with
/// --fit-largest, the fitted ones; none for a disk with no table).
///
/// The target is named by what the kernel says of it in sysfs, which holds
/// for as long as the disk stays attached: its name, its size, and the
/// serial and WWID its driver or block device gives (device/serial or
/// NAME/serial, device/wwid or NAME/wwid), empty when it gives none.  Not
/// by udev's `ID_SERIAL_SHORT` or `ID_WWN`, which `BlockDev` also falls
/// back to (a USB disk's serial, say): udev rewrites its
/// database on every change event, and a field that came or went between
/// two runs would make the record miss, so a --through rerun would wipe a
/// disk load had already restored.  A disk swapped in under the same name,
/// with the same size and kernel serial and the table load wrote, is the
/// one case the record can't tell; the table check makes it a clone of the
/// target load wrote, and a hot-swap mid-restore isn't one load supports.
/// Off Linux, which has no sysfs, the serial and WWID are the scan's
/// (`kernel_identity`), so a disk swapped in under the same node and size
/// there is told apart by them too.  The size is the kernel's
/// (`kernel_size`), not one the partition stage itself rewrites.
pub fn table_record_text(layout: &Layout, d: &Disk, t: &TargetDisk, sys: &Sys) -> String {
    record_text(layout, d, t, kernel_size(sys, t), &kernel_identity(sys, t))
}

/// Target T's size as its partition record (`table_record_text`) and the
/// partition stage's unfinished mark name it: the scan's, but on NetBSD the
/// kernel's own sector count (drvctl's disk-info geometry).  NetBSD's scan
/// sizes a disk by its disklabel's total sectors (other/load.rs
/// `labelled_size`), and the partition stage writes the source's disklabel
/// as it was, total sectors and all: on a bigger target the size read back
/// after the stage was the source's, never the one the record was written
/// with, so the stage it had just finished read "not done" (BackShot2
/// netbsd11-a19cf419eb0b1d37, bs2a-20261221-1829: `target_size` +435 MiB,
/// "the source's table, but no record that load wrote it").  As the DUID
/// (`identity_on`).  Where drvctl gives no answer (not root, a driver
/// without disk-info), the scan's, as before.
pub fn kernel_size(sys: &Sys, t: &TargetDisk) -> u64 {
    size_on(crate::other::Family::current(), sys, t)
}

/// `kernel_size` as it is on FAM (None: Linux).
fn size_on(fam: Option<crate::other::Family>, sys: &Sys, t: &TargetDisk) -> u64 {
    if fam != Some(crate::other::Family::NetBsd) {
        return t.b.size_bytes;
    }
    let geo = |k: &str| {
        sys.run(
            "drvctl",
            &["-p", &t.b.name, &format!("disk-info/geometry/{k}")],
        )
        .and_then(|o| o.trim().parse::<u64>().ok())
        .filter(|&n| n > 0)
    };
    geo("sectors-per-unit")
        .zip(geo("sector-size"))
        .and_then(|(n, b)| n.checked_mul(b))
        .unwrap_or(t.b.size_bytes)
}

/// What target T's kernel identity is, as its partition record
/// (`table_record_text`) names it: (serial, WWID).  On Linux, what its
/// driver or its block device gives in sysfs (device/serial, else
/// NAME/serial; device/wwid, else NAME/wwid), empty when neither gives
/// one; off Linux, the scan's (other/load.rs), empty when it found none.
pub fn kernel_identity(sys: &Sys, t: &TargetDisk) -> (String, String) {
    identity_on(crate::other::Family::current(), sys, t)
}

/// `kernel_identity` as it is on FAM (None: Linux).  On OpenBSD and NetBSD
/// the scan's serial is the disklabel's DUID (other/labelled.rs, from
/// hw.disknames), which the partition stage itself writes: the record
/// written for the target as it was would never be the one read back after
/// it (`RT10j` review: openbsd8-crypt's partition stage "not done"), so there
/// the record leaves it out, as before `RustAudit1` HD2-04.
fn identity_on(fam: Option<crate::other::Family>, sys: &Sys, t: &TargetDisk) -> (String, String) {
    use crate::other::Family;
    if let Some(f) = fam {
        let serial = match f {
            Family::OpenBsd | Family::NetBsd => String::new(),
            _ => t.b.serial.clone().unwrap_or_default(),
        };
        return (serial, t.b.wwid.clone().unwrap_or_default());
    }
    // The driver's (device/serial: NVMe's controller, eMMC; device/wwid:
    // SCSI and SATA with VPD page 0x83), else the block device's own
    // (/sys/block/NAME/serial: virtio-blk, which has no device/serial;
    // /sys/block/NAME/wwid: an NVMe namespace's), as `BlockDev`'s serial
    // reads them (holt-json.md open question 43).  Reading device/ alone
    // left every virtio disk with neither, so the partition stage's
    // unfinished mark matched any disk of the same size under the name
    // (audit Batch 6 re-check, exec-3 X4).
    let attr = |a: &str| {
        sys.read_trim(&format!("/sys/block/{}/device/{a}", t.b.name))
            .or_else(|| sys.read_trim(&format!("/sys/block/{}/{a}", t.b.name)))
            .unwrap_or_default()
    };
    (attr("serial"), attr("wwid"))
}

/// The record of D on T, T's size being SIZE (`kernel_size`) and its
/// kernel identity (SERIAL, WWID).
fn record_text(
    layout: &Layout,
    d: &Disk,
    t: &TargetDisk,
    size: u64,
    (serial, wwid): &(String, String),
) -> String {
    let mut s = format!(
        "layout {} {}\nsource {}\ntarget {} size={size} serial={serial} wwid={wwid}\n",
        layout.hostname(),
        layout.str_at(&["generated"]).unwrap_or("-"),
        d.name,
        t.b.name,
    );
    match &d.table {
        Some(tb) => s += &format!("table {}\n", tb.id.as_deref().unwrap_or("-")),
        None => s += "no table: wiped\n",
    }
    for p in &d.parts {
        s += &format!("partition {} {} {}\n", p.number, p.start_lba, p.sectors);
    }
    s
}

/// The record of each target, for the partition stage to write: with a
/// fitted table, a last line naming the flag that fitted it (`fit
/// --fit vda=60`), so a later run (and its client) can pass the same one.
fn records(
    layout: &Layout,
    system: &System,
    m: &Mapping,
    sys: &Sys,
    fit: &Fit,
) -> Vec<(String, String)> {
    m.pairs
        .iter()
        .filter_map(|(s, t)| Some((layout.disk(s)?, system.disk(t)?)))
        .map(|(d, t)| {
            let mut text = table_record_text(layout, d, t, sys);
            if let Some(f) = fit.disks.iter().find(|f| f.disk == d.name) {
                text += &format!("{FIT_LINE}{}\n", f.by.flag(&d.name));
            }
            (table_record(&t.b.name), text)
        })
        .collect()
}

/// The record's line naming the fit that wrote the table.
const FIT_LINE: &str = "fit ";

/// A record's text without its fit line: what `table_record_text` gives.
/// Which flag fitted a table doesn't change what the table is, and the
/// partition lines already say the sizes, so a record still matches when
/// the same geometry is asked for by another flag.
fn without_fit(record: &str) -> String {
    record
        .lines()
        .filter(|l| !l.starts_with(FIT_LINE))
        .map(|l| format!("{l}\n"))
        .collect()
}

/// The flag the record on T names as the fit that wrote its table
/// (`records`), when it names one and is a record of LAYOUT's disk D.
pub fn recorded_fit(layout: &Layout, d: &Disk, t: &TargetDisk, sys: &Sys) -> Option<String> {
    let r = sys.read(&table_record(&t.b.name))?;
    // Its layout and source lines are this layout's and D's.
    let want = table_record_text(layout, d, t, sys);
    let head: Vec<&str> = want.lines().take(2).collect();
    if r.lines().take(2).ne(head.iter().copied()) {
        return None;
    }
    r.lines()
        .find_map(|l| l.strip_prefix(FIT_LINE).map(str::to_string))
}

/// Whether this rescue session's partition stage wrote D's table on T (or,
/// with no table, wiped T for D's content).
pub fn load_wrote(layout: &Layout, d: &Disk, t: &TargetDisk, sys: &Sys) -> bool {
    sys.read(&table_record(&t.b.name))
        .is_some_and(|r| without_fit(&r) == table_record_text(layout, d, t, sys))
}

/// Whether this rescue session's partition stage wiped T for D, whatever
/// table it wrote: LAYOUT is the source's here, before a --fit gives its
/// partitions other sizes, and the record has those.
fn load_wiped(layout: &Layout, d: &Disk, t: &TargetDisk, sys: &Sys) -> bool {
    // Its first lines: the layout, the source disk, the target disk.
    let head = |r: &str| r.lines().take(3).map(str::to_string).collect::<Vec<_>>();
    sys.read(&table_record(&t.b.name))
        .is_some_and(|r| head(&r) == head(&table_record_text(layout, d, t, sys)))
}

/// Whether the partition stage counts as done on T: `partition_done`, and,
/// for a target named with --erase, a record that load wrote that table in
/// this session.  The source's own disk as found carries the source's table
/// too (same disk, same table: the usual bare-metal restore), and what the
/// old system has on it (an active volume group, its filesystems, its
/// /etc) isn't load's; --erase asked for it wiped (layload.md, "Safety",
/// rule 4).  A source disk with no table has nothing for `partition_done` to
/// check, but the stage is the one that wipes and zeroes its target: named
/// with --erase, it's done only by the record too, or the old filesystem
/// there (the source's own, its UUID the layout's) would pass for format's.
/// While this session's partition stage on T stopped or failed before its
/// end (`status::partition_unfinished_on`), it isn't done: the protective
/// MBR's bytes and the late GPT names come after the table (audit exec-3).
pub fn partition_counts_done(
    layout: &Layout,
    d: &Disk,
    t: &TargetDisk,
    opts: &Options,
    sys: &Sys,
) -> bool {
    partition_done(d, t)
        && (!is_erased(opts, t, sys) || load_wrote(layout, d, t, sys))
        && !super::status::partition_unfinished_on(layout, &d.name, t, sys)
}

/// A target named with --erase that passes `partition_done` (the source's
/// table there, or the source disk has none), with no record that load
/// wrote it: the partition stage runs.
pub fn unrecorded(layout: &Layout, d: &Disk, t: &TargetDisk, opts: &Options, sys: &Sys) -> bool {
    partition_done(d, t) && is_erased(opts, t, sys) && !load_wrote(layout, d, t, sys)
}

/// Whether this run's partition stage wipes the targets: --only partition
/// does; --through (and the plan, --only plan too, which ends in the
/// --through command to run) skips it once status shows it done on every
/// target, as exec does.
pub(crate) fn partition_runs(
    layout: &Layout,
    opts: &Options,
    system: &System,
    sys: &Sys,
    m: &Mapping,
) -> bool {
    if let Some(s) = opts.only.filter(|s| *s != Stage::Plan) {
        return s == Stage::Partition;
    }
    let done = m
        .pairs
        .iter()
        .all(|(s, t)| match (layout.disk(s), system.disk(t)) {
            (Some(d), Some(t)) => partition_counts_done(layout, d, t, opts, sys),
            _ => true,
        });
    !(sys.privileged && done)
}

/// Where DISK, or anything stacked on it, is mounted at a place that IS_AT
/// takes: the first such mount point.
fn mounted_where<'a>(
    sys: &Sys,
    system: &'a System,
    disk: &str,
    is_at: &dyn Fn(&str) -> bool,
) -> Option<&'a str> {
    // A mount is matched by its devno or by its source's name (a btrfs mount
    // reports an anonymous `0:N` devno, so only its source matches), and a
    // name in the stack as `in_stack` has it.
    let stack = super::release::stack(&system.devs, disk);
    let devno = |n: &str| {
        system
            .devs
            .iter()
            .find(|b| b.name == n)
            .map(|b| b.devno.clone())
    };
    let mut mounts = system.mounts.iter().filter(|m| is_at(&m.target));
    let on = mounts.find(|m| {
        stack
            .iter()
            .any(|n| devno(n).as_deref() == Some(m.devno.as_str()))
            || in_stack(system, &stack, &resolve_name(sys, &m.source))
            || fs_devices(crate::other::Family::current(), sys, &system.devs, m)
                .iter()
                .any(|d| stack.contains(d))
    });
    on.map(|m| m.target.as_str())
}

/// Whether X names something in STACK: by its kernel name (`dm-N`) or its
/// `dm_name` (mdev's /dev/mapper/<dm_name> is a block node of its own, no
/// link to dm-N).
fn in_stack(system: &System, stack: &[String], x: &str) -> bool {
    stack.iter().any(|n| {
        n == x
            || system
                .devs
                .iter()
                .any(|b| b.name == *n && b.dm_name.as_deref() == Some(x))
    })
}

/// Whether the mount point T is --target or under it.
fn under_target(opts: &Options, t: &str) -> bool {
    t == opts.target || t.starts_with(&format!("{}/", opts.target.trim_end_matches('/')))
}

/// What has DISK, or anything stacked on it, in use that close doesn't take
/// off: a mount neither under --target nor at one of RUN_MOUNTS
/// (`commands::run_mounts`), or swap.
fn other_uses(
    sys: &Sys,
    system: &System,
    opts: &Options,
    run_mounts: &[String],
    disk: &str,
) -> Vec<String> {
    let mut out = Vec::new();
    for name in super::release::stack(&system.devs, disk) {
        let Some(b) = system.devs.iter().find(|b| b.name == name) else {
            continue;
        };
        let what = super::release::describe(b);
        let is_b = |x: &str| x == b.name || b.dm_name.as_deref() == Some(x);
        for m in &system.mounts {
            if !under_target(opts, &m.target)
                && !run_mounts.contains(&m.target)
                && (m.devno == b.devno
                    || is_b(&resolve_name(sys, &m.source))
                    || fs_devices(crate::other::Family::current(), sys, &system.devs, m)
                        .contains(&b.name))
            {
                out.push(format!("{what} is mounted at {}", m.target));
            }
        }
        if system.swaps.iter().any(|x| is_b(x)) {
            out.push(format!("{what} is in use as swap"));
        }
    }
    out
}

/// Whether what busies DISK is load's own, from an earlier stage of this
/// layout: anything stacked on it mounted under --target (the mount
/// stage's), or one of the layout's pools imported there (assemble's).
/// Neither let go of nor refused (layload.md, "Safety", rule 4).
fn loads_own(sys: &Sys, system: &System, opts: &Options, pools: &[String], disk: &str) -> bool {
    let stack = super::release::stack(&system.devs, disk);
    mounted_where(sys, system, disk, &|t| under_target(opts, t)).is_some()
        || system.pools.iter().any(|p| {
            p.is_ours(pools, &opts.target)
                && p.devices.iter().any(|d| in_stack(system, &stack, d))
        })
}

/// What holds the targets named with --erase, let go of at the start of the
/// partition stage (release.rs).  LAYOUT is the one the stages build from.
/// A target that `is_ours` (an earlier stage's, or the source's own disk) goes
/// the same way, with the same refusals, when the partition stage will run;
/// when the stage won't run (done already, under --through: the table
/// load's by its record), nothing is let go and nothing refused.  Load's own
/// in its stack, when the stage will run, is refused: wipefs couldn't open
/// the disk under it.
fn release_holders(layout: &Layout, opts: &Options, system: &System, sys: &Sys, m: &mut Mapping) {
    let runs = partition_runs(layout, opts, system, sys, m);
    if runs {
        for (src, tgt) in &m.pairs {
            let (Some(d), Some(t)) = (layout.disk(src), system.disk(tgt)) else {
                continue;
            };
            if unrecorded(layout, d, t, opts, sys) {
                let what = if d.table.is_some() {
                    "wrote this table (the source's table, as on the source's own disk as found"
                } else {
                    "wiped this disk (its source has no table, its content goes on the disk itself"
                };
                m.notes.push(
                    Note::new(NoteCode::PartitionRuns, format!("{src} -> {}: the partition stage runs: --erase and no record that load {what}; {}), so what's on it is let go of and wiped", t.path(), table_record(tgt)))
                        .with("disk", src)
                        .with("target", tgt),
                );
            }
        }
    }
    if !m.ours_busy.is_empty() && runs {
        let pools = layout_pools(layout);
        let run_mounts = super::commands::run_mounts(layout);
        for name in m.ours_busy.clone() {
            let Some(t) = system.disk(&name) else {
                continue;
            };
            let src = m
                .pairs
                .iter()
                .find(|(_, x)| *x == name)
                .map(|(s, _)| s.clone())
                .unwrap_or_default();
            // What a killed run left mounted in RUN_DIR is load's own too.
            let left = mounted_where(sys, system, &name, &|t| run_mounts.iter().any(|r| r == t));
            // In use elsewhere too, close alone wouldn't free the disk.
            let others = match left {
                Some(_) => other_uses(sys, system, opts, &run_mounts, &name),
                None => Vec::new(),
            };
            if !others.is_empty() {
                m.problems.push(
                    Problem::new(
                        ProblemCode::InUse,
                        format!(
                            "{src} -> {}: the target is in use ({}); refused even with --erase",
                            t.path(),
                            others.join("; ")
                        ),
                    )
                    .with("disk", &src)
                    .with("target", &name)
                    .with("uses", others),
                );
            } else if left.is_some() || loads_own(sys, system, opts, &pools, &name) {
                let at = left.map_or_else(
                    || format!("mounted under {}, or a pool of the layout's imported there", opts.target),
                    |at| format!("mounted at {at}, where a run that didn't end left it"),
                );
                m.problems.push(
                    Problem::new(
                        ProblemCode::OursBusy,
                        format!(
                            "{src} -> {}: the partition stage would wipe it, but load's own is on it, from an earlier stage ({at}); `--only close` first lets go of it",
                            t.path()
                        ),
                    )
                    .with("disk", &src)
                    .with("target", &name),
                );
            } else if !t.hard_use.is_empty() {
                m.problems.push(
                    Problem::new(
                        ProblemCode::InUse,
                        format!(
                            "{src} -> {}: the target is in use ({}); refused even with --erase",
                            t.path(),
                            t.in_use.join("; ")
                        ),
                    )
                    .with("disk", &src)
                    .with("target", &name)
                    .with("uses", t.in_use.clone()),
                );
            } else if !m.held.contains(&name) {
                m.held.push(name);
            }
        }
    }
    if !m.held.is_empty() {
        // Never the stick's disk or the running system's: check_target
        // refuses those as targets, and they aren't let go of either.
        let erased: Vec<String> = m
            .pairs
            .iter()
            .filter_map(|(_, t)| system.disk(t))
            .filter(|t| is_erased(opts, t, sys) && !t.boot_medium && !t.holds_root)
            .map(|t| t.b.name.clone())
            .collect();
        let r = super::release::plan(sys, system, &m.held, &erased);
        for (disk, why) in r.problems {
            let src = m
                .pairs
                .iter()
                .find(|(_, t)| *t == disk)
                .map(|(s, _)| s.clone())
                .unwrap_or_default();
            m.problems.push(
                Problem::new(ProblemCode::HeldUnreleasable, format!("{src} -> /dev/{disk}: the target is held, and what holds it can't be let go: {why}; refused even with --erase"))
                    .with("disk", &src)
                    .with("target", &disk)
                    .with("why", &why),
            );
        }
        for st in &r.steps {
            m.notes.push(
                Note::new(
                    NoteCode::Release,
                    format!(
                        "--erase {}: {} ({}) before it's wiped",
                        st.disks
                            .iter()
                            .map(|d| format!("/dev/{d}"))
                            .collect::<Vec<_>>()
                            .join(", "),
                        st.what(),
                        st.stops.join(", ")
                    ),
                )
                .with("targets", st.disks.clone()),
            );
        }
        m.release = r.steps;
    }
}

/// Whether --erase names T: by its kernel name or /dev path, or by any
/// other path to it (a /dev/disk/by-id link, as bko-rescue names every
/// target: holt-json.md "by_id"), resolved as --map's and the
/// `erase_not_target` check's are (`resolve_name`).  Matching fewer forms
/// than those do left a disk --map took and --erase named unerased: a used
/// target refused, and the source's own disk taken as found (audit mut-10).
pub fn is_erased(opts: &Options, t: &TargetDisk, sys: &Sys) -> bool {
    opts.erase.iter().any(|e| {
        e == &t.path()
            || e == &t.b.name
            || resolve_name(sys, e) == t.b.name
    })
}

/// A disk's most stable /dev/disk/by-id link (holt-json.md, the plan's
/// `by_id`): its WWN's first, then one its serial names, then any other
/// by-id link of the whole disk.  Linux only (udev's); None elsewhere, or
/// where udev gives none.
pub fn by_id(t: &TargetDisk) -> Option<String> {
    let links: Vec<&String> =
        t.b.udev
            .links
            .iter()
            .filter(|l| l.starts_with("/dev/disk/by-id/") && !l.contains("-part"))
            .collect();
    let tail = |l: &str| l.trim_start_matches("/dev/disk/by-id/").to_string();
    if let Some(l) = links.iter().find(|l| tail(l).starts_with("wwn-")) {
        return Some(l.to_string());
    }
    if let Some(sn) = t.b.serial.as_deref().filter(|s| !s.is_empty()) {
        if let Some(l) = links.iter().find(|l| tail(l).contains(sn)) {
            return Some(l.to_string());
        }
    }
    links.first().map(ToString::to_string)
}

/// The refusal of a disk whose `use_unknown` is WHY.
fn use_unknown_text(why: &str) -> String {
    format!(
        "{why}, so it isn't known whether this disk is in use (mounted, swap or a ZFS pool's); refused even with --erase: unplug a disk that is failing, or restart, and try again"
    )
}

/// The same as a problem of the source disk SRC's target T.
fn use_unknown_problem(src: &str, t: &TargetDisk, why: &str) -> Problem {
    let text = format!("{src} -> {}: {}", t.path(), use_unknown_text(why));
    Problem::new(ProblemCode::UseUnknown, text)
        .with("disk", src)
        .with("target", &t.b.name)
        .with("why", why)
}

/// What the probes find on T (holt-json.md, the plan's `contents`): per
/// signature its device, type and label, the device's size, and the space
/// used where the superblock says it without mounting (ext's and XFS's free
/// blocks, btrfs's bytes used), else null.  Read as scan read them: the
/// whole disk when it has no table, and each partition.  A device that
/// can't be opened here (off Linux, not root), or read, has what scan
/// found of it.
pub fn contents(sys: &Sys, t: &TargetDisk) -> Vec<crate::json::Value> {
    use crate::json::{Obj, Value};
    let mut out = Vec::new();
    let devs: Vec<&BlockDev> = if t.table.is_none() {
        std::iter::once(&t.b).chain(t.parts.iter()).collect()
    } else {
        t.parts.iter().collect()
    };
    for d in devs {
        let found = sys.open_dev(&d.dev_path()).and_then(|src| {
            let c = crate::probe::probe_all(&src);
            (!c.is_empty() || src.read_error().is_none()).then_some(c)
        });
        let Some(found) = found else {
            // scan's own words for it: "vdb1: ext4 UUID=... LABEL=...".
            for sig in t
                .signatures
                .iter()
                .filter_map(|x| x.strip_prefix(&format!("{}: ", d.name)))
            {
                let sig = sig.strip_suffix(" (from udev)").unwrap_or(sig);
                let (rest, label) = match sig.split_once(" LABEL=") {
                    Some((r, l)) => (r, Some(l.to_string())),
                    None => (sig, None),
                };
                let kind = rest.split(' ').next().unwrap_or(rest);
                out.push(
                    Obj::new()
                        .set("dev", d.name.as_str())
                        .set("type", kind)
                        .set("label", label)
                        .set("size_bytes", d.size_bytes)
                        .set("used_bytes", Value::Null)
                        .build(),
                );
            }
            continue;
        };
        for c in found {
            let used = used_bytes(&c.kind, &c.to_json());
            out.push(
                Obj::new()
                    .set("dev", d.name.as_str())
                    .set("type", c.kind.as_str())
                    .set("label", c.label.clone())
                    .set("size_bytes", d.size_bytes)
                    .set("used_bytes", used)
                    .build(),
            );
        }
    }
    out
}

/// The bytes a filesystem of KIND uses, from its probe's JSON J: ext's
/// and XFS's blocks less free blocks, times the block size; btrfs's
/// `bytes_used`.  None for another type, or a superblock whose figures
/// overflow a u64 (a damaged one: no real filesystem holds 2^64 bytes).
pub(crate) fn used_bytes(kind: &str, j: &crate::json::Value) -> Option<u64> {
    let u = |k: &str| j.get(k).and_then(crate::json::Value::as_u64);
    match kind {
        "ext2" | "ext3" | "ext4" | "xfs" => u("blocks")?
            .saturating_sub(u("free_blocks")?)
            .checked_mul(u("block_size")?),
        "btrfs" => u("bytes_used"),
        _ => None,
    }
}

/// Whether the mount at `MOUNT_POINT` is of something on T: one of its
/// devices or what's stacked on them (LUKS, LVM, md), as scan reads mounts;
/// on the other systems, as their scan found it (`TargetDisk::mounted`).
fn holds_mount(
    fam: Option<crate::other::Family>,
    sys: &Sys,
    system: &System,
    t: &TargetDisk,
    mount_point: &str,
) -> bool {
    t.mounted.iter().any(|(_, at)| at == mount_point)
        || system
            .mounts
            .iter()
            .find(|m| m.target == mount_point)
            .is_some_and(|m| holds_on(fam, sys, system, t, m))
}

/// Whether the mount M is of something on T (`holds_mount`'s test) on the
/// system FAM (None: Linux), also where M's filesystem is on several devices
/// and another one is its source (`fs_devices`).
fn holds_on(
    fam: Option<crate::other::Family>,
    sys: &Sys,
    system: &System,
    t: &TargetDisk,
    m: &Mount,
) -> bool {
    holds_source(fam, sys, system, t, m)
        || fs_devices(fam, sys, &system.devs, m)
            .iter()
            .any(|d| names_on(system, t).contains(d))
}

/// T, its partitions and what's stacked on them, by their kernel names.
fn names_on(system: &System, t: &TargetDisk) -> Vec<String> {
    let mut names: Vec<String> = std::iter::once(t.b.name.clone())
        .chain(t.parts.iter().map(|p| p.name.clone()))
        .collect();
    names.extend(super::release::stack(&system.devs, &t.b.name));
    names
}

/// Whether M's device number or its source, named as `resolve_name_on` names
/// it on the system FAM, is something on T.  An empty device number (the
/// BSDs' and illumos' scans fill in none, for mounts or devices) never
/// matches: only the names do there (RT14: every disk "held" the
/// repository's mount, so a plan refused them all), and what's stacked on a
/// disk there is the scan's (`TargetDisk::mounted`).
fn holds_source(
    fam: Option<crate::other::Family>,
    sys: &Sys,
    system: &System,
    t: &TargetDisk,
    m: &Mount,
) -> bool {
    let names = names_on(system, t);
    let src = resolve_name_on(fam, sys, &m.source);
    let devno = |d: &str| !m.devno.is_empty() && d == m.devno;
    names.iter().any(|n| {
        let b = system.devs.iter().find(|b| b.name == *n);
        *n == src
            || b.is_some_and(|b| devno(&b.devno) || b.dm_name.as_deref() == Some(src.as_str()))
    }) || std::iter::once(&t.b)
        .chain(t.parts.iter())
        .any(|b| devno(&b.devno))
        || (fam == Some(crate::other::Family::Haiku) && haiku_node_of(&t.b.name, &m.source))
}

/// Whether SPEC is a /dev/disk node of Haiku disk DISK (`haiku::name_of`'s
/// name): its raw device, or any node in its directory (a partition's,
/// whatever its index, a logical one's 0_1 or 1_0 too), as df names a
/// mount's device.  The disk's directory tells it, whether or not the scan
/// has a partition of that name (`haiku::part_name`).
fn haiku_node_of(disk: &str, spec: &str) -> bool {
    let dir = crate::other::haiku::dir_of(disk);
    spec.strip_prefix(dir.as_str())
        .and_then(|r| r.strip_prefix('/'))
        .is_some_and(|r| {
            !r.is_empty() && !r.contains('/') && (r == "raw" || r.split('_').all(|c| !c.is_empty() && c.bytes().all(|b| b.is_ascii_digit())))
        })
}

/// The disk scanned here that the mount M is on, when none of TARGETS (the
/// run's target disks, by kernel name) holds it: another restore's tree
/// left mounted under --target, a disk mounted there by hand (audit
/// exec-2).  Of a filesystem on several devices, the first disk that holds
/// one which is on no target.  None when a target holds it, when there are
/// no targets, and when nothing here can be named for it (a ZFS dataset, a device that
/// isn't here, a tmpfs): taken as the run's own, as before.  Off Linux the
/// scan says what is on a disk (`TargetDisk::mounted`), a pool's datasets
/// too; not where a listing that would say so gave no answer
/// (`use_unknown`: an `OpenBSD` softraid volume whose chunk is a target's).
fn foreign_disk(sys: &Sys, system: &System, targets: &[String], m: &Mount) -> Option<String> {
    if targets.is_empty() {
        return None;
    }
    let (ours, others): (Vec<&TargetDisk>, Vec<&TargetDisk>) = system
        .disks
        .iter()
        .partition(|d| targets.contains(&d.b.name));
    let seen = |t: &TargetDisk| {
        let mut all = t.mounted.iter();
        all.any(|(dev, at)| *dev == m.source && *at == m.target)
    };
    let fam = crate::other::Family::current();
    let mut astray = fs_devices(fam, sys, &system.devs, m);
    astray.retain(|d| !ours.iter().any(|t| names_on(system, t).contains(d)));
    let astray_on = |t: &&&TargetDisk| names_on(system, t).iter().any(|n| astray.contains(n));
    if let Some(t) = others.iter().find(astray_on) {
        return Some(t.b.name.clone());
    }
    let on = |t: &TargetDisk| seen(t) || holds_source(fam, sys, system, t, m);
    // (Only the other systems' scan gives a mount no ID.)
    let unknown = |t: &TargetDisk| m.id == 0 && t.use_unknown.is_some();
    if ours.iter().any(|t| on(t) || unknown(t)) {
        return None;
    }
    let other = others.into_iter().find(|t| on(t));
    other.map(|t| t.b.name.clone())
}

/// The disk scanned here that the ZFS dataset M's pool sits on, when none
/// of TARGETS holds any of its vdevs: another restore's pool imported with
/// its datasets mounted under --target (audit exec-2-only, A25's gaps).
/// None for a mount that isn't ZFS, a pool not imported here (`zpool
/// status` unread), one with a vdev on a target (the run's own: a ZFS
/// layout's pool, whatever its name or altroot), and one whose vdevs are
/// on no disk here.  Linux only: elsewhere `foreign_disk` tells it.
fn foreign_pool(system: &System, targets: &[String], m: &Mount) -> Option<String> {
    if m.fstype != "zfs" || targets.is_empty() || crate::other::Family::current().is_some() {
        return None;
    }
    let name = m.source.split('/').next()?;
    let pool = system.pools.iter().find(|p| p.name == name)?;
    // A vdev is on T: its kernel name is in T's stack (partitions, LUKS,
    // md, dm), or the dm_name of one there.
    let on = |t: &TargetDisk| {
        let stack = super::release::stack(&system.devs, &t.b.name);
        pool.devices.iter().any(|d| {
            *d == t.b.name
                || t.parts.iter().any(|p| p.name == *d)
                || stack.iter().any(|n| {
                    n == d
                        || system
                            .devs
                            .iter()
                            .any(|b| b.name == *n && b.dm_name.as_deref() == Some(d.as_str()))
                })
        })
    };
    let (ours, others): (Vec<&TargetDisk>, Vec<&TargetDisk>) = system
        .disks
        .iter()
        .partition(|d| targets.contains(&d.b.name));
    if ours.iter().any(|t| on(t)) {
        return None;
    }
    others.into_iter().find(|t| on(t)).map(|t| t.b.name.clone())
}

/// Whether M, one of ALL, can't be reached: `mounts::hidden`; or, in a list
/// with no mount IDs (the other systems', in the order they were mounted), a
/// later one is at its place or above it, above --target too (a disk mounted
/// at /mnt since).
pub(crate) fn hidden_in(all: &[Mount], m: &Mount) -> bool {
    let over = |n: &Mount| at_or_below(&n.target, &m.target);
    let mut later = all.iter().rev().take_while(|n| !std::ptr::eq(*n, m));
    mounts::hidden(all, m) || (m.id == 0 && later.any(over))
}

/// Whether PATH is DIR or below it.
fn at_or_below(dir: &str, path: &str) -> bool {
    let rest = path.strip_prefix(dir.trim_end_matches('/'));
    path == dir || rest.is_some_and(|rest| rest.starts_with('/'))
}

/// The places among PLACES (--target and the tree's mount points) where
/// the mount a write there goes to is on a disk here that none of TARGETS
/// is: (place, that disk).  That mount is the deepest reachable one (not
/// `hidden_in`) at the place or above it, within TREE (--target): a
/// mount above --target (the rescue system's own /) isn't the tree's.  It
/// is another restore's tree mounted there, over the targets' or with none
/// of theirs mounted (audit exec-2-only): on a disk (`foreign_disk`), or
/// its ZFS pool on one (`foreign_pool`), or a mount of it above a place
/// with nothing of the targets' reachable at the place itself (A25's
/// gaps).  A place with nothing of the tree's mounted at it or above it,
/// or whose mount nothing here can name (a tmpfs), isn't listed.
pub(crate) fn foreign_tree(
    sys: &Sys,
    system: &System,
    targets: &[String],
    tree: &str,
    places: &[String],
) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    for p in places {
        if out.iter().any(|(q, _)| q == p) {
            continue;
        }
        // The deepest; of two there (a list without mount IDs), the last.
        let top = system
            .mounts
            .iter()
            .filter(|m| {
                at_or_below(tree, &m.target)
                    && at_or_below(&m.target, p)
                    && !hidden_in(&system.mounts, m)
            })
            .fold(None::<&Mount>, |best, m| match best {
                Some(b) if b.target.len() > m.target.len() => Some(b),
                _ => Some(m),
            });
        if let Some(d) = top.and_then(|m| {
            foreign_disk(sys, system, targets, m).or_else(|| foreign_pool(system, targets, m))
        }) {
            out.push((p.clone(), d));
        }
    }
    out
}

/// The mount point a local --repo is under: the longest mount here that
/// holds it.  None for a repository that isn't a local path.  On Haiku
/// the repository's real path too (`real_path`): its /tmp is a link to
/// /boot/system/cache/tmp, and df names a volume mounted at /tmp/bko-repo
/// by the real path (RT14 rt17a); elsewhere the path as given, as before.
fn repo_mount(
    fam: Option<crate::other::Family>,
    sys: &Sys,
    system: &System,
    opts: &Options,
) -> Option<String> {
    let repo = opts.repo.as_deref().filter(|r| r.starts_with('/'))?;
    let mut paths = vec![repo.to_string()];
    if fam == Some(crate::other::Family::Haiku) {
        paths.extend(real_path(sys, repo).filter(|r| r != repo));
    }
    system
        .mounts
        .iter()
        .map(|m| m.target.as_str())
        .filter(|t| {
            paths.iter().any(|repo| {
                *t == "/"
                    || repo == *t
                    || repo.starts_with(&format!("{}/", t.trim_end_matches('/')))
            })
        })
        .max_by_key(|t| t.len())
        .map(str::to_string)
}

/// PATH with its links resolved, as an absolute path on SYS (its root
/// taken off): its nearest ancestor that exists, canonicalized, and the
/// rest as given.  None when not even / resolves.
fn real_path(sys: &Sys, path: &str) -> Option<String> {
    let mut head = path.trim_end_matches('/').to_string();
    let mut tail: Vec<String> = Vec::new();
    // (The root canonicalized too: a test's under a link, macOS's /var.)
    let root = std::fs::canonicalize(sys.root()).unwrap_or_else(|_| sys.root().to_path_buf());
    loop {
        if let Ok(c) = std::fs::canonicalize(sys.p(if head.is_empty() { "/" } else { &head })) {
            let rel = c
                .strip_prefix(&root)
                .or_else(|_| c.strip_prefix(sys.root()))
                .ok()?
                .to_string_lossy()
                .into_owned();
            let mut out = format!("/{}", rel.trim_start_matches('/'));
            for t in tail.iter().rev() {
                if !out.ends_with('/') {
                    out.push('/');
                }
                out.push_str(t);
            }
            return Some(out);
        }
        let (h, t) = head.rsplit_once('/')?;
        tail.push(t.to_string());
        head = h.to_string();
    }
}

/// Why T can never be a target of LAYOUT here, or None (holt-json.md, the
/// plan's `candidates[].refused`): the stick, the running system's disk,
/// the disk the local --repo is on, one mounted or in use as swap, a
/// read-only one, one whose sector size no source disk has.  A held disk,
/// one that isn't blank and one of another size aren't refused.
pub fn refusal(
    layout: &Layout,
    opts: &Options,
    system: &System,
    sys: &Sys,
    t: &TargetDisk,
) -> Option<(super::codes::RefusalCode, String)> {
    refusal_on(crate::other::Family::current(), layout, opts, system, sys, t)
}

/// `refusal` on the system FAM (None: Linux), whose device paths
/// `resolve_name_on` reads.
pub(crate) fn refusal_on(
    fam: Option<crate::other::Family>,
    layout: &Layout,
    opts: &Options,
    system: &System,
    sys: &Sys,
    t: &TargetDisk,
) -> Option<(super::codes::RefusalCode, String)> {
    use super::codes::RefusalCode as R;
    let p = t.path();
    if t.boot_medium {
        return Some((
            R::BootDisk,
            format!(
                "{} is the disk this system booted from; never a target",
                t.b.name
            ),
        ));
    }
    if t.holds_root {
        return Some((
            R::RunningRoot,
            format!("{} holds the running system's /; never a target", t.b.name),
        ));
    }
    if let Some(flag) = opts.bystander(&t.b.name) {
        return Some((
            R::Bystander,
            format!("{p} is left alone ({flag}); never a target"),
        ));
    }
    if let Some(mp) =
        repo_mount(fam, sys, system, opts).filter(|mp| mp != "/" && holds_mount(fam, sys, system, t, mp))
    {
        return Some((
            R::BackupDrive,
            format!(
                "{p} holds {mp}, where the repository {} is; never a target",
                opts.repo.as_deref().unwrap_or_default()
            ),
        ));
    }
    if !t.hard_use.is_empty() && !only_left_in_run(layout, t) {
        return Some((
            R::InUse,
            format!(
                "{p} is in use ({}); refused even with --erase",
                t.in_use.join("; ")
            ),
        ));
    }
    if let Some(why) = &t.use_unknown {
        let mut used = layout.disks.iter().filter(|d| d.used);
        if !used.any(|d| load_wiped(layout, d, t, sys)) {
            return Some((R::UseUnknown, format!("{p}: {}", use_unknown_text(why))));
        }
    }
    if t.b.read_only == Some(true) {
        return Some((R::ReadOnly, format!("{p} is read-only")));
    }
    let here = t.b.logical_block_size.max(512);
    let used: Vec<&Disk> = layout.disks.iter().filter(|d| d.used).collect();
    if !used.is_empty() && used.iter().all(|d| d.sector_size != here) {
        return Some((
            R::SectorSize,
            format!("{p}: logical sector size {here} here, and no source disk has it"),
        ));
    }
    None
}

/// Whether all that has T in use (`hard_use`) is what a killed run of LAYOUT's
/// left mounted in `RUN_DIR` (`commands::run_mounts`), and T is that run's:
/// load's own, as a mount under --target is, and close takes it off.
fn only_left_in_run(layout: &Layout, t: &TargetDisk) -> bool {
    let ours = layout_uuids(layout);
    let at = super::commands::run_mounts(layout);
    let mut used = layout.disks.iter().filter(|d| d.used);
    used.any(|d| t.is_ours(d, &ours))
        && t.hard_use.iter().all(|u| {
            u.split_once(" is mounted at ")
                .is_some_and(|(_, x)| at.iter().any(|a| a == x))
        })
}

/// Whether target T has a serial or WWID its kernel gives
/// (`kernel_identity`) to tell it from another disk by.
fn has_kernel_identity(sys: &Sys, t: &TargetDisk) -> bool {
    let (serial, wwid) = kernel_identity(sys, t);
    !serial.is_empty() || !wwid.is_empty()
}

/// Whether T is as a partition stage for D that stopped part way leaves
/// a disk: D's table (`carries_layout_table`) and nothing else, no
/// filesystem, container or pool label on it or its partitions, and
/// nothing holding it.  The stage zeroes each partition's first and last
/// MiB and has sfdisk wipe them as it writes the table, and writes
/// nothing on them after it (the late GPT names and the protective MBR's
/// bytes are the table's), so a stop anywhere leaves this, or a blank
/// disk.  A disk that holds anything (an earlier restore's, a clone of
/// the source, the source's own) isn't this, whatever its table: with no
/// serial or WWID to tell it from the disk the stage began on, the erase
/// gate then wants --erase (audit Batch 6 re-check, exec-3 X4).  Nor is
/// a disk with the table and content no probe recognises (raw data, a
/// plain dm-crypt): where the stage zeroed each partition before its
/// sfdisk, it must read zero (`zeroed_as_partition_left_it`; audit
/// open-findings-A entry 5, a clone of the table on a disk with no
/// identity).
fn as_partition_left_it(layout: &Layout, d: &Disk, t: &TargetDisk, sys: &Sys) -> bool {
    carries_layout_table(d, t)
        && t.signatures.is_empty()
        && t.in_use.is_empty()
        && zeroed_as_partition_left_it(layout, d, t, sys)
}

/// Whether each of D's partitions reads zero on T where Linux's
/// partition stage zeroes it before its sfdisk writes the table: its first
/// `ZERO_HEAD` bytes (all of it when it's smaller) and its last
/// `ZERO_TAIL` (`commands::zero_parts`; one inside the disk's first 4 MiB
/// is `commands::zero_disk`'s, the same bytes).  An extended partition
/// holds the EBRs sfdisk writes, and is left out, as there.  Nothing the
/// stage writes after its sfdisk lands there (the late GPT names and the
/// protective MBR's bytes are the table's), so a stop after the table
/// leaves zeros, and a disk with data there isn't the one the stage began
/// on.  A layout of another system's (`other::Family`) has its own
/// partition stage, which zeroes no partition: not read, as before.
/// Bytes past the device's end (a sparse image's) read as zero; a device
/// that can't be opened, or a read that comes back short, doesn't.
fn zeroed_as_partition_left_it(layout: &Layout, d: &Disk, t: &TargetDisk, sys: &Sys) -> bool {
    use super::commands::{ZERO_HEAD, ZERO_TAIL};
    use crate::bytes::ByteSource;
    if crate::other::Family::of_layout(&layout.v).is_some() {
        return true;
    }
    let Some(dev) = sys.open_dev(&t.path()) else {
        return false;
    };
    let ss = d.sector_size.max(1);
    let (head, tail) = (ZERO_HEAD / ss, ZERO_TAIL / ss);
    let zero = |start: u64, sectors: u64| {
        let (Some(from), Some(len)) = (start.checked_mul(ss), sectors.checked_mul(ss)) else {
            return false;
        };
        let end = from.saturating_add(len).min(dev.size());
        let mut at = from;
        while at < end {
            let n = (end - at).min(1 << 20);
            let b = dev.read_at(at, n as usize);
            if b.len() as u64 != n || b.iter().any(|&x| x != 0) {
                return false;
            }
            at += n;
        }
        true
    };
    d.parts
        .iter()
        .filter(|p| !p.extended && p.sectors > 0)
        .all(|p| {
            let h = p.sectors.min(head);
            let t = (p.sectors - h).min(tail);
            zero(p.start_lba, h) && zero(p.start_lba.saturating_add(p.sectors) - t, t)
        })
}

/// Whether T, a disk with no serial or WWID that this session's partition
/// record names (by kernel name and size alone), still is the disk that
/// record speaks of: it carries D's table (`partition_done`), or, for a
/// source disk with no table, `as_load_left_tableless`.
fn still_as_recorded(layout: &Layout, d: &Disk, t: &TargetDisk, sys: &Sys) -> bool {
    if d.table.is_some() {
        partition_done(d, t)
    } else {
        as_load_left_tableless(layout, d, t, sys)
    }
}

/// Whether T holds nothing but what load puts on the target of D, a source
/// disk with no table: no table and no partitions, and every signature on
/// it D's content as the dump has it (its type, and its UUID where the dump
/// gives one; a ZFS member's pool by its name, since a pool made anew gets
/// a new GUID), or what the md array D is a member of has (`LayoutUuids`),
/// or none at all.  The partition stage wipes such a target
/// and zeroes its first 4 MiB and last 1 MiB, and format (or assemble)
/// makes D's content there under the source's UUID, so a disk the record
/// names holds that or nothing; another disk of that size that came up
/// under the name with something else on it (a filesystem of another UUID,
/// a table) isn't it (review-today P-8, LA5's residual for source disks
/// with no table).  A disk that can't be read counts only when the scan
/// found no signature on it.
fn as_load_left_tableless(layout: &Layout, d: &Disk, t: &TargetDisk, sys: &Sys) -> bool {
    use crate::json::Value;
    if t.table.is_some() || !t.parts.is_empty() {
        return false;
    }
    let want = |k: &str| d.content.get(k).and_then(Value::as_str);
    let uuids = layout_uuids(layout);
    let in_array = |x: &crate::probe::Content| {
        want("type") == Some("linux_raid_member")
            && (x.uuid.as_ref()).is_some_and(|u| uuids.in_array(&u.to_ascii_lowercase(), t))
    };
    let Some(f) = sys.open_dev(&t.path()) else {
        return t.signatures.is_empty();
    };
    crate::probe::probe_all(&f).iter().all(|x| {
        in_array(x)
            || Some(x.kind.as_str()) == want("type")
            && match want("uuid") {
                None => true,
                Some(_) if x.kind == "zfs_member" => {
                    want("label").is_some() && x.label.as_deref() == want("label")
                }
                Some(u) => x.uuid.as_deref().is_some_and(|h| h.eq_ignore_ascii_case(u)),
            }
    })
}

/// Whether T carries D's partition table as the partition stage's sfdisk
/// writes it: its identifier (when it has one other than an MBR's 0) and
/// each partition at its sectors.  Not the late GPT names
/// (`partition_done` reads those), which a stop after sfdisk leaves blank.
/// A source disk with no table: never (its stage only wipes).
fn carries_layout_table(d: &Disk, t: &TargetDisk) -> bool {
    let (Some(want), Some(have)) = (&d.table, &t.table) else {
        return false;
    };
    let ext = have.extents();
    want.id
        .as_ref()
        .filter(|id| id.as_str() != "0x00000000")
        .is_none_or(|id| table_id(have).eq_ignore_ascii_case(id))
        && d.parts.iter().all(|p| {
            ext.iter()
                .any(|&(n, s, len)| n == p.number && s == p.start_lba && len == p.sectors)
        })
}

/// Whether this session's partition stage wrote T for one of LAYOUT's used
/// disks (`load_wrote`, for any of them): a candidate that isn't a target
/// has no source of its own.
pub fn recorded_for_any(layout: &Layout, t: &TargetDisk, sys: &Sys) -> bool {
    layout
        .disks
        .iter()
        .filter(|d| d.used)
        .any(|d| load_wrote(layout, d, t, sys))
}

/// Never over the old system (holt-json.md, J19; in text mode too since
/// audit mut-1): every target that isn't blank must be named with --erase,
/// or have this session's partition record.  `TargetDisk::is_ours` is no exception: the
/// source machine's own disk as found carries the layout's identifiers
/// too.  A target the mapping refused already (`not_blank`, held, `in_use`)
/// isn't refused twice.
pub fn erase_gate(
    layout: &Layout,
    opts: &Options,
    system: &System,
    sys: &Sys,
    m: &Mapping,
) -> Vec<Problem> {
    let ours = layout_uuids(layout);
    let mut out = Vec::new();
    for (src, tgt) in &m.pairs {
        let (Some(d), Some(t)) = (layout.disk(src), system.disk(tgt)) else {
            continue;
        };
        // This session's partition stage began on it (this gate let it
        // through then) and stopped or failed before its end: run again,
        // it wipes nothing the first one hadn't the leave to (audit exec-3).
        // The same disk: its mark names its size and kernel identity as
        // they are now, and, where it has no serial or WWID to tell it by,
        // it is as that stage leaves a disk, its table and nothing on it (a
        // blank one passes above), so another used disk that came up under
        // its kernel name isn't wiped without --erase (Batch 6 concern 2;
        // the table alone let an earlier restore's disk through: Batch 6
        // re-check, exec-3 X4), nor one carrying a copy of the table over
        // data the stage would have zeroed (open-findings-A entry 5).
        // This session's record of T: a disk with no serial or WWID is
        // named by it by kernel name and size alone, so it must also carry
        // the table the record says load wrote (`partition_done`): another
        // disk of that size that came up under the name, with this
        // layout's identifiers but not its table, isn't wiped without
        // --erase (open-findings-A entry 5; regression fixes, residual 5).
        // A source disk with no table: the disk must hold nothing but what
        // load puts there (`as_load_left_tableless`; review-today P-8).
        let known = has_kernel_identity(sys, t);
        // DECISION(erase-non-blank-target): a target that isn't blank must be named with --erase,
        // the source's own disk too. Alternative: no flag for a disk that carries the backup's own
        // identifiers. User, 2026-11-24.
        if t.blank()
            || is_erased(opts, t, sys)
            || (load_wrote(layout, d, t, sys) && (known || still_as_recorded(layout, d, t, sys)))
            || (super::status::partition_unfinished_on(layout, src, t, sys)
                && (known || as_partition_left_it(layout, d, t, sys)))
        {
            continue;
        }
        let refused = m.problems.iter().any(|p| {
            p.str_field("target") == Some(tgt.as_str())
                && matches!(
                    p.code,
                    ProblemCode::NotBlank
                        | ProblemCode::Held
                        | ProblemCode::InUse
                        | ProblemCode::UseUnknown
                )
        });
        if refused {
            continue;
        }
        let same = same_identity(d, &t.b);
        let is_ours = t.is_ours(d, &ours);
        let what = if is_ours {
            "it carries this layout's own identifiers (an earlier restore's, or the source's own disk as found), and this session has no record that load wrote it"
        } else {
            "it isn't blank, and this session has no record that load wrote it"
        };
        let path = t.path();
        let text = match &t.unread {
            Some(why) if t.nothing_found() => format!(
                "{src} -> {path}: {why}, so what is on it isn't known, and it may be failing; give --erase {path} to wipe it all the same, or use another disk"
            ),
            _ => format!("{src} -> {path}: {what}; give --erase {path} to wipe it"),
        };
        out.push(
            Problem::new(ProblemCode::EraseRequired, text)
                .with("disk", src)
                .with("target", tgt)
                .with("ours", is_ours)
                .with("same_identity", same),
        );
    }
    out
}

/// The disks other than TGT this session's records put LAYOUT's disk D on,
/// each with the record that says so: a partition record of D (one in
/// `RUN_DIR/partitioned` whose layout and source lines are this layout's
/// and D's), and restore.started of this layout naming D's target.  Text
/// mode's erase gate keeps refusing a run that wipes nothing on a target
/// with no record when they name another disk: without --map, the mapping
/// takes the source's own disk (`same_identity`), so a resume would go on
/// over the old system in place (audit mut-1, residual 1).  A reboot
/// clears both, and then nothing is found.
pub fn recorded_elsewhere(
    layout: &Layout,
    d: &Disk,
    tgt: &str,
    sys: &Sys,
) -> Vec<(String, &'static str)> {
    let head = format!(
        "layout {} {}",
        layout.hostname(),
        layout.str_at(&["generated"]).unwrap_or("-")
    );
    let source = format!("source {}", d.name);
    let mut out: Vec<(String, &'static str)> = Vec::new();
    for name in sys.list(&format!("{RUN_DIR}/partitioned")) {
        if name == tgt {
            continue;
        }
        let Some(r) = sys.read(&table_record(&name)) else {
            continue;
        };
        let mut lines = r.lines();
        if lines.next() == Some(head.as_str()) && lines.next() == Some(source.as_str()) {
            out.push((name, "its partition record"));
        }
    }
    if let Some(r) = sys.read(&super::status::restore_started_marker()) {
        let mut lines = r.lines();
        if lines.next() == Some(head.as_str()) {
            for l in lines {
                let mut w = l.split_whitespace();
                if let (Some("target"), Some(s), Some(t)) = (w.next(), w.next(), w.next()) {
                    if s == d.name && t != tgt {
                        out.push((t.to_string(), "restore.started"));
                    }
                }
            }
        }
    }
    out
}

/// The erase gate's refusal P (`erase_required`) of SRC's target T,
/// reworded for when this session's records put SRC on other disks
/// (`recorded_elsewhere`, ELSEWHERE): which disks, and what to pass
/// (BY_MAP: --map named T).  Its fields stay, with `recorded_on` (those disks) added.
pub fn elsewhere_problem(
    mut p: Problem,
    src: &str,
    t: &TargetDisk,
    elsewhere: &[(String, &'static str)],
    system: &System,
    by_map: bool,
) -> Problem {
    let path_of = |n: &str| system.disk(n).map_or_else(|| format!("/dev/{n}"), TargetDisk::path);
    let mut disks: Vec<&str> = Vec::new();
    for (n, _) in elsewhere {
        if !disks.contains(&n.as_str()) {
            disks.push(n);
        }
    }
    let named = disks
        .iter()
        .map(|n| {
            let what: Vec<&str> = elsewhere
                .iter()
                .filter(|(m, _)| m == n)
                .map(|(_, w)| *w)
                .collect();
            format!("{} ({})", path_of(n), what.join(", "))
        })
        .collect::<Vec<_>>()
        .join(" and ");
    let first = disks.first().copied().unwrap_or_default();
    let here = t.path();
    let why = if by_map {
        ""
    } else {
        " (with no --map, it is the disk with the dump's identity: the source's own)"
    };
    p.text = format!(
        "{src} -> {here}: this session's records put {src} on {named}, not on {here}, which isn't blank and has no record that load wrote it{why}; give --map {src}={first} to go on with the restore there, or, to restore onto {here} instead, give --erase {here} (the partition stage then wipes it)"
    );
    p.with(
        "recorded_on",
        disks.iter().map(|n| (*n).to_string()).collect::<Vec<_>>(),
    )
}

/// The attached disks, other than this run's targets (M) and the
/// bystanders, that carry LAYOUT's disk D's own identifiers (its table's
/// identifier, or only the layout's filesystem and container UUIDs, one of
/// them D's: `TargetDisk::is_ours`, narrowed to D) and are known to be
/// other disks than D's own (`other_disk`: their WWID or serial differs
/// from the dump's; a second path to the same disk is not one).  The
/// partition and format stages give a restore's disk the source's
/// identifiers, so such a disk is an earlier restore's from this dump.
/// Text mode's erase gate keeps refusing a run that wipes nothing, with no
/// --map for D, on D's own disk with no record when one is found: a resume
/// after a reboot (which clears the records `recorded_elsewhere` reads) of
/// a restore onto that disk would otherwise go on over the old system in
/// place (audit resume-no-map-in-place, the cross-reboot half of mut-1's
/// residual 1).  An in-place resume on the own disks with no such disk
/// attached finds none, and goes on as before.
pub fn carried_elsewhere(
    layout: &Layout,
    d: &Disk,
    opts: &Options,
    system: &System,
    m: &Mapping,
) -> Vec<String> {
    let ours = layout_uuids(layout);
    let mut own: Vec<String> = Vec::new();
    for c in std::iter::once(&d.content).chain(d.parts.iter().map(|p| &p.content)) {
        if let Some(u) = c.get("uuid").and_then(crate::json::Value::as_str) {
            own.push(u.to_ascii_lowercase());
        }
    }
    let want = d
        .table
        .as_ref()
        .and_then(|t| t.id.as_ref())
        .filter(|id| id.as_str() != "0x00000000");
    system
        .disks
        .iter()
        .filter(|c| !m.pairs.iter().any(|(_, t)| *t == c.b.name))
        .filter(|c| opts.bystander(&c.b.name).is_none())
        .filter(|c| other_disk(d, &c.b))
        .filter(|c| {
            let table = match (&c.table, want) {
                (Some(t), Some(id)) => table_id(t).eq_ignore_ascii_case(id),
                _ => false,
            };
            table || (c.is_ours(d, &ours) && c.uuids.iter().any(|u| own.contains(u)))
        })
        .map(|c| c.b.name.clone())
        .collect()
}

/// The erase gate's refusal P (`erase_required`) of SRC's target T, the
/// source's own disk (no --map named SRC), reworded for when other attached
/// disks carry SRC's identifiers (`carried_elsewhere`, OTHERS): an earlier
/// restore's disks, which a resume after a reboot may mean.  Its fields
/// stay, with `carried_on` (those disks) added.
pub fn carried_problem(
    mut p: Problem,
    src: &str,
    t: &TargetDisk,
    others: &[String],
    system: &System,
) -> Problem {
    let path_of = |n: &str| system.disk(n).map_or_else(|| format!("/dev/{n}"), TargetDisk::describe);
    let named = others
        .iter()
        .map(|n| path_of(n))
        .collect::<Vec<_>>()
        .join(" and ");
    let first = others.first().map(String::as_str).unwrap_or_default();
    let here = t.path();
    let tn = &t.b.name;
    let (carry, that) = if others.len() > 1 {
        ("carry", "those disks")
    } else {
        ("carries", "that disk")
    };
    p.text = format!(
        "{src} -> {here}: with no --map, {src} goes to the disk with the dump's identity, the source's own, which isn't blank and has no record that load wrote it (a reboot clears the records); but {named} {carry} {src}'s identifiers too (an earlier restore's from this dump), so this run may be the resume of a restore onto {that}, and would go on over the old system in place; give --map {src}={first} to go on with the restore there, or --map {src}={tn} if the restore is meant for the source's own disk in place (or --erase {here} to wipe it and restore it anew)"
    );
    p.with("carried_on", others.to_vec())
}

/// Why a target with no record of this session can't be opened and taken
/// as load's own by the open stage (J14): `resumable`'s refusal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NotResumable {
    /// Its partition table isn't the layout's (as fit made it).
    Table,
    /// It is the source machine's own disk (`same_identity`): the old
    /// system's and load's work there can't be told apart.
    SameIdentity,
    /// It can't be told from the source machine's own disk (`other_disk`):
    /// the dump or the target has no WWID and no serial to compare.
    UnknownIdentity,
    /// It doesn't carry the layout's identifiers (`TargetDisk::is_ours`).
    NotOurs,
}

impl NotResumable {
    pub fn word(self) -> &'static str {
        match self {
            Self::Table => "table",
            Self::SameIdentity => "same_identity",
            Self::UnknownIdentity => "unknown_identity",
            Self::NotOurs => "not_ours",
        }
    }

    /// The sentence status and the open gate give, after the target's path.
    pub fn text(self) -> &'static str {
        match self {
            Self::Table => "its partition table isn't this layout's, so it holds no earlier restore to open",
            Self::SameIdentity => "it is the source machine's own disk (its serial or WWID is the dump's), so an earlier restore there can't be told from the old system",
            Self::UnknownIdentity => "it can't be told from the source machine's own disk (the dump or the disk has no serial or WWID to compare), so an earlier restore there can't be told from the old system",
            Self::NotOurs => "it doesn't carry this layout's identifiers, so it holds no earlier restore to open",
        }
    }
}

/// Whether D's target T, with no record of this session (a reboot forgot
/// it), holds an earlier session's restore the open stage may open and
/// take as load's own (holt-json.md, J14): the layout's table on it (as
/// fit made it), the layout's identifiers (`TargetDisk::is_ours`), and
/// known to be another disk than the source machine's own (`other_disk`:
/// not `same_identity`, and not unknown), whose old system and load's
/// work can't be told apart.  A disk cloned from the source by another
/// tool passes too: it is the restore's own kind of copy.
pub fn resumable(layout: &Layout, d: &Disk, t: &TargetDisk) -> Result<(), NotResumable> {
    if !partition_done(d, t) {
        return Err(NotResumable::Table);
    }
    if same_identity(d, &t.b) {
        return Err(NotResumable::SameIdentity);
    }
    if !other_disk(d, &t.b) {
        return Err(NotResumable::UnknownIdentity);
    }
    if !t.is_ours(d, &layout_uuids(layout)) {
        return Err(NotResumable::NotOurs);
    }
    Ok(())
}

/// The open stage's gate (J14; under --json, in place of `erase_gate`):
/// every target has this session's partition record, or is `resumable`.
/// --erase plays no part: open wipes nothing.
pub fn open_gate(layout: &Layout, system: &System, sys: &Sys, m: &Mapping) -> Vec<Problem> {
    let mut out = Vec::new();
    for (src, tgt) in &m.pairs {
        let (Some(d), Some(t)) = (layout.disk(src), system.disk(tgt)) else {
            continue;
        };
        if load_wrote(layout, d, t, sys) {
            continue;
        }
        if let Err(why) = resumable(layout, d, t) {
            out.push(
                Problem::new(
                    ProblemCode::OpenRefused,
                    format!(
                        "{src} -> {}: {}, and this session has no record that load wrote it; open opens only an earlier restore's disks: start again (--only partition with --erase {})",
                        t.path(),
                        why.text(),
                        t.path()
                    ),
                )
                .with("disk", src)
                .with("target", tgt)
                .with("why", why.word()),
            );
        }
    }
    out
}

fn names(layout: &Layout) -> String {
    layout
        .disks
        .iter()
        .map(|d| d.name.as_str())
        .collect::<Vec<_>>()
        .join(", ")
}

/// Every identifier the layout gives a filesystem, container or member.
pub fn layout_uuids(layout: &Layout) -> LayoutUuids {
    let mut disks = Vec::new();
    let mut add = |c: &crate::json::Value| {
        if let Some(u) = c.get("uuid").and_then(crate::json::Value::as_str) {
            disks.push(u.to_ascii_lowercase());
        }
    };
    for d in &layout.disks {
        add(&d.content);
        for p in &d.parts {
            add(&p.content);
        }
    }
    let uuid = |c: &crate::json::Value| {
        c.get("uuid")
            .and_then(crate::json::Value::as_str)
            .map(str::to_ascii_lowercase)
    };
    let mut arrays = Vec::new();
    for a in layout.arr(&["storage", "md_arrays"]) {
        let name = a.get("name").and_then(crate::json::Value::as_str);
        let Some(inside) = a.get("content").and_then(uuid) else {
            continue;
        };
        for m in layout.slaves(name.unwrap_or_default()) {
            if let Some(member) = layout.content(&m).and_then(uuid) {
                arrays.push((member, inside.clone()));
            }
        }
    }
    LayoutUuids {
        disks,
        arrays,
        sfdisk: crate::other::Family::of_layout(&layout.v).is_none(),
    }
}

/// `layout_uuids`'.
pub struct LayoutUuids {
    /// Those on its disks and their partitions.
    disks: Vec<String>,
    /// An md array's, as its members have it, and what is in the array: a
    /// member whose superblock is at its end (metadata 1.0 and 0.90) begins
    /// with the array's data, so the filesystem in the array shows on it.
    arrays: Vec<(String, String)>,
    /// Its tables are sfdisk's to write, so --fit-largest can change them.
    sfdisk: bool,
}

impl LayoutUuids {
    pub fn contains(&self, u: &str) -> bool {
        self.disks.iter().any(|x| x == u)
    }

    /// Whether U is in an array of the layout's that T is a member of.
    fn in_array(&self, u: &str, t: &TargetDisk) -> bool {
        self.arrays
            .iter()
            .any(|(member, inside)| inside == u && t.uuids.contains(member))
    }
}

/// Whether T counts as an earlier stage's of this layout by load's own
/// records on FAM (None: Linux), not by the layout's identifiers: on Haiku
/// only, where a table carries none (its MBRs' disk signature is 0, which
/// `TargetDisk::is_ours` takes for no identity), so after the restart
/// Haiku needs between partition and format (RT14) Go on's stages were
/// refused as "not blank" without --erase.  Haiku's scan gives a disk no
/// serial or WWID, so a partition record names T by its node and size
/// alone, and the source's own disk (or a clone of it) carries exactly
/// the layout's table: a restart that brought another disk of that size
/// up under T's node would make it pass for T.  So the record must say
/// load wrote D's table on T, T must carry that table (`partition_done`),
/// and T must still be the disk the partition stage left: the latest
/// partition stage's restart mark (`status::restart_marker`, this layout's,
/// D on T) gives what its partitions began with at the stage's end, and
/// they begin with that now (`partition_heads`).  Once a format stage of
/// this layout onto T has begun (`status::format_began_marker`) what's
/// there is format's, and T is still that disk while format.began names
/// the boot BOOT by its identity (`crate::sys::boot_id`: no restart since,
/// so T's node can't name another disk; an older format.began, which named
/// its boot by the clock, never does), or while T begins with what
/// format.began says format made at its end.  After a restart that came
/// once format began, past format's end heads (a stop or failure part way,
/// or a later stage's writes) nothing on T tells it from another disk with
/// the layout's table: not ours, so refused without --erase as before.
/// Haiku's `RUN_DIR` is on the boot volume, so these last across boots; a
/// partition stage that runs writes the restart mark and the records anew
/// and removes format.began, so only the latest partition stage's speak.
/// Elsewhere false: refusals there are as before.
fn recorded_ours(
    fam: Option<crate::other::Family>,
    boot: Option<&crate::sys::BootId>,
    layout: &Layout,
    d: &Disk,
    t: &TargetDisk,
    sys: &Sys,
) -> bool {
    use super::status::{format_began_this_boot, format_made_heads, recorded_heads};
    if fam != Some(crate::other::Family::Haiku)
        || d.table.is_none()
        || !partition_done(d, t)
        || !load_wrote(layout, d, t, sys)
    {
        return false;
    }
    let (src, tgt) = (d.name.as_str(), t.b.name.as_str());
    if format_began_this_boot(layout, src, tgt, sys, boot) {
        return true;
    }
    let want: Vec<String> = [
        recorded_heads(layout, src, tgt, sys),
        format_made_heads(layout, src, tgt, sys),
    ]
    .into_iter()
    .flatten()
    .collect();
    if want.is_empty() {
        return false;
    }
    sys.read(&table_record(tgt))
        .and_then(|r| partition_heads(&r, tgt, d.sector_size, sys))
        .is_some_and(|h| want.contains(&h))
}

/// How much of each partition `partition_heads` reads: a BFS's superblock
/// and the first of its log and bitmap, a FAT's boot sector and tables.
const HEAD_BYTES: u64 = 64 << 10;

/// What target TGT's partitions begin with (Haiku, RT14): the SHA-256 of
/// the first `HEAD_BYTES` of each partition its partition record RECORD
/// names (`partition N START SECTORS`, in sectors of SS bytes), read from
/// its raw node (`haiku::dir_of`), each after its number.  Haiku's
/// partition stage writes the table and nothing in the partitions, so
/// until format runs these are what they were at the stage's end; another
/// disk of the size under TGT's node gives other bytes unless it is a
/// copy of this one.  None when it can't be read whole.
pub(crate) fn partition_heads(record: &str, tgt: &str, ss: u64, sys: &Sys) -> Option<String> {
    use crate::bytes::ByteSource;
    let dev = sys.open_dev(&format!("{}/raw", crate::other::haiku::dir_of(tgt)))?;
    let ss = ss.max(1);
    let mut all = Vec::new();
    for l in record.lines() {
        let mut w = l.split_whitespace();
        let (Some("partition"), Some(n), Some(start), Some(sectors)) =
            (w.next(), w.next(), w.next(), w.next())
        else {
            continue;
        };
        let (start, sectors): (u64, u64) = (start.parse().ok()?, sectors.parse().ok()?);
        let from = start.checked_mul(ss)?;
        let len = sectors.checked_mul(ss)?.min(HEAD_BYTES);
        let b = dev.read_exact_at(from, usize::try_from(len).ok()?)?;
        all.extend(format!("partition {n}\n").bytes());
        all.extend(b);
    }
    Some(crate::bytes::sha256_hex(&all))
}

/// What `check_target` says of a target that this session's restore wrote and
/// that shows no identifier of the layout's: status asks `asmade` then.
pub(crate) const UNTOLD: &str = "what is on it now isn't told for the restore's own";

/// OWN: load's own is on T (`loads_own`), from an earlier stage of this
/// layout: a mount under --target, or one of the layout's pools imported
/// there.  Neither need be in `in_use` (load's own mounts aren't, and a
/// pool takes no holders), and wipefs can't have the disk while it's there.
/// RECORDED: T is this layout's by this session's record (`recorded_ours`).
/// WROTE: this session's partition stage wrote T for SRC: --erase, which
/// would wipe the restore, is never the way on from what is there now.
/// UNKNOWN: T's `use_unknown`, unless load wrote T in this session.
/// CAN_FIT: --fit-largest takes this layout (fit.rs: a Linux one).
#[allow(clippy::too_many_arguments)]
fn check_target(
    src: &Disk,
    t: &TargetDisk,
    opts: &Options,
    ours: &LayoutUuids,
    own: bool,
    recorded: bool,
    wrote: bool,
    unknown: Option<&str>,
    can_fit: bool,
    m: &mut Mapping,
    sys: &Sys,
) {
    let who = format!("{} -> {}", src.name, t.path());
    // A problem about this pair: its source disk and target node.
    let about = |code: ProblemCode, text: String| {
        Problem::new(code, text)
            .with("disk", &src.name)
            .with("target", &t.b.name)
    };
    // Before anything below refuses the target and returns: what else the
    // plan says of its table (sizes::past_target), and the script it shows,
    // are those of a table that ends where this target does
    // (`Mapping::new_end`).
    let bigger = t.b.size_bytes > src.size_bytes && opts.fit_by(&src.name).is_none();
    if bigger {
        m.bigger.push(src.name.clone());
    }
    if t.boot_medium {
        m.problems.push(about(
            ProblemCode::BootDisk,
            format!(
                "{who}: {} is the disk this system booted from; never a target",
                t.path()
            ),
        ));
        return;
    }
    if t.holds_root {
        m.problems.push(about(
            ProblemCode::RunningRoot,
            format!(
                "{who}: {} holds the running system's /; never a target",
                t.path()
            ),
        ));
        return;
    }
    // With --fit-largest or --fit the sizes are the fit's business (fit.rs),
    // which says what it changes and refuses what it can't fit.
    if t.b.size_bytes < src.size_bytes && opts.fit_by(&src.name).is_none() {
        // (A few sectors less read "16 GiB < 16 GiB".)
        let human = [t.b.size_bytes, src.size_bytes].map(crate::report::human);
        let [here, there] = if human[0] == human[1] {
            [t.b.size_bytes, src.size_bytes].map(|b| format!("{b} bytes"))
        } else {
            human
        };
        // (fit.rs refuses another system's: its table isn't sfdisk's.)
        let fit = if can_fit {
            ", or --fit-largest PCT to fit the layout to it"
        } else {
            ""
        };
        m.problems.push(
            about(
                ProblemCode::TargetTooSmall,
                format!(
                    "{who}: the target is smaller ({here} < {there}); version 1 needs the same size or bigger{fit}"
                ),
            )
            .with("target_bytes", t.b.size_bytes)
            .with("source_bytes", src.size_bytes),
        );
    }
    if t.b.logical_block_size.max(512) != src.sector_size {
        m.problems.push(
            about(ProblemCode::SectorSize, format!("{who}: logical sector size {} here, {} on the source; version 1 needs them equal", t.b.logical_block_size, src.sector_size))
                .with("here", t.b.logical_block_size)
                .with("source", src.sector_size),
        );
    }
    if t.b.read_only == Some(true) {
        m.problems.push(about(
            ProblemCode::ReadOnly,
            format!("{who}: the target is read-only"),
        ));
    }
    // Busy or written on by an earlier stage of this same layout is fine:
    // that's what status and the later stages expect to find.
    let is_ours = t.is_ours(src, ours) || recorded;
    let erase = is_erased(opts, t, sys);
    if (!t.in_use.is_empty() || own) && is_ours && erase {
        // An earlier stage's, or the old system's on the source's own disk:
        // release_holders says which.  Load's own pool, imported after a
        // stop in assemble, holds nothing in sysfs: without OWN the plan
        // passed and wipefs failed, "busy" (audit exec-3's reguid stop,
        // open-findings-A 2).
        m.ours_busy.push(t.b.name.clone());
    }
    // Before anything --erase or the layout's own identifiers would allow:
    // the source's own disk carries those too.
    if let Some(why) = unknown.filter(|_| t.hard_use.is_empty() || is_ours) {
        m.problems.push(use_unknown_problem(&src.name, t, why));
        return;
    }
    if !t.in_use.is_empty() && !is_ours {
        if !t.hard_use.is_empty() {
            m.problems.push(
                about(
                    ProblemCode::InUse,
                    format!(
                        "{who}: the target is in use ({}); refused even with --erase",
                        t.in_use.join("; ")
                    ),
                )
                .with("uses", t.in_use.clone()),
            );
            return;
        }
        if !erase && wrote {
            m.problems.push(
                about(
                    ProblemCode::InUse,
                    format!(
                        "{who}: this session's restore wrote the target, and it is held now by something that isn't told for the restore's own ({}; on it: {}); nothing is done to it: if what holds it is the restore's, take that down by hand (umount, then `mdadm --stop`, `vgchange -an`, `cryptsetup close` or `zpool export`), else let go of it with the tool that made it, and run this again",
                        t.in_use.join("; "),
                        t.signatures.join("; ")
                    ),
                )
                .with("uses", t.in_use.clone()),
            );
            return;
        }
        if !erase {
            m.problems.push(
                about(ProblemCode::Held, format!("{who}: the target is held ({}); give --erase {} to let go of what holds it and wipe it", t.in_use.join("; "), t.path())).with("uses", t.in_use.clone()),
            );
            return;
        }
        // Held only: release.rs says whether it can be let go of, once every
        // target is known (a stack may span several).
        m.held.push(t.b.name.clone());
    }
    // (A disk that only couldn't be read is erase_gate's, which knows this
    // session's records: a later stage on the disk an earlier one wiped
    // goes on.)
    if !t.nothing_found() && !is_ours && !erase {
        let what = if t.signatures.is_empty() {
            "a partition table".to_string()
        } else {
            t.signatures.join("; ")
        };
        if wrote {
            m.problems.push(about(
                ProblemCode::Other,
                format!(
                    "{who}: this session's restore wrote the target, and {UNTOLD} ({what}): nothing is done to it; if something else wrote there since, the restore on it is damaged, and is to be made again from the start"
                ),
            ));
            return;
        }
        m.problems.push(
            about(
                ProblemCode::NotBlank,
                format!(
                    "{who}: the target isn't blank ({what}); give --erase {} to wipe it",
                    t.path()
                ),
            )
            .with("contents", t.signatures.clone()),
        );
    }
    if let Some(why) = &t.unread {
        m.notes.push(
            Note::new(
                NoteCode::TargetUnread,
                format!("{who}: {why}; the disk may be failing, and a restore onto it may stop or not last"),
            )
            .with("disk", &src.name)
            .with("target", &t.b.name),
        );
    }
    if bigger {
        m.notes.push(
            Note::new(
                NoteCode::TargetBigger,
                format!(
                    "{who}: the target is bigger; the extra {} stays unused",
                    crate::report::human(t.b.size_bytes - src.size_bytes)
                ),
            )
            .with("disk", &src.name)
            .with("target", &t.b.name)
            .with("bytes", t.b.size_bytes - src.size_bytes),
        );
    }
}

/// What every stage works from: the disks here, which source disk goes to
/// which, and the layout the commands are built from.
pub struct Prepared<'a> {
    pub system: System,
    pub mapping: Mapping,
    /// The dump, or (with --fit-largest) the rewrite of it the stages build
    /// from.  Worked out once here, so every stage sees the same numbers.
    pub layout: Cow<'a, Layout>,
    pub fit: Fit,
}

/// For a layout with a disk that is a FAT itself (`wholedisk::fat_layout`):
/// each such disk of SYSTEM as that layout has it, with no table and no
/// partition from sector 0, and what is on it its own.
fn fats_themselves(layout: &Layout, system: &mut System, sys: &Sys) {
    if !layout.disks.iter().any(|d| d.content.get("mbr").is_some()) {
        return;
    }
    for t in &mut system.disks {
        let Some(table) = &t.table else { continue };
        let is = |src| crate::wholedisk::is_fat(&src, table);
        if !t.parts.iter().all(|p| p.start_sectors == Some(0))
            || !sys.open_dev(&t.b.dev_path()).is_some_and(is)
        {
            continue;
        }
        t.table = None;
        t.parts.clear();
        t.signatures.clear();
        t.uuids.clear();
        // (What the scan couldn't read of it stays said.)
        signatures_of(
            sys,
            &t.b,
            &mut t.signatures,
            &mut t.uuids,
            &mut t.unread,
        );
    }
}

/// Scans the disks here, maps the source disks onto them and, with
/// --fit-largest, fits the layout to their sizes.
pub fn prepare<'a>(layout: &'a Layout, opts: &Options, sys: &Sys) -> Prepared<'a> {
    // --pools: the layout without the pools it leaves untouched, and their
    // disks; a --map of one of those, or a target holding one, refused.
    let only = (!opts.pools.is_empty()).then(|| layout.only_pools(&opts.pools));
    let all: &Layout = only.as_ref().map_or(layout, |o| &o.layout);
    // --leave-out-disk: the same for the disks it names.
    let left = (!opts.leave_out.is_empty()).then(|| all.leave_out_disks(&opts.leave_out));
    let src: &Layout = left.as_ref().map_or(all, |o| &o.layout);
    let mut o2 = opts.clone();
    if let Some(o) = &only {
        o2.maps.retain(|(s, _)| !o.disks.contains(s));
    }
    if let Some(o) = &left {
        o2.maps
            .retain(|(s, _)| !o.disks.iter().any(|d| d.name == *s));
    }
    let mut system = scan(sys, &o2, &layout_pools(src));
    fats_themselves(src, &mut system, sys);
    let mut mapping = map_disks(src, &o2, &system, sys);
    // NetBSD: a disk that isn't a target with a target partition's wedge name.
    let clashes = crate::other::load::wedge_clashes(src, &mapping.pairs, sys);
    mapping.problems.extend(clashes);
    // Haiku: a dump by an older bko-holt with misnumbered partitions; and /
    // on a logical one.
    mapping
        .problems
        .extend(crate::other::haiku::layout_problems(src));
    // A filesystem bigger than its device: the dump is inconsistent, and
    // nothing is planned to fit it (sizes.rs).  Checked on the source's
    // sizes, before --fit-largest changes them.
    mapping.problems.extend(super::sizes::problems(&src.v));
    if let Some(o) = &only {
        mapping.problems.extend(o.problems.iter().cloned());
        mapping.notes.extend(o.notes.iter().cloned());
        mapping
            .problems
            .extend(left_out_pool_problems(opts, o, &mapping, &system));
    }
    if let Some(o) = &left {
        mapping.problems.extend(o.problems.iter().cloned());
        mapping.notes.extend(o.notes.iter().cloned());
        let p = left_out_disk_problems(opts, o, &mapping, &system, sys);
        mapping.problems.extend(p);
    }
    let mut fit = Fit::default();
    // --fit SRC=...: SRC is a disk of the layout as it is restored.
    for (d, by) in &opts.fits {
        if src.disk(d).is_none() {
            mapping.problems.push(
                Problem::new(
                    ProblemCode::FitRefused,
                    format!("{}: the layout has no disk {d} to fit", by.flag(d)),
                )
                .with("disk", d)
                .with("reason", "other"),
            );
        } else if !mapping.pairs.iter().any(|(s, _)| s == d) {
            // A disk of the layout with no target here (left out, or none
            // found): nothing is fitted for it, and the plan says so.
            mapping.notes.push(
                Note::new(
                    NoteCode::FitChange,
                    format!("{}: {d} has no target disk here, so nothing is fitted for it", by.flag(d)),
                )
                .with("disk", d),
            );
        }
    }
    if opts.fitting() {
        let targets: Vec<(fit::Target, fit::By)> = mapping
            .pairs
            .iter()
            .filter_map(|(src, t)| {
                let by = opts.fit_by(src)?;
                system.disk(t).map(|t| {
                    (
                        fit::Target {
                            disk: src.clone(),
                            path: t.path(),
                            size_bytes: t.b.size_bytes,
                        },
                        by,
                    )
                })
            })
            .collect();
        fit = fit::fit_each(&src.v, &targets);
        for p in &mut fit.problems.0 {
            if p.code == ProblemCode::DataWontFit && p.str_field("fstype").is_some() {
                p.text.insert_str(0, super::space::nothing_written(opts));
            }
        }
        mapping.fitted_vgs = fit.vgs(&src.v);
        mapping.problems.extend(fit.problems.iter().cloned());
        mapping.notes.extend(fit.notes.iter().cloned());
        for d in &fit.new_end {
            if !mapping.bigger.contains(d) {
                mapping.bigger.push(d.clone());
            }
        }
    }
    let mut out: Cow<'a, Layout> = if only.is_some() || left.is_some() {
        Cow::Owned(src.clone())
    } else {
        Cow::Borrowed(layout)
    };
    if let Some(v) = fit.v.clone() {
        match Layout::from_json(v) {
            Ok(l) => out = Cow::Owned(l),
            Err(e) => mapping.problems.push(format!(
                "{}: the layout it fits isn't one load can read back: {e}",
                opts.fit_flags()
            )),
        }
    }
    // Only where this run writes the tables: --only mount|format|restore|
    // boot, or a resume, over the source's own disks in place writes none,
    // and a partition Linux keeps past the disk's end there (an MBR disk
    // cloned onto a slightly smaller one) is mounted as it is.
    if partition_runs(&out, &o2, &system, sys, &mapping) {
        let targets: Vec<(String, String, u64, Option<u64>)> = mapping
            .pairs
            .iter()
            .filter_map(|(s, t)| {
                let t = system.disk(t)?;
                let own = out.disk(s).map_or(0, |d| d.size_bytes);
                Some((s.clone(), t.path(), t.b.size_bytes, mapping.new_end(s, own)))
            })
            .collect();
        mapping
            .problems
            .extend(super::sizes::past_target(&out, &targets));
    }
    for p in fitted_already(src, &out, &system, &o2, &mapping, sys) {
        mapping.problems.push(p);
    }
    let again = wiped_again(&out, &o2, &system, sys, &mapping);
    mapping.problems.extend(again);
    release_holders(&out, &o2, &system, sys, &mut mapping);
    mapping.records = records(&out, &system, &mapping, sys, &fit);
    let whole = Options {
        only: o2.only.filter(|s| *s != Stage::Status),
        ..o2.clone()
    };
    mapping.partition_runs = partition_runs(&out, &whole, &system, sys, &mapping);
    let kept = kept_table_problems(&out, &o2, &system, sys, &mapping);
    mapping.problems.extend(kept);
    mapping.windows_found = windows_found(&out, &o2, &system, sys, &mapping);
    Prepared {
        system,
        mapping,
        layout: out,
        fit,
    }
}

/// The targets `load_wiped` let through with their use unknown, where this
/// run's partition stage wipes them once more (another --fit, --only
/// partition): what load mounted or imported from them since may be in use.
/// LAYOUT is the fitted one.  A target refused already isn't refused twice.
fn wiped_again(
    layout: &Layout,
    opts: &Options,
    system: &System,
    sys: &Sys,
    m: &Mapping,
) -> Vec<Problem> {
    if !partition_runs(layout, opts, system, sys, m) {
        return Vec::new();
    }
    let refused = |t: &str| m.problems.iter().any(|p| p.str_field("target") == Some(t));
    m.pairs
        .iter()
        .filter(|(_, t)| !refused(t))
        .filter_map(|(src, t)| {
            let t = system.disk(t)?;
            Some(use_unknown_problem(src, t, t.use_unknown.as_deref()?))
        })
        .collect()
}

/// `Mapping::windows_found`: the layout's NTFS and exFAT partitions (and
/// table-less disks) whose target node holds the same filesystem type now,
/// when this run's partition stage doesn't run (it zeroes every partition's
/// start).  The source's own disks in place, an `--only mount` or a
/// `--through` resume over them: the mount stage mounts what is there, as it
/// always did, rather than leave it out.  On a target the partition stage
/// writes, or one with nothing there (a blank target, the format stage's
/// empty partition), none.
fn windows_found(
    layout: &Layout,
    opts: &Options,
    system: &System,
    sys: &Sys,
    m: &Mapping,
) -> Vec<String> {
    let windows = |name: &str| {
        layout
            .content(name)
            .and_then(|c| c.get("type"))
            .and_then(crate::json::Value::as_str)
            .filter(|t| matches!(*t, "ntfs" | "exfat"))
            .map(str::to_string)
    };
    let any = m.pairs.iter().any(|(s, _)| {
        layout.disk(s).is_some_and(|d| {
            windows(&d.name).is_some() || d.parts.iter().any(|p| windows(&p.name).is_some())
        })
    });
    if !any || partition_runs(layout, opts, system, sys, m) {
        return Vec::new();
    }
    let fam = crate::other::Family::of_layout(&layout.v);
    let illumos = fam == Some(crate::other::Family::Illumos);
    let mut out = Vec::new();
    for (src, tgt) in &m.pairs {
        let Some(d) = layout.disk(src) else { continue };
        let mut nodes = Vec::new();
        if d.table.is_none() {
            let node = if illumos {
                format!("/dev/dsk/{tgt}")
            } else {
                format!("/dev/{tgt}")
            };
            nodes.push((d.name.clone(), node));
        }
        for p in &d.parts {
            let node = super::commands::part_node(layout, d, tgt, p.number);
            nodes.push((p.name.clone(), node));
        }
        for (name, node) in nodes {
            let Some(want) = windows(&name) else { continue };
            if super::status::kind_at(sys, fam, &node).as_deref() == Some(want.as_str()) {
                out.push(name);
            }
        }
    }
    out
}

/// --pools' refusals: a --map of a disk of a pool it leaves untouched, and
/// a target disk here that holds one of those pools (its vdev's label has
/// the pool's GUID): load would write over a pool it was told to leave.
pub fn left_out_pool_problems(
    opts: &Options,
    only: &crate::load::layout::OnlyPools,
    m: &Mapping,
    system: &System,
) -> Vec<Problem> {
    let mut out = Vec::new();
    for (src, dst) in &opts.maps {
        if only.disks.contains(src) {
            // Which of the left-out pools isn't known here: null.
            out.push(Problem::new(ProblemCode::PoolLeftOut, format!("--map {src}={dst}: {src} holds a pool --pools leaves untouched, so it has no target")).with("disk", src).with("pool", crate::json::Value::Null));
        }
    }
    for (src, tgt) in &m.pairs {
        let Some(t) = system.disk(tgt) else { continue };
        for (pool, guid) in &only.guids {
            if t.uuids.iter().any(|u| u == guid) {
                out.push(
                    Problem::new(ProblemCode::PoolLeftOut, format!("{src} -> {}: the target holds pool {pool}, which --pools leaves untouched; refused", t.path()))
                        .with("disk", src)
                        .with("target", tgt)
                        .with("pool", pool),
                );
            }
        }
    }
    out
}

/// --leave-out-disk's refusals: a --map of a disk left out, and a target
/// here that is one: its WWID or serial, its partition table's identifier,
/// a filesystem of it, or a spare or cache device of a ZFS pool, whose label has
/// a GUID of its own alone (none of them the layout's remaining disks' too).
pub fn left_out_disk_problems(
    opts: &Options,
    left: &crate::load::layout::LeftOut,
    m: &Mapping,
    system: &System,
    sys: &Sys,
) -> Vec<Problem> {
    let mut out = Vec::new();
    for (src, dst) in &opts.maps {
        if left.disks.iter().any(|d| d.name == *src) {
            out.push(
                Problem::new(
                    ProblemCode::Other,
                    format!(
                        "--map {src}={dst}: --leave-out-disk leaves {src} out, so it has no target"
                    ),
                )
                .with("disk", src),
            );
        }
    }
    let uuids = |d: &Disk| -> Vec<String> {
        std::iter::once(&d.content)
            .chain(d.parts.iter().map(|p| &p.content))
            .filter_map(|c| c.get("uuid").and_then(crate::json::Value::as_str))
            .map(str::to_ascii_lowercase)
            .collect()
    };
    let id = |d: &Disk| {
        d.table
            .as_ref()
            .and_then(|t| t.id.as_ref())
            .map(|i| i.to_ascii_lowercase())
            .filter(|i| i != "0x00000000")
    };
    let spares = |d: &Disk| -> Vec<String> {
        std::iter::once(&d.content)
            .chain(d.parts.iter().map(|p| &p.content))
            .filter(|c| c.get_str("type") == Some("zfs_member") && c.get_str("uuid").is_none())
            .filter_map(|c| c.get_str("vdev_guid"))
            .map(str::to_string)
            .collect()
    };
    let kept_spares: Vec<String> = left.layout.disks.iter().flat_map(spares).collect();
    let has_vdev = |t: &TargetDisk, guids: &[String]| {
        let found = std::iter::once(&t.b)
            .chain(&t.parts)
            .filter_map(|b| read_dev(sys, b, |src| crate::probe::probe_all(src)).0);
        found.flatten().filter(|c| c.kind == "zfs_member").any(|c| {
            let mut has = c.details.0.iter().filter(|(k, _)| k == "vdev_guid");
            has.any(|(_, g)| g.as_str().is_some_and(|g| guids.iter().any(|x| x == g)))
        })
    };
    let kept = layout_uuids(&left.layout);
    let kept_ids: Vec<String> = left.layout.disks.iter().filter_map(id).collect();
    for (src, tgt) in &m.pairs {
        let Some(t) = system.disk(tgt) else { continue };
        for d in &left.disks {
            let same = same_identity(d, &t.b)
                && !left
                    .layout
                    .disk(src)
                    .is_some_and(|k| same_identity(k, &t.b));
            let table = id(d).is_some_and(|i| {
                !kept_ids.contains(&i)
                    && t.table
                        .as_ref()
                        .is_some_and(|x| table_id(x).eq_ignore_ascii_case(&i))
            });
            let fs = uuids(d)
                .iter()
                .any(|u| !kept.contains(u) && t.uuids.contains(u));
            let mut spare = spares(d);
            spare.retain(|g| !kept_spares.contains(g));
            if same || table || fs || (!spare.is_empty() && has_vdev(t, &spare)) {
                out.push(
                    Problem::new(
                        ProblemCode::Other,
                        format!(
                            "{src} -> {}: the target is {}, which --leave-out-disk leaves untouched; refused",
                            t.path(),
                            d.name
                        ),
                    )
                    .with("disk", src)
                    .with("target", tgt),
                );
            }
        }
    }
    out
}

/// A table an earlier stage wrote with another --fit-largest or --fit:
/// without the same one again, every later stage would read the disk as the
/// source's and write over what's on it.  `planned` is the layout this run
/// would write, fitted or not; a target that already holds it has nothing
/// wrong with it.
fn fitted_already(
    src: &Layout,
    planned: &Layout,
    system: &System,
    opts: &Options,
    m: &Mapping,
    sys: &Sys,
) -> Vec<Problem> {
    let mut out = Vec::new();
    for (name, tgt) in &m.pairs {
        let (Some(d), Some(plan), Some(t)) = (src.disk(name), planned.disk(name), system.disk(tgt))
        else {
            continue;
        };
        // --erase wipes the table, which is what the message below asks for.
        if is_erased(opts, t, sys) {
            continue;
        }
        let (Some(want), Some(have)) = (
            d.table.as_ref().and_then(|x| x.id.as_ref()),
            t.table.as_ref(),
        ) else {
            continue;
        };
        if !table_id(have).eq_ignore_ascii_case(want) {
            continue;
        }
        // What this run plans is already there, by the same check status
        // makes of the partition stage: the stages go on from it.
        let ext = have.extents();
        let recorded = recorded_fit(src, d, t, sys);
        let lv_name = || {
            fit::fill_lv_at(&src.v, name).map_or_else(|| "the logical volume".to_string(), |l| l.full())
        };
        if plan.parts.iter().all(|q| {
            ext.iter()
                .any(|&(n, s, len)| n == q.number && s == q.start_lba && len == q.sectors)
        }) {
            // fill and fill-lv write the same table: this session's record
            // tells them apart (holt-json.md, "Fill that grows one LV
            // too"), else, after a reboot, the LV's size there.
            let run = opts.fit_by(name);
            let part = fit::largest(&src.v, name).map(|l| l.0).unwrap_or_default();
            let problem = |flag: &str, text: String| {
                Problem::new(ProblemCode::FittedOtherPct, text)
                    .with("disk", name)
                    .with("target", tgt)
                    .with("partition", &part)
                    .with("bytes", 0i64)
                    .with("flag", flag)
            };
            if let (Some(rec), Some(by)) = (&recorded, run) {
                let rec_lv = rec.ends_with("=fill-lv");
                if rec_lv != by.grows_lv() {
                    let what = if rec_lv {
                        format!("which also grew {}", lv_name())
                    } else {
                        format!("which left {} its size", lv_name())
                    };
                    out.push(problem(rec, format!(
                        "{name} -> {}: the table there is this layout's, fitted to the disk by {rec}, {what}; run the stages with the fit that wrote it ({rec}), or --erase {} to start again",
                        t.path(),
                        t.path()
                    )));
                }
            } else if recorded.is_none() {
                for c in lv_sizes(planned, system, opts, m, sys, &|_| None) {
                    if c.disk != *name || c.there.is_none_or(|b| b == c.plan_bytes) {
                        continue;
                    }
                    out.push(problem(&c.made_by, format!(
                        "{name} -> {}: the table there is this layout's, and {}; run the stages with the fit that wrote it ({}), or --erase {} to start again",
                        t.path(),
                        c.differs(),
                        c.made_by,
                        t.path()
                    )));
                }
            }
            continue;
        }
        let target = fit::Target {
            disk: name.clone(),
            path: t.path(),
            size_bytes: t.b.size_bytes,
        };
        let Some((n, by, flag)) = fit::wrote(&src.v, &target, &ext) else {
            continue;
        };
        let part = d
            .parts
            .iter()
            .find(|q| q.number == n)
            .map_or_else(|| format!("partition {n}"), |q| q.name.clone());
        // The flag: the one this session's record names, else the least
        // that writes this table, always one flag a client can pass back
        // (the `--fit` form, which fits this disk alone).  The text adds
        // that --fit-largest's PCT up to FIT_MAX writes the same on this
        // disk.
        let mut or = match flag {
            fit::By::Pct(p) if recorded.is_none() && p <= super::FIT_MAX => {
                format!(", or {} on this disk", fit::By::Largest(p).flag(name))
            }
            _ => String::new(),
        };
        let flag = recorded.unwrap_or_else(|| flag.flag(name));
        if flag.ends_with("=fill-lv") {
            or = format!(", which also grew {}", lv_name());
        }
        let text = format!(
            "{name} -> {}: the table there is this layout's, fitted to the disk ({part} is {} {} there); run the stages with the fit that wrote it ({flag}{or}), or --erase {} to start again",
            t.path(),
            crate::report::human(by.unsigned_abs() * d.sector_size),
            if by < 0 { "smaller" } else { "bigger" },
            t.path()
        );
        // bytes: how much the partition differs, below 0 smaller; flag:
        // the fit that writes it.
        out.push(
            Problem::new(ProblemCode::FittedOtherPct, text)
                .with("disk", name)
                .with("target", tgt)
                .with("partition", &part)
                .with("bytes", by * d.sector_size as i64)
                .with("flag", flag),
        );
    }
    out
}

/// The one logical volume `--fit SRC=fill-lv` grows on a target whose
/// table is the plan's, read after a reboot lost this session's record
/// (holt-json.md, "Fill that grows one LV too"): its size there by LVM's
/// metadata on the physical volume, nothing activated, against this plan's.
#[derive(Debug, Clone, PartialEq)]
pub struct LvSize {
    pub disk: String,
    pub target: String,
    /// `vg/root`.
    pub lv: String,
    pub plan_bytes: u64,
    /// None: unknown (the PV inside LUKS not open yet, or lvs gave
    /// nothing), never a match and never a mismatch.
    pub there: Option<u64>,
    /// The flag that writes the same table and this LV's other size:
    /// fill-lv where the run gives fill, fill where it gives fill-lv.
    pub made_by: String,
    /// Whether the physical volume is inside LUKS on the partition.
    pub luks: bool,
}

impl LvSize {
    /// Whether its size there is this plan's.
    pub fn matches(&self) -> bool {
        self.there == Some(self.plan_bytes)
    }

    /// A mismatch, as status's assemble row and the plan's
    /// `fitted_other_pct` say it.
    pub fn differs(&self) -> String {
        format!(
            "{} is {} there, this plan makes it {} ({} made it)",
            self.lv,
            crate::report::human(self.there.unwrap_or(0)),
            crate::report::human(self.plan_bytes),
            self.made_by
        )
    }

    /// The row's words where its size can't be read.
    pub fn unknown(&self) -> String {
        if self.luks {
            format!(
                "{}'s size there can't be read until open unlocks its LUKS (open checks it then)",
                self.lv
            )
        } else {
            format!("{}'s size there can't be read", self.lv)
        }
    }
}

/// The LV size `lvs` reads from the physical volume NODE's metadata, nothing
/// activated (LVM sees NODE only, and no devices file).
pub fn lv_size_on(sys: &Sys, node: &str, lv: &str) -> Option<u64> {
    let argv = super::commands::lvm_argv(
        "lvs",
        node,
        &["--noheadings", "--nosuffix", "--units", "b", "-o", "lv_size", lv],
    );
    sys.run(argv[0], &argv[1..])?.trim().parse().ok()
}

/// `LvSize` for each target M maps that the run fits with fill or fill-lv,
/// whose table is PLANNED's and which this session's record doesn't name
/// (it was lost to a reboot): only that one LV, and only then, so the usual
/// runs read nothing new.  NODE_OF gives the node of a source device
/// assemble opens (the dm device of LUKS on the partition), where it's
/// open; None leaves a PV inside LUKS unknown.
pub fn lv_sizes(
    planned: &Layout,
    system: &System,
    opts: &Options,
    m: &Mapping,
    sys: &Sys,
    node_of: &dyn Fn(&str) -> Option<String>,
) -> Vec<LvSize> {
    let mut out = Vec::new();
    for (src, tgt) in &m.pairs {
        let Some(by @ (fit::By::Fill | fit::By::FillLv)) = opts.fit_by(src) else {
            continue;
        };
        let (Some(d), Some(t)) = (planned.disk(src), system.disk(tgt)) else {
            continue;
        };
        if !partition_done(d, t) || recorded_fit(planned, d, t, sys).is_some() {
            continue;
        }
        let Some(at) = fit::fill_lv_at(&planned.v, src) else {
            continue;
        };
        let node = if at.luks {
            node_of(&at.pv_dev).filter(|n| sys.exists(n))
        } else {
            d.parts
                .iter()
                .find(|p| p.name == at.part)
                .map(|p| super::commands::part_node(planned, d, tgt, p.number))
        };
        let other = if by == fit::By::Fill {
            fit::By::FillLv
        } else {
            fit::By::Fill
        };
        out.push(LvSize {
            disk: src.clone(),
            target: tgt.clone(),
            lv: at.full(),
            plan_bytes: at.bytes,
            there: node.and_then(|n| lv_size_on(sys, &n, &at.full())),
            made_by: other.flag(src),
            luks: at.luks,
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::load::layout::{Layout, sample};
    use crate::sys::FakeRunner;
    use crate::testutil::Tree;

    fn layout() -> Layout {
        Layout::from_json(crate::json::parse(&sample::bios_mbr()).unwrap()).unwrap()
    }

    fn opts(a: &[&str]) -> Options {
        let mut v = vec!["l.json".to_string()];
        v.extend(a.iter().map(ToString::to_string));
        match super::super::parse_args(&v).unwrap() {
            super::super::Parsed::Run(o) => o,
            _ => unreachable!(),
        }
    }

    /// A rescue system: sda the stick (config partition), vdb blank and
    /// 16 GiB, vdc 8 GiB.
    fn tree() -> Tree {
        let t = Tree::new("load-target");
        t.disk("vdb", "253:16", &[], 512)
            .file("/sys/block/vdb/size", format!("{}\n", 33_554_432));
        t.disk("vdc", "253:32", &[], 512)
            .file("/sys/block/vdc/size", format!("{}\n", 16_777_216));
        t.disk("sda", "8:0", &[], 512)
            .file("/sys/block/sda/size", "30000000\n");
        t.partition("sda", "sda3", "8:3", 3, 2048, 65536, &[]);
        t.file(
            "/run/udev/data/b8:3",
            "E:ID_FS_TYPE=vfat\nE:ID_FS_LABEL=BACKOTTER\n",
        );
        t.file("/proc/self/mountinfo", "");
        t.file("/proc/swaps", "Filename\tType\tSize\tUsed\tPriority\n");
        t.symlink("/dev/disk/by-id/virtio-tgt", "../../vdb");
        t
    }

    fn sys(t: &Tree) -> Sys {
        Sys::new(t.root(), Box::new(FakeRunner::default()), false)
    }

    /// The sample layout's vda with an identity (serial and model), which
    /// vdb here has too.
    fn layout_with_identity(t: &Tree) -> Layout {
        t.file("/sys/block/vdb/device/serial", "SRC1\n")
            .file("/sys/block/vdb/device/model", "QEMU HARDDISK\n");
        let text = sample::bios_mbr().replacen(
            r#""model": null, "serial": null"#,
            r#""model": "QEMU HARDDISK", "serial": "SRC1""#,
            1,
        );
        Layout::from_json(crate::json::parse(&text).unwrap()).unwrap()
    }

    fn codes(m: &Mapping) -> Vec<ProblemCode> {
        m.problems.0.iter().map(|p| p.code).collect()
    }

    /// One path to an NVMe namespace, which the kernel hides under the disk
    /// it shows (nvme0c0n1 under nvme0n1), has the drive's serial and no
    /// /dev node: it is never a target, by identity or --map, and the drive
    /// left alone is left alone whole.
    #[test]
    fn a_hidden_nvme_path_is_never_a_target() {
        let t = tree();
        let l = Layout::from_json(
            crate::json::parse(&sample::bios_mbr().replacen(
                r#""model": null, "serial": null"#,
                r#""model": "QEMU HARDDISK", "serial": "SRC1""#,
                1,
            ))
            .unwrap(),
        )
        .unwrap();
        for (d, hidden) in [("nvme0c0n1", "1\n"), ("nvme0n1", "0\n")] {
            let b = format!("/sys/block/{d}");
            t.file(&format!("{b}/size"), "33554432\n")
                .file(&format!("{b}/hidden"), hidden)
                .file(&format!("{b}/device/serial"), "SRC1\n")
                .file(&format!("{b}/device/model"), "QEMU HARDDISK\n");
        }
        // The disk shown isn't blank.
        t.file("/sys/block/nvme0n1/dev", "259:1\n")
            .file("/run/udev/data/b259:1", "E:ID_FS_TYPE=ext4\n");
        let s = sys(&t);
        let mapped = |a: &[&str]| {
            let o = choose_disks(&s, &opts(a)).unwrap();
            map(&l, &o, &scan(&s, &o, &[]), &s)
        };
        let shown = [("vda".to_string(), "nvme0n1".to_string())];
        for a in [&[][..], &["--only-disk", "SRC1"], &["--only-disk", "nvme0n1"]] {
            let m = mapped(a);
            assert_eq!(m.pairs, shown, "{a:?}");
            assert_eq!(codes(&m), [ProblemCode::NotBlank], "{a:?}");
        }
        for a in [["--exclude-disk", "SRC1"], ["--exclude-disk", "nvme0n1"]] {
            let m = mapped(&a);
            assert!(m.pairs.is_empty(), "{a:?}: {:?}", m.pairs);
            assert_eq!(codes(&m), [ProblemCode::NotMapped], "{a:?}");
            assert!(!m.problems.0[0].text.contains("nvme0c0n1"), "{a:?}");
        }
        let m = mapped(&["--map", "vda=nvme0c0n1"]);
        assert_eq!(codes(&m), [ProblemCode::NoSuchDisk]);
        let e = choose_disks(&s, &opts(&["--exclude-disk", "nvme0c0n1"])).unwrap_err();
        assert!(e.contains("no whole disk here has that name"), "{e}");
    }

    /// A disk --exclude-disk names, or --only-disk doesn't, is never a
    /// target: not by identity (the source's own disk, left alone, gives
    /// no target), not by --map, never erased; the note lists them.
    #[test]
    fn bystanders_are_never_targets() {
        let t = tree();
        let l = layout_with_identity(&t);
        let s = sys(&t);
        let mapped = |a: &[&str]| {
            let o = opts(a);
            map(&l, &o, &scan(&s, &o, &[]), &s)
        };
        // By identity, as ever.
        assert_eq!(mapped(&[]).pairs, [("vda".to_string(), "vdb".to_string())]);
        // vdb left alone, by either flag: no target, and the problem says
        // why; the disks here it lists are the ones load may use.
        for (a, flag) in [
            (&["--exclude-disk", "vdb"][..], "--exclude-disk"),
            (&["--only-disk", "vdc"][..], "--only-disk"),
        ] {
            let m = mapped(a);
            assert!(m.pairs.is_empty(), "{a:?}");
            assert_eq!(codes(&m), [ProblemCode::NotMapped], "{a:?}");
            let text = &m.problems.0[0].text;
            assert!(
                text.ends_with(&format!("; its own disk, /dev/vdb, is left alone ({flag})")),
                "{text}"
            );
            assert!(!text.contains("disks here: /dev/vdb"), "{text}");
            let note = m
                .notes
                .0
                .iter()
                .find(|n| n.code == NoteCode::Bystanders)
                .unwrap();
            assert!(
                note.text.starts_with("left alone (--only-disk, --exclude-disk): ")
                    && note.text.contains("/dev/vdb (16 GiB, QEMU HARDDISK, serial SRC1)")
                    && note.text.contains("/dev/sda") == (flag == "--only-disk"),
                "{}",
                note.text
            );
        }
        // --map to a bystander, by name or link: its own problem.
        for a in [
            &["--exclude-disk", "vdb", "--map", "vda=/dev/disk/by-id/virtio-tgt"][..],
            &["--only-disk", "vdc", "--map", "vda=vdb"],
        ] {
            let m = mapped(a);
            assert!(m.pairs.is_empty(), "{a:?}");
            assert_eq!(codes(&m), [ProblemCode::TargetBystander], "{a:?}");
            assert!(m.problems.0[0].text.contains("is left alone"), "{:?}", m.problems);
        }
        // --erase of one: its own problem, not "isn't a target".
        let m = mapped(&["--exclude-disk", "vdb", "--map", "vda=vdc", "--erase", "/dev/vdb"]);
        assert_eq!(m.pairs, [("vda".to_string(), "vdc".to_string())]);
        assert!(codes(&m).contains(&ProblemCode::EraseBystander), "{:?}", m.problems);
        assert!(!codes(&m).contains(&ProblemCode::EraseNotTarget), "{:?}", m.problems);
        // --only-disk's disk is used, by identity or by --map.
        for a in [&["--only-disk", "vdb"][..], &["--only-disk", "vdb", "--map", "vda=vdb"]] {
            let m = mapped(a);
            assert_eq!(m.pairs, [("vda".to_string(), "vdb".to_string())], "{a:?}");
            assert!(m.problems.is_empty(), "{a:?}: {:?}", m.problems);
        }
        // A candidate left alone is refused as one.
        let o = opts(&["--exclude-disk", "vdb"]);
        let system = scan(&s, &o, &[]);
        let r = refusal(&l, &o, &system, &s, system.disk("vdb").unwrap());
        assert_eq!(r.map(|(c, _)| c), Some(crate::load::codes::RefusalCode::Bystander));
        assert_eq!(refusal(&l, &o, &system, &s, system.disk("vdc").unwrap()), None);
    }

    /// --only-disk and --exclude-disk name disks here by kernel name, path,
    /// link or serial; whatever names a partition, nothing, or a disk both
    /// lists name is refused.
    #[test]
    fn disk_choice_resolves_every_form() {
        let t = tree();
        layout_with_identity(&t);
        let s = sys(&t);
        let chosen = |a: &[&str]| choose_disks(&s, &opts(a));
        let o = chosen(&[
            "--exclude-disk",
            "/dev/disk/by-id/virtio-tgt",
            "--exclude-disk",
            "SRC1",
            "--only-disk",
            "/dev/vdc",
        ])
        .unwrap();
        assert_eq!(o.exclude_disks, ["vdb"]);
        assert_eq!(o.only_disks, ["vdc"]);
        assert_eq!(o.bystander("vdb"), Some("--exclude-disk"));
        assert_eq!(o.bystander("sda"), Some("--only-disk"));
        assert_eq!(o.bystander("vdc"), None);
        assert_eq!(
            chosen(&["--exclude-disk", "sda3"]).unwrap_err(),
            "--exclude-disk sda3: names partition sda3; give its disk, sda"
        );
        assert!(chosen(&["--only-disk", "vdz"]).unwrap_err().starts_with("--only-disk vdz: no whole disk here"));
        assert_eq!(
            chosen(&["--only-disk", "vdb", "--exclude-disk", "SRC1"]).unwrap_err(),
            "vdb is named by both --only-disk and --exclude-disk; give it to one of them"
        );
        // Neither flag: nothing to resolve, nothing scanned.
        assert_eq!(chosen(&[]).unwrap(), opts(&[]));
    }

    /// What load's commands can't be kept off: the node of an md array the
    /// layout makes, there already on a bystander (its own array, of the
    /// same name), and a Proxmox ESP's volume ID on one.
    #[test]
    fn what_a_bystander_would_be_touched_by() {
        let t = tree();
        let esp = crate::probe::fat::sample::fat32(8192, 0x1234_abcd, "EFI");
        t.partition("vdc", "vdc1", "253:33", 1, 2048, 8192, &[])
            .file("/dev/vdc1", &esp)
            .partition("vdc", "vdc2", "253:34", 2, 10240, 2048, &[])
            .file("/sys/block/vdc/vdc2/holders/md127", "")
            .disk("md127", "9:127", &[], 512)
            .file("/sys/block/md127/size", "2048\n")
            .file("/sys/block/md127/slaves/vdc2", "")
            .symlink("/dev/md/root", "../md127")
            // An inactive array (size 0, which the scan passes by), known
            // by its member in md/: its /dev/md/home is the layout's name.
            .partition("vdc", "vdc3", "253:35", 3, 12288, 2048, &[])
            .file("/sys/block/vdc/vdc3/holders/md126", "")
            .disk("md126", "9:126", &[], 512)
            .file("/sys/block/md126/md/dev-vdc3/state", "spare\n")
            .file("/sys/block/md126/md/array_state", "inactive\n")
            .symlink("/dev/md/home", "../md126");
        // Root: the ESP's volume ID is read off the partition.
        let s = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
        let made = [
            ("md0".to_string(), "/dev/md/root".to_string()),
            ("md1".to_string(), "/dev/md/home".to_string()),
        ];
        let on = |targets: &[&str]| Mapping {
            pairs: targets
                .iter()
                .map(|t| ("vda".to_string(), t.to_string()))
                .collect(),
            ..Mapping::default()
        };
        let probs = |a: &[&str], m: &Mapping| {
            let o = opts(a);
            bystander_problems(&layout(), &o, &scan(&s, &o, &[]), &s, m, &made, &[])
        };
        let p = probs(&["--exclude-disk", "vdc"], &on(&["vdb"]));
        assert_eq!(p.len(), 2, "{p:?}");
        assert!(p.iter().all(|x| x.code == ProblemCode::BystanderTouched));
        assert!(
            p[0].text.starts_with("/dev/md/root (md0 of the layout) is here already, as md127 on /dev/vdc, which is left alone (--exclude-disk)"),
            "{}",
            p[0].text
        );
        assert!(
            p[1].text.starts_with("/dev/md/home (md1 of the layout) is here already, as md126 on /dev/vdc, which is left alone (--exclude-disk)"),
            "{}",
            p[1].text
        );
        // The same of a disk that is no target, without either flag; and of
        // an array on a target and on such a disk.
        let texts = |p: &[Problem]| p.iter().map(|x| x.text.clone()).collect::<Vec<_>>();
        let no_target = texts(&p)
            .iter()
            .map(|x| x.replace("left alone (--exclude-disk)", "no target"))
            .collect::<Vec<_>>();
        let p = probs(&[], &on(&["vdb"]));
        assert_eq!(texts(&p), no_target);
        assert!(
            p[0].text.ends_with(
                "; close it (mdadm --stop /dev/md127) or disconnect that disk, then plan again"
            ),
            "{}",
            p[0].text
        );
        assert!(
            p[1].text.ends_with(
                "; close it (mdadm --stop /dev/md126) or disconnect that disk, then plan again"
            ),
            "{}",
            p[1].text
        );
        assert_eq!(
            (
                p[0].str_field("target"),
                p[0].str_field("flag"),
                p[0].str_field("dev")
            ),
            (Some("vdc"), None, Some("/dev/md/root"))
        );
        t.partition("vdb", "vdb9", "253:25", 9, 6144, 2048, &[])
            .file("/sys/block/vdb/vdb9/holders/md127", "")
            .file("/sys/block/md127/slaves/vdb9", "");
        assert_eq!(texts(&probs(&[], &on(&["vdb"]))), no_target);
        // On targets only, or with no target and neither flag: nothing.
        assert!(probs(&[], &on(&["vdb", "vdc"])).is_empty());
        assert!(probs(&["--exclude-disk", "sda"], &on(&["vdb", "vdc"])).is_empty());
        assert!(probs(&[], &on(&[])).is_empty());
        assert_eq!(probs(&["--exclude-disk", "vdc"], &on(&[])).len(), 2);
        // Proxmox's list of ESPs names the bystander's FAT volume ID.
        let o = opts(&["--exclude-disk", "vdc"]);
        let vid = scan(&s, &o, &[]).disk("vdc").unwrap().uuids.clone();
        assert!(!vid.is_empty(), "the ESP's volume ID wasn't read");
        let mut v = crate::json::parse(&sample::bios_mbr()).unwrap();
        if let crate::json::Value::Obj(o) = &mut v {
            for (k, x) in o.iter_mut() {
                if let ("boot", crate::json::Value::Obj(b)) = (k.as_str(), x) {
                    b.push((
                        "proxmox_boot".into(),
                        crate::json::parse(&format!(r#"{{"uuids": ["{}"]}}"#, vid[0].to_ascii_uppercase())).unwrap(),
                    ));
                }
            }
        }
        let px = Layout::from_json(v).unwrap();
        let p = bystander_problems(&px, &o, &scan(&s, &o, &[]), &s, &on(&["vdb"]), &[], &[]);
        assert_eq!(p.len(), 1, "{p:?}");
        assert!(p[0].text.starts_with("Proxmox: ESP "), "{}", p[0].text);
        assert!(p[0].text.contains("/dev/vdc (8 GiB"), "{}", p[0].text);
    }

    /// How to close what is in the way: another disk's LUKS container with
    /// a volume group in it, mounted and used as swap; the volumes of a
    /// group once, and not again where the group itself is refused; what
    /// the running system's / is on can't be closed.
    #[test]
    fn how_another_disks_nodes_are_closed() {
        let t = tree();
        t.partition("vdc", "vdc2", "253:34", 2, 10240, 2048, &[])
            .file("/sys/block/vdc/vdc2/holders/dm-0", "")
            .symlink("/dev/mapper/cryptroot", "../dm-0");
        for (n, name, uuid, on, node) in [
            (
                "dm-0",
                "cryptroot",
                "CRYPT-LUKS2-0123-cryptroot",
                "vdc2",
                None,
            ),
            (
                "dm-1",
                "vg0-root",
                "LVM-aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaabbbb",
                "dm-0",
                Some("/dev/vg0/root"),
            ),
            (
                "dm-2",
                "vg0-swap",
                "LVM-aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaacccc",
                "dm-0",
                Some("/dev/vg0/swap"),
            ),
        ] {
            let b = format!("/sys/block/{n}");
            t.disk(n, &n.replace("dm-", "252:"), &[], 512)
                .file(&format!("{b}/size"), "2048\n")
                .file(&format!("{b}/slaves/{on}"), "")
                .file(&format!("{b}/dm/name"), format!("{name}\n"))
                .file(&format!("{b}/dm/uuid"), format!("{uuid}\n"));
            if let Some(node) = node {
                t.file(&format!("/sys/block/dm-0/holders/{n}"), "")
                    .symlink(node, &format!("../{n}"));
            }
        }
        let s = sys(&t);
        let made = ["/dev/mapper/cryptroot", "/dev/vg0/root", "/dev/vg0/swap"]
            .map(|n| ("x".to_string(), n.to_string()));
        let probs = |target: &str, problems: Vec<Problem>| {
            let m = Mapping {
                pairs: vec![("vda".into(), target.into())],
                problems: problems.into(),
                ..Mapping::default()
            };
            let o = opts(&[]);
            let p = bystander_problems(&layout(), &o, &scan(&s, &o, &[]), &s, &m, &made, &[]);
            p.into_iter().map(|p| p.text).collect::<Vec<_>>()
        };
        let ends = |found: Vec<String>, ways: &[&str]| {
            assert_eq!(found.len(), ways.len(), "{found:#?}");
            for (p, way) in found.iter().zip(ways) {
                assert!(
                    p.ends_with(&format!(" would act on that one; {way}, then plan again")),
                    "{p}"
                );
            }
        };
        assert!(probs("vdc", vec![]).is_empty());
        let vg = "close it (vgchange --activate n vg0) or disconnect that disk";
        let luks = "close it (vgchange --activate n vg0, then cryptsetup close cryptroot) or disconnect that disk";
        ends(probs("vdb", vec![]), &[luks, vg]);
        // The group on that disk is refused by its name (map_disks).
        let dup = |vg: &str| {
            Problem::new(ProblemCode::DuplicateVg, "a group of that name").with("vg", vg)
        };
        ends(probs("vdb", vec![dup("vg0")]), &[luks]);
        ends(probs("vdb", vec![dup("vg1")]), &[luks, vg]);
        t.file(
            "/proc/swaps",
            "Filename\tType\tSize\tUsed\tPriority\n/dev/dm-2 partition 1020 0 -2\n",
        );
        let mounts = |root: &str| {
            format!(
                "22 1 252:9 / / rw - ext4 {root} rw\n30 22 252:1 / /mnt/old rw - ext4 /dev/mapper/vg0-root rw\n31 30 252:1 /var /mnt/old/var rw - ext4 /dev/mapper/vg0-root rw\n"
            )
        };
        t.file("/proc/self/mountinfo", mounts("/dev/sda3"))
            .file("/dev/mapper/vg0-root", "");
        let in_use = "umount --recursive /mnt/old, then swapoff /dev/dm-2, then ";
        let both = [luks, vg].map(|w| w.replace("close it (", &format!("close it ({in_use}")));
        ends(probs("vdb", vec![]), &[&both[0], &both[1]]);
        t.file("/proc/self/mountinfo", mounts("/dev/mapper/vg0-root"));
        ends(
            probs("vdb", vec![]),
            &["it holds the running system's /, so start a rescue system"],
        );
        // A ZFS volume goes with its pool, whose name udev's link has with a
        // `+` for each space.
        let way = |link: &str| way_past(&s, &scan(&s, &opts(&[]), &[]), link, "zd0");
        assert_eq!(
            way("/dev/zvol/my+tank/vm"),
            "close it (zpool export 'my tank') or disconnect that disk"
        );
        assert_eq!(
            way("/dev/zvol/tank/vm"),
            "close it (zpool export tank) or disconnect that disk"
        );
    }

    /// The name a pool of the layout's has here, taken by another disk's
    /// pool, or by one that is on a target and on another disk too.
    #[test]
    fn a_pool_of_that_name_on_another_disk() {
        let t = tree();
        t.partition("vdb", "vdb4", "253:20", 4, 2048, 65536, &[])
            .partition("vdc", "vdc4", "253:36", 4, 2048, 65536, &[]);
        let (s, o) = (sys(&t), opts(&[]));
        let probs = |target: Option<&str>, name: &str, on: &[&str]| {
            let mut system = scan(&s, &o, &[]);
            system.pools = vec![ImportedPool {
                name: name.into(),
                altroot: "/mnt/bko-target".into(),
                devices: on.iter().map(ToString::to_string).collect(),
            }];
            let m = Mapping {
                pairs: target
                    .iter()
                    .map(|t| ("vda".to_string(), t.to_string()))
                    .collect(),
                ..Mapping::default()
            };
            bystander_problems(
                &layout(),
                &o,
                &system,
                &s,
                &m,
                &[],
                &["rpool_bko".to_string()],
            )
        };
        for on in [&["vdc4"][..], &["vdb4", "vdc4"]] {
            let p = probs(Some("vdb"), "rpool_bko", on);
            assert_eq!(p.len(), 1, "{on:?}: {p:?}");
            assert_eq!(
                p[0].text,
                "ZFS pool rpool_bko (the layout's, by its name here) is imported already, with vdc4, which isn't on a target: assemble would find the name taken, and format, mount and close would act on that one; close it (zpool export rpool_bko) or disconnect that disk, then plan again"
            );
            assert_eq!(
                (p[0].str_field("target"), p[0].str_field("dev")),
                (Some("vdc"), Some("rpool_bko"))
            );
        }
        assert!(probs(Some("vdb"), "rpool_bko", &["vdb4"]).is_empty());
        assert!(probs(Some("vdb"), "rpool", &["vdc4"]).is_empty());
        assert!(probs(None, "rpool_bko", &["vdc4"]).is_empty());
    }

    /// The two shapes Batch 4's concern 1 found past `tree_not_targets`
    /// (audit exec-2-only, A25's gaps), and their neighbours.  vdc is the
    /// target, vdb an earlier restore's disk: (a) vdb's ZFS root (rpool on
    /// vdb2) mounted at --target, over vdc's or alone; (b) vdb's /var over
    /// vdc's root, where vdc's tree has /var/lib/data but no /var.
    #[test]
    fn another_disks_tree_a_zfs_one_or_one_over_a_place() {
        let tr = tree();
        tr.partition("vdb", "vdb1", "253:17", 1, 2048, 65536, &[])
            .partition("vdb", "vdb2", "253:18", 2, 67584, 65536, &[])
            .partition("vdc", "vdc1", "253:33", 1, 2048, 65536, &[])
            .partition("vdc", "vdc2", "253:34", 2, 67584, 65536, &[])
            .partition("vdc", "vdc3", "253:35", 3, 133_120, 65536, &[]);
        let sy = sys(&tr);
        let o = opts(&["--map", "vda=vdc"]);
        let t = "/mnt/bko-target";
        let data = format!("{t}/var/lib/data");
        let places = [t.to_string(), format!("{t}/boot"), data.clone()];
        let on = |mounts: &str, pool_on: &str| {
            let mut system = scan(&sy, &o, &[]);
            system.mounts = mounts::parse_mountinfo(mounts);
            system.pools = vec![ImportedPool {
                name: "rpool".into(),
                altroot: t.into(),
                devices: vec![pool_on.into()],
            }];
            foreign_tree(&sy, &system, &["vdc".to_string()], t, &places)
        };
        let root = "22 1 8:3 / / rw - ext4 /dev/sda3 rw\n30 22 0:30 / /mnt rw - tmpfs tmpfs rw\n";
        let vdc = format!("40 30 253:34 / {t} rw - ext4 /dev/vdc2 rw\n41 40 253:33 / {t}/boot rw - ext4 /dev/vdc1 rw\n");
        let vdc_data = format!("42 40 253:35 / {data} rw - ext4 /dev/vdc3 rw\n");
        let zfs = |under: u32| {
            format!("50 {under} 0:50 / {t} rw - zfs rpool/ROOT/debian rw\n51 50 0:51 / {t}/var rw - zfs rpool/var rw\n")
        };
        let var = |under: u32| format!("60 {under} 253:17 / {t}/var rw - ext4 /dev/vdb1 rw\n");
        let named = |f: Vec<(String, String)>| -> Vec<String> {
            f.into_iter().map(|(p, d)| format!("{p}={d}")).collect()
        };
        let all = |d: &str| -> Vec<String> { places.iter().map(|p| format!("{p}={d}")).collect() };
        // (a) vdb's pool at --target, over vdc's tree or alone: every place
        // is in vdb's datasets.
        assert_eq!(named(on(&format!("{root}{vdc}{}", zfs(40)), "vdb2")), all("vdb"), "zfs over");
        assert_eq!(named(on(&format!("{root}{}", zfs(30)), "vdb2")), all("vdb"), "zfs alone");
        // Its neighbours: the targets' own pool (a ZFS layout, a resume or
        // loader repair), and a pool nothing here holds.
        assert!(on(&format!("{root}{}", zfs(30)), "vdc2").is_empty(), "own zfs");
        assert!(on(&format!("{root}{}", zfs(30)), "sdz9").is_empty(), "unknown zfs");
        // (b) vdb's /var over vdc's root, vdc's /var/lib/data hidden by it
        // or never mounted: that place is vdb's.
        let want = vec![format!("{data}=vdb")];
        assert_eq!(named(on(&format!("{root}{vdc}{vdc_data}{}", var(40)), "-")), want, "covered");
        assert_eq!(named(on(&format!("{root}{vdc}{}", var(40)), "-")), want, "nothing at it");
        // vdc's own /var/lib/data mounted on vdb's /var reads as vdc's.
        let own_on_top = format!("{root}{vdc}{}43 60 253:35 / {data} rw - ext4 /dev/vdc3 rw\n", var(40));
        assert!(on(&own_on_top, "-").is_empty(), "own on top");
        // Neighbours: vdc's own tree, the same mounted twice (a stacked
        // rerun), nothing mounted (a resume after a reboot), and the rescue
        // system's own disks above --target (sda's /) counted for nothing.
        assert!(on(&format!("{root}{vdc}{vdc_data}"), "-").is_empty(), "own");
        let twice = format!("{root}{vdc}{vdc_data}70 40 253:34 / {t} rw - ext4 /dev/vdc2 rw\n71 70 253:33 / {t}/boot rw - ext4 /dev/vdc1 rw\n");
        assert!(on(&twice, "-").is_empty(), "stacked");
        assert!(on(root, "-").is_empty(), "nothing mounted");
        assert!(on("22 1 253:18 / / rw - ext4 /dev/vdb2 rw\n", "-").is_empty(), "rescuer on vdb");
        // The shapes Batch 4 refused already still are.
        let vdb = format!("50 40 253:18 / {t} rw - ext4 /dev/vdb2 rw\n");
        assert_eq!(named(on(&format!("{root}{vdc}{vdb}"), "-")), all("vdb"), "ext4 over");
    }

    /// N2 (stick-stacks.md): a ZFS volume the layout makes, and what it
    /// holds (Ubuntu's LUKS keystore on rpool/keystore), are there already
    /// when a later run of load (the boot stage after `--through restore`)
    /// plans again.  A zvol is no disk: it sits on its pool's vdevs, so it
    /// is a bystander's only when the pool is.
    #[test]
    fn a_zvol_is_its_pools() {
        let tr = tree();
        tr.partition("vdb", "vdb4", "253:20", 4, 2048, 65536, &[])
            .partition("vdc", "vdc4", "253:36", 4, 2048, 65536, &[])
            .disk("zd0", "230:0", &[], 512)
            .file("/sys/block/zd0/size", "2048\n")
            .file("/sys/block/zd0/holders/dm-0", "")
            .symlink("/dev/zvol/rpool/keystore", "../../zd0")
            .disk("dm-0", "252:0", &[], 512)
            .file("/sys/block/dm-0/size", "2016\n")
            .file("/sys/block/dm-0/dm/name", "keystore-rpool\n")
            .file("/sys/block/dm-0/slaves/zd0", "")
            .symlink("/dev/mapper/keystore-rpool", "../dm-0");
        let sy = sys(&tr);
        let made = [
            ("zd0".to_string(), "/dev/zvol/rpool/keystore".to_string()),
            ("dm-0".to_string(), "/dev/mapper/keystore-rpool".to_string()),
        ];
        let lay = layout();
        let m = Mapping {
            pairs: vec![("vda".into(), "vdb".into())],
            ..Mapping::default()
        };
        let probs = |a: &[&str], vdev: &str| {
            let o = opts(a);
            let mut system = scan(&sy, &o, &[]);
            assert!(system.disk("zd0").is_some(), "the scan takes zd0 for a disk");
            system.pools = vec![ImportedPool {
                name: "rpool".into(),
                altroot: "/mnt/bko-target".into(),
                devices: vec![vdev.into()],
            }];
            bystander_problems(&lay, &o, &system, &sy, &m, &made, &[])
        };
        // The pool on the target: nothing a bystander has.
        assert!(probs(&["--only-disk", "vdb"], "vdb4").is_empty());
        assert!(probs(&["--exclude-disk", "vdc"], "vdb4").is_empty());
        assert!(probs(&[], "vdb4").is_empty());
        // The pool on a bystander: both nodes are that one's.
        let found = probs(&["--only-disk", "vdb"], "vdc4");
        assert_eq!(found.len(), 2, "{found:?}");
        assert!(found[0].text.starts_with("/dev/zvol/rpool/keystore (zd0 of the layout) is here already, as zd0 on /dev/vdc, which is left alone (--only-disk)"), "{}", found[0].text);
        assert!(found[1].text.starts_with("/dev/mapper/keystore-rpool (dm-0 of the layout) is here already, as dm-0 on /dev/vdc, which is left alone (--only-disk)"), "{}", found[1].text);
        let ways = [
            "dmsetup remove keystore-rpool, then zpool export rpool",
            "dmsetup remove keystore-rpool",
        ];
        for found in [found, probs(&[], "vdc4")] {
            for (p, way) in found.iter().zip(ways) {
                assert!(
                    p.text
                        .contains(&format!("; close it ({way}) or disconnect that disk")),
                    "{}",
                    p.text
                );
            }
        }
        // The pool not read here (zpool status unread): the zvol can't be
        // shown to be on the targets, so it is refused as before N2.
        let o = opts(&["--only-disk", "vdb"]);
        let mut system = scan(&sy, &o, &[]);
        system.pools = vec![];
        let found = bystander_problems(&lay, &o, &system, &sy, &m, &made, &[]);
        assert_eq!(found.len(), 2, "{found:?}");
        assert!(found[0].text.contains("as zd0 on /dev/zd0, which is left alone (--only-disk)"), "{}", found[0].text);
        // A pool with a space in its name, `+` in udev's link.
        tr.symlink("/dev/zvol/My+Pool/keystore", "../../zd0");
        let made = [("zd0".to_string(), "/dev/zvol/My+Pool/keystore".to_string())];
        system.pools = vec![ImportedPool {
            name: "My Pool".into(),
            altroot: "/mnt/bko-target".into(),
            devices: vec!["vdb4".into()],
        }];
        let found = bystander_problems(&lay, &o, &system, &sy, &m, &made, &[]);
        assert!(found.is_empty(), "{found:?}");
    }

    /// OpenBSD: a softraid volume's partitions go by its DUID, which a
    /// bystander (or a softraid volume on one) may have already.
    #[test]
    fn a_bystanders_duid() {
        const DUID: &str = "f036e7e3534d6f8b";
        let t = Tree::new("bystander-duid");
        let r = FakeRunner::default().with(
            "bioctl softraid0",
            "Volume      Status               Size Device  \nsoftraid0 0 Online        17179566080 sd2     CRYPTO\n          0 Online        17179566080 0:0.0   noencl <sd1a>\n",
        );
        let s = Sys::new(t.root(), Box::new(r), true);
        let disk = |name: &str, duid: &str| TargetDisk {
            b: BlockDev {
                name: name.into(),
                serial: Some(duid.into()),
                size_bytes: 1 << 30,
                ..BlockDev::default()
            },
            parts: vec![],
            table: None,
            signatures: vec![],
            uuids: vec![],
            in_use: vec![],
            hard_use: vec![],
            boot_medium: false,
            holds_root: false,
            use_unknown: None,
            unread: None,
            mounted: vec![],
        };
        let system = |duid0: &str, duid2: &str| System {
            disks: vec![disk("sd0", duid0), disk("sd1", "1111111111111111"), disk("sd2", duid2)],
            mounts: vec![],
            pools: vec![],
            pvs: vec![],
            devs: vec![],
            swaps: vec![],
        };
        let made = [("sd1a".to_string(), format!("{DUID}.a"))];
        let l = layout();
        let on = |t: &str, a: &[&str], sy: &System| {
            let pairs = if t.is_empty() {
                vec![]
            } else {
                vec![("sd1".into(), t.into())]
            };
            let m = Mapping {
                pairs,
                ..Mapping::default()
            };
            bystander_problems(&l, &opts(a), sy, &s, &m, &made, &[])
        };
        let probs = |a: &[&str], sy: &System| on("", a, sy);
        // The bystander has the DUID itself.
        let p = probs(&["--exclude-disk", "sd0"], &system(DUID, "2222222222222222"));
        assert_eq!(p.len(), 1, "{p:?}");
        assert!(p[0].text.starts_with(&format!("{DUID}.a (sd1a of the layout) names the disklabel UID {DUID}, which sd0 has here already, and that is left alone (--exclude-disk)")), "{}", p[0].text);
        // The softraid volume sd2 on the bystander's chunk (sd1a) has it.
        let p = probs(&["--exclude-disk", "sd1"], &system("3333333333333333", DUID));
        assert_eq!(p.len(), 1, "{p:?}");
        assert!(p[0].text.contains("which sd2 (a softraid volume on /dev/sd1) has here already"), "{}", p[0].text);
        // Nobody left alone has it: nothing to say; nor of the volume load
        // made on a target (sd1), whose own sdN --only-disk doesn't name.
        assert!(probs(&["--exclude-disk", "sd0"], &system("3333333333333333", DUID)).is_empty());
        assert!(probs(&["--only-disk", "sd1"], &system("3333333333333333", DUID)).is_empty());
        assert!(probs(&[], &system(DUID, DUID)).is_empty());
        // Without either flag the disk, or the volume's chunk, that is no
        // target has it: a volume stays attached after close.
        let p = on("sd1", &[], &system(DUID, "2222222222222222"));
        assert_eq!(p.len(), 1, "{p:?}");
        assert!(
            p[0].text
                .contains("which sd0 has here already, and that is no target: "),
            "{}",
            p[0].text
        );
        let p = on("sd0", &[], &system("3333333333333333", DUID));
        assert_eq!(p.len(), 1, "{p:?}");
        assert!(p[0].text.ends_with("would act on that one; detach it (bioctl -d sd2) or disconnect that disk, then plan again"), "{}", p[0].text);
        assert!(on("sd1", &[], &system("3333333333333333", DUID)).is_empty());
        assert_eq!(duid_of("f036e7e3534d6f8b.q"), None);
        assert_eq!(duid_of("/dev/md/root"), None);
    }

    #[test]
    fn maps_by_flag_and_checks() {
        let t = tree();
        let s = sys(&t);
        let o = opts(&["--map", "vda=/dev/disk/by-id/virtio-tgt"]);
        let system = scan(&s, &o, &[]);
        assert!(system.disk("sda").unwrap().boot_medium);
        let m = map(&layout(), &o, &system, &s);
        assert_eq!(m.pairs, vec![("vda".to_string(), "vdb".to_string())]);
        assert!(m.problems.is_empty(), "{:?}", m.problems);
    }

    /// `RustAudit1` HD2-07: a damaged superblock's figures (blocks about
    /// 2^60, 64 KiB blocks) give no used bytes, not a panic or a wrapped
    /// number.
    #[test]
    fn used_bytes_overflow_is_null() {
        let j = |b: u64, f: u64, bs: u64| {
            crate::json::parse(&format!(
                r#"{{"blocks": {b}, "free_blocks": {f}, "block_size": {bs}}}"#
            ))
            .unwrap()
        };
        assert_eq!(
            used_bytes("ext4", &j(1 << 20, 1 << 18, 4096)),
            Some(((1 << 20) - (1 << 18)) * 4096)
        );
        assert_eq!(used_bytes("xfs", &j(10, 20, 4096)), Some(0));
        assert_eq!(used_bytes("ext4", &j(1 << 60, 0, 65536)), None);
        assert_eq!(used_bytes("xfs", &j(u64::MAX, 1, 4096)), None);
        assert_eq!(
            used_bytes(
                "btrfs",
                &crate::json::parse(r#"{"bytes_used": 12345}"#).unwrap()
            ),
            Some(12345)
        );
        assert_eq!(used_bytes("vfat", &j(1, 0, 512)), None);
        assert_eq!(
            used_bytes(
                "ext4",
                &crate::json::parse(r#"{"blocks": 10, "block_size": 4096}"#).unwrap()
            ),
            None
        );
    }

    /// `RustAudit1` HD2-04: off Linux the partition record names the target
    /// by the scan's serial and WWID (there is no sysfs), so a disk swapped
    /// in under the same node and size has another record and `load_wrote`
    /// doesn't take it for the one load wrote; on Linux, sysfs's, as ever.
    #[test]
    fn the_record_names_the_scans_serial_off_linux() {
        use crate::blockdev::BlockDev;
        let t = tree();
        t.file("/sys/block/vdb/device/serial", "SYSFS-1\n");
        let s = sys(&t);
        let l = layout();
        let d = l.disk("vda").unwrap();
        let base = scan(&s, &opts(&["--map", "vda=vdb"]), &[])
            .disks
            .into_iter()
            .find(|d| d.b.name == "vdb")
            .unwrap();
        let with = |serial: &str, wwid: Option<&str>| TargetDisk {
            b: BlockDev {
                serial: Some(serial.into()),
                wwid: wwid.map(str::to_string),
                ..base.b.clone()
            },
            parts: base.parts.clone(),
            table: None,
            signatures: vec![],
            uuids: vec![],
            in_use: vec![],
            hard_use: vec![],
            boot_medium: false,
            holds_root: false,
            use_unknown: None,
            unread: None,
            mounted: vec![],
        };
        let (old, new) = (
            with("OLD-1", None),
            with("NEW-2", Some("naa.5000c500a1b2c3d4")),
        );
        let bsd = Some(crate::other::Family::FreeBsd);
        assert_eq!(
            identity_on(bsd, &s, &old),
            ("OLD-1".to_string(), String::new())
        );
        assert_eq!(
            identity_on(bsd, &s, &new),
            ("NEW-2".to_string(), "naa.5000c500a1b2c3d4".to_string())
        );
        let rec =
            |x: &TargetDisk| record_text(&l, d, x, size_on(bsd, &s, x), &identity_on(bsd, &s, x));
        assert!(
            rec(&old).contains(&format!(
                "\ntarget vdb size={} serial=OLD-1 wwid=\n",
                base.b.size_bytes
            )),
            "{}",
            rec(&old)
        );
        assert_ne!(rec(&old), rec(&new));
        // Linux: sysfs's, whatever the scan found.
        assert_eq!(
            identity_on(None, &s, &old),
            ("SYSFS-1".to_string(), String::new())
        );
        assert_eq!(
            table_record_text(&l, d, &old, &s),
            record_text(
                &l,
                d,
                &old,
                kernel_size(&s, &old),
                &kernel_identity(&s, &old)
            )
        );
        if crate::other::Family::current().is_none() {
            assert_eq!(
                table_record_text(&l, d, &old, &s),
                table_record_text(&l, d, &new, &s)
            );
        }
        // OpenBSD and NetBSD: the scan's serial is the disklabel's DUID,
        // which partition writes; the record leaves it out (RT10j review),
        // so the target read back after partition has the record written
        // for it before.
        for fam in [crate::other::Family::OpenBsd, crate::other::Family::NetBsd] {
            let duid = |x: &str| with(x, None);
            assert_eq!(
                identity_on(Some(fam), &s, &duid("52fcb0b7cd1d05e5")),
                (String::new(), String::new()),
                "{fam:?}"
            );
            assert_eq!(
                identity_on(Some(fam), &s, &new),
                (String::new(), "naa.5000c500a1b2c3d4".to_string()),
                "{fam:?}"
            );
            let rec = |x: &TargetDisk| {
                record_text(
                    &l,
                    d,
                    x,
                    size_on(Some(fam), &s, x),
                    &identity_on(Some(fam), &s, x),
                )
            };
            assert_eq!(
                rec(&duid("0000000000000000")),
                rec(&duid("52fcb0b7cd1d05e5")),
                "{fam:?}"
            );
            assert!(
                rec(&old).contains(&format!(
                    "\ntarget vdb size={} serial= wwid=\n",
                    base.b.size_bytes
                )),
                "{}",
                rec(&old)
            );
        }
    }

    /// BackShot2 netbsd11-a19cf419eb0b1d37 (bs2a-20261221-1829): NetBSD's
    /// scan sizes a disk by its disklabel's total sectors, and the
    /// partition stage writes the source's disklabel, total sectors and
    /// all.  On a bigger target the size read back after the stage was the
    /// source's, so the record written before it never matched and the
    /// stage read "not done".  The record names the kernel's size
    /// (drvctl's geometry) there; elsewhere, and where drvctl gives none,
    /// the scan's, as before.
    #[test]
    fn a_netbsd_record_keeps_the_kernels_size_over_a_rewritten_label() {
        let t = tree();
        let l = layout();
        let d = l.disk("vda").unwrap();
        let base = scan(&sys(&t), &opts(&["--map", "vda=vdb"]), &[])
            .disks
            .into_iter()
            .find(|d| d.b.name == "vdb")
            .unwrap();
        // The target as the scan read it before the stage (its real size,
        // 34445185 sectors) and after (the source's label: 33554432).
        let sized = |bytes: u64| TargetDisk {
            b: crate::blockdev::BlockDev {
                size_bytes: bytes,
                ..base.b.clone()
            },
            parts: base.parts.clone(),
            table: None,
            signatures: vec![],
            uuids: vec![],
            in_use: vec![],
            hard_use: vec![],
            boot_medium: false,
            holds_root: false,
            use_unknown: None,
            unread: None,
            mounted: vec![],
        };
        let (before, after) = (sized(34_445_185 * 512), sized(33_554_432 * 512));
        let drvctl = Sys::new(
            t.root(),
            Box::new(
                FakeRunner::default()
                    .with(
                        "drvctl -p vdb disk-info/geometry/sectors-per-unit",
                        "34445185\n",
                    )
                    .with("drvctl -p vdb disk-info/geometry/sector-size", "512\n"),
            ),
            false,
        );
        let nbsd = Some(crate::other::Family::NetBsd);
        let rec = |s: &Sys, fam, x: &TargetDisk| {
            record_text(&l, d, x, size_on(fam, s, x), &identity_on(fam, s, x))
        };
        assert_eq!(size_on(nbsd, &drvctl, &after), 34_445_185 * 512);
        assert_eq!(rec(&drvctl, nbsd, &before), rec(&drvctl, nbsd, &after));
        assert!(
            rec(&drvctl, nbsd, &after).contains("\ntarget vdb size=17635934720 serial= wwid=\n"),
            "{}",
            rec(&drvctl, nbsd, &after)
        );
        // No drvctl answer (or a broken one): the scan's size, as before.
        let half = Sys::new(
            t.root(),
            Box::new(FakeRunner::default().with(
                "drvctl -p vdb disk-info/geometry/sectors-per-unit",
                "34445185\n",
            )),
            false,
        );
        for s in [&sys(&t), &half] {
            assert_eq!(size_on(nbsd, s, &after), 33_554_432 * 512);
        }
        // Other systems: the scan's, drvctl or not.
        for fam in [
            None,
            Some(crate::other::Family::OpenBsd),
            Some(crate::other::Family::FreeBsd),
        ] {
            assert_eq!(size_on(fam, &drvctl, &after), 33_554_432 * 512, "{fam:?}");
            assert_ne!(
                rec(&drvctl, fam, &before),
                rec(&drvctl, fam, &after),
                "{fam:?}"
            );
        }
    }

    /// A pool of the layout's name imported here keeps it only when every
    /// vdev is on the targets: exactly (sdaa1 isn't sda's), or through the
    /// dm/md devices over them.
    #[test]
    fn a_same_named_pool_off_the_targets_is_renamed() {
        use crate::blockdev::{BlockDev, Kind};
        let t = tree();
        let s = sys(&t);
        let base = scan(&s, &opts(&["--map", "vda=vdb"]), &[])
            .disks
            .into_iter()
            .find(|d| d.b.name == "vdb")
            .unwrap();
        let part = |n: &str, d: &str| BlockDev {
            name: n.into(),
            kind: Kind::Partition,
            parent: Some(d.into()),
            ..BlockDev::default()
        };
        let disk = |n: &str, p: &str| TargetDisk {
            b: BlockDev {
                name: n.into(),
                ..base.b.clone()
            },
            parts: vec![part(p, n)],
            table: None,
            signatures: vec![],
            uuids: vec![],
            in_use: vec![],
            hard_use: vec![],
            boot_medium: false,
            holds_root: false,
            use_unknown: None,
            unread: None,
            mounted: vec![],
        };
        let (sda, sdaa) = (disk("sda", "sda2"), disk("sdaa", "sdaa1"));
        let dm = |n: &str, dm: &str, slaves: &[&str]| BlockDev {
            name: n.into(),
            kind: Kind::Dm,
            dm_name: Some(dm.into()),
            slaves: slaves.iter().map(ToString::to_string).collect(),
            ..BlockDev::default()
        };
        let devs = vec![
            sda.b.clone(),
            sda.parts[0].clone(),
            sdaa.b.clone(),
            sdaa.parts[0].clone(),
            dm("dm-0", "luks-a", &["sda2"]),
            dm("dm-1", "luks-b", &["sda2", "sdaa1"]),
        ];
        let j = sample::bios_mbr().replace(
            "\"zfs\": {\"pools_from_labels\": [], \"tools\": null}",
            "\"zfs\": {\"pools_from_labels\": [], \"tools\": {\"imported_pools\": [{\"name\": \"rpool\", \"vdevs\": {}}], \"datasets\": []}}",
        );
        let l = Layout::from_json(crate::json::parse(&j).unwrap()).unwrap();
        let o = opts(&["--map", "vda=sda"]);
        let renamed = |devices: &[&str]| {
            let pools = vec![ImportedPool {
                name: "rpool".into(),
                altroot: "-".into(),
                devices: devices.iter().map(ToString::to_string).collect(),
            }];
            let system = System {
                disks: vec![disk("sda", "sda2"), disk("sdaa", "sdaa1")],
                mounts: vec![],
                pools,
                pvs: vec![],
                devs: devs.clone(),
                swaps: vec![],
            };
            let m = map_disks(&l, &o, &system, &s);
            assert_eq!(m.pairs, vec![("vda".to_string(), "sda".to_string())]);
            let r = m.pool_names == vec![("rpool".to_string(), temp_pool_name("rpool"))];
            assert_eq!(
                r,
                m.notes
                    .iter()
                    .any(|n| n.contains("a pool of that name is imported here")),
                "{:?}",
                m.notes
            );
            assert!(r || m.pool_names.is_empty(), "{:?}", m.pool_names);
            r
        };
        assert!(renamed(&["sdaa1"]), "sdaa1 isn't on sda");
        assert!(!renamed(&["sda2"]));
        assert!(!renamed(&["dm-0"]), "dm-0 is over sda2");
        assert!(
            !renamed(&["luks-a"]),
            "mdev: /dev/mapper/luks-a resolves to its dm name"
        );
        assert!(renamed(&["dm-1"]), "dm-1 is over sdaa1 too");
        assert!(
            renamed(&[]),
            "no vdevs read: not shown to be on the targets"
        );
    }

    /// illumos' zpool names a vdev by slice (c3t0d0s1); scan names its
    /// disks' EFI label entries so (omnios58's dump: c3t0d0s0, s1, s8).
    #[test]
    fn an_illumos_slice_vdev_is_on_its_disk() {
        use crate::blockdev::{BlockDev, Kind};
        let disk = |n: &str| TargetDisk {
            b: BlockDev {
                name: n.into(),
                kind: Kind::Disk,
                ..BlockDev::default()
            },
            parts: [1, 2, 9]
                .iter()
                .map(|&i| BlockDev {
                    name: crate::other::illumos::slice_name(n, i),
                    kind: Kind::Partition,
                    parent: Some(n.into()),
                    ..BlockDev::default()
                })
                .collect(),
            table: None,
            signatures: vec![],
            uuids: vec![],
            in_use: vec![],
            hard_use: vec![],
            boot_medium: false,
            holds_root: false,
            use_unknown: None,
            unread: None,
            mounted: vec![],
        };
        let system = System {
            disks: vec![disk("c3t0d0"), disk("c3t0d01")],
            mounts: vec![],
            pools: vec![],
            pvs: vec![],
            devs: vec![],
            swaps: vec![],
        };
        for (dev, want) in [
            ("c3t0d0s1", true),
            ("c3t0d0s8", true),
            ("c3t0d0", true),
            ("c3t0d0s3", false),
            ("c3t0d01s1", false),
            ("c3t0d0s10", false),
        ] {
            assert_eq!(vdev_on_targets(&system, &["c3t0d0"], dev), want, "{dev}");
        }
    }

    #[test]
    fn zpool_status_devices() {
        let text = "  pool: rpool\n state: ONLINE\nconfig:\n\n\tNAME         STATE     READ WRITE CKSUM\n\trpool        ONLINE       0     0     0\n\t  /dev/vda3  ONLINE       0     0     0\n\nerrors: No known data errors\n\n  pool: tank\nconfig:\n\ttank  ONLINE\n\t  mirror-0  ONLINE\n\t    /dev/disk/by-id/ata-A-part1  ONLINE\n\t    /dev/sdb1  ONLINE\n\n  pool: My Pool \nconfig:\n\tMy Pool   ONLINE\n\t  /dev/sdc1  ONLINE\n";
        assert_eq!(
            parse_zpool_status(text),
            vec![
                ("rpool".to_string(), vec!["/dev/vda3".to_string()]),
                (
                    "tank".to_string(),
                    vec![
                        "/dev/disk/by-id/ata-A-part1".to_string(),
                        "/dev/sdb1".to_string()
                    ]
                ),
                // A name may hold spaces, at its end too.
                ("My Pool ".to_string(), vec!["/dev/sdc1".to_string()])
            ]
        );
        let p = ImportedPool {
            name: "rpool".into(),
            altroot: "/mnt/bko-target".into(),
            devices: vec![],
        };
        assert!(p.is_ours(&["rpool".into()], "/mnt/bko-target"));
        assert!(!p.is_ours(&["rpool".into()], "/mnt/elsewhere"));
        assert!(
            !ImportedPool {
                altroot: "-".into(),
                ..p
            }
            .is_ours(&["rpool".into()], "/mnt/bko-target")
        );
    }

    /// BSD night Z: a pool just made on /dev/label/glab was taken for another
    /// of its name ("assemble ran, but the disks don't show it done: partly
    /// done (missing: pool gla_bko)").
    #[test]
    fn a_freebsd_pool_on_a_label_is_on_the_partition_below() {
        let t = tree();
        t.file("/dev/zfs", "");
        let status = "  pool: gla\n state: ONLINE\nconfig:\n\n\tNAME  STATE\n\tgla  ONLINE\n\t  /dev/label/glab  ONLINE\n\t  /dev/gpt/a.eli  ONLINE\n\t  /dev/vtbd4p3  ONLINE\n";
        let conf = "0 DISK vtbd4 1073741824 512 hd 16 sc 63\n1 PART vtbd4p1 400 512 i 1\n2 LABEL label/glab 400 512 i 0\n2 LABEL gpt/other 400 512 i 0\n1 PART vtbd4p2 400 512 i 2\n2 LABEL gpt/a 400 512 i 0\n3 ELI gpt/a.eli 400 512\n1 PART vtbd4p3 400 512 i 3\n";
        let r = FakeRunner::default()
            .with("zpool list -H -o name,altroot", "gla\t/mnt/bko-target\n")
            .with("zpool status -P", status)
            .with("sysctl -n kern.geom.conftxt", conf);
        let s = Sys::new(t.root(), Box::new(r), false);
        let on = |f| imported_pools(f, &s).unwrap().remove(0).devices;
        assert_eq!(on(Some(crate::other::Family::FreeBsd)), ["vtbd4p1", "vtbd4p2.eli", "vtbd4p3"]);
    }

    #[test]
    fn fit_largest_takes_a_smaller_target() {
        let t = tree();
        let s = sys(&t);
        let l = layout();
        // vdc is 8 GiB, half of the source's 16: too small to fit.
        let o = opts(&["--map", "vda=vdc", "--fit-largest", "50"]);
        let p = prepare(&l, &o, &s);
        assert_eq!(
            p.mapping.pairs,
            vec![("vda".to_string(), "vdc".to_string())]
        );
        assert!(
            p.mapping
                .problems
                .iter()
                .any(|x| x.contains("more than 50%")),
            "{:?}",
            p.mapping.problems
        );
        // Without the flag it's the old refusal, which names the flag.
        let o = opts(&["--map", "vda=vdc"]);
        let p = prepare(&l, &o, &s);
        assert!(
            p.mapping
                .problems
                .iter()
                .any(|x| x.contains("the target is smaller") && x.contains("--fit-largest PCT")),
            "{:?}",
            p.mapping.problems
        );
        // The same size: the flag changes nothing, and says nothing.
        let o = opts(&["--map", "vda=vdb", "--fit-largest", "10"]);
        let p = prepare(&l, &o, &s);
        assert!(
            p.mapping.problems.is_empty() && p.mapping.notes.is_empty(),
            "{:?} {:?}",
            p.mapping.problems,
            p.mapping.notes
        );
        assert!(!p.fit.changed() && p.fit.disks.is_empty() && p.mapping.bigger.is_empty());
        assert!(matches!(p.layout, Cow::Borrowed(_)));
    }

    /// `--fit SRC=...` for a disk the layout hasn't is refused
    /// (`fit_refused`, reason `other`); for one it has with no target
    /// here, the plan notes nothing is fitted for it.
    #[test]
    fn fit_for_a_disk_not_restored() {
        let t = tree();
        let s = sys(&t);
        let l = layout();
        let p = prepare(&l, &opts(&["--map", "vda=vdb", "--fit", "vdz=fill"]), &s);
        let r = p
            .mapping
            .problems
            .iter()
            .find(|x| x.code == ProblemCode::FitRefused)
            .expect("fit_refused");
        assert_eq!((r.str_field("disk"), r.str_field("reason")), (Some("vdz"), Some("other")));
        assert!(r.text.contains("--fit vdz=fill: the layout has no disk vdz to fit"), "{}", r.text);
        // vda left without a target: said, and nothing fitted.
        let p = prepare(&l, &opts(&["--fit", "vda=5", "--exclude-disk", "vdb", "--exclude-disk", "vdc"]), &s);
        assert!(
            p.mapping.notes.iter().any(|n| n.text.contains("--fit vda=5: vda has no target disk here, so nothing is fitted for it")),
            "{:?} {:?}",
            p.mapping.notes,
            p.mapping.problems
        );
        assert!(p.fit.disks.is_empty());
    }

    #[test]
    fn refusals() {
        let t = tree();
        let s = sys(&t);
        let p = |a: &[&str]| {
            let o = opts(a);
            map(&layout(), &o, &scan(&s, &o, &[]), &s)
                .problems
                .join("\n")
        };
        assert!(p(&[]).contains("has no target"));
        assert!(p(&["--map", "vda=vdc"]).contains("smaller"));
        assert!(p(&["--map", "vda=sda", "--erase", "sda"]).contains("booted from"));
        assert!(p(&["--map", "vdz=vdb"]).contains("no disk vdz"));
        assert!(p(&["--map", "vda=vdq"]).contains("no whole disk vdq"));
        assert!(p(&["--map", "vda=vdb", "--erase", "vdc"]).contains("isn't a target"));
    }

    /// `tree`, with a partition on vdb and one on vdc that are the devices of
    /// one mounted filesystem: a btrfs, whose mount names vdb1 alone, or a
    /// bcachefs, whose mount names both or one.
    fn tree_of_two() -> Tree {
        let t = tree();
        t.partition("vdb", "vdb1", "253:17", 1, 2048, 65536, &[])
            .partition("vdc", "vdc1", "253:33", 1, 2048, 65536, &[])
            .file("/sys/fs/btrfs/features/raid1c34", "")
            .file("/sys/fs/btrfs/0f5e2a6c/devices/vdb1", "")
            .file("/sys/fs/btrfs/0f5e2a6c/devices/vdc1", "")
            .symlink("/sys/fs/bcachefs/7c1d/dev-0/block", "../../../../devices/vdb/vdb1")
            .symlink("/sys/fs/bcachefs/7c1d/dev-1/block", "../../../../devices/vdc/vdc1");
        t
    }

    const TWO_DEVICES: [&str; 3] = [
        "btrfs /dev/vdb1",
        "bcachefs /dev/vdb1:/dev/vdc1",
        "bcachefs /dev/vdb1",
    ];

    /// Every disk of a mounted btrfs or bcachefs is in use, not the one alone
    /// that the mount names.
    #[test]
    fn a_filesystem_on_two_disks_has_both_in_use() {
        use super::super::codes::RefusalCode as R;
        let t = tree_of_two();
        let s = sys(&t);
        let refusals = |at: &str, a: &[&str]| {
            let o = opts(a);
            let system = scan(&s, &o, &[]);
            ["vdb", "vdc"].map(|d| {
                let r = refusal(&layout(), &o, &system, &s, system.disk(d).unwrap());
                r.map(|(code, text)| {
                    assert!(code != R::InUse || text.contains(&format!("{d}1 is mounted at {at}")), "{text}");
                    code
                })
            })
        };
        for fs in TWO_DEVICES {
            let mount = |at: &str| {
                t.file("/proc/self/mountinfo", format!("30 1 0:40 / {at} rw - {fs} rw\n"));
            };
            mount("/mnt/backup");
            assert_eq!(refusals("/mnt/backup", &[]), [Some(R::InUse), Some(R::InUse)], "{fs}");
            assert_eq!(
                refusals("/mnt/backup", &["--repo", "/mnt/backup/repo"]),
                [Some(R::BackupDrive), Some(R::BackupDrive)],
                "{fs}"
            );
            // --erase doesn't let go of it either.
            let o = opts(&["--map", "vda=vdc", "--fit-largest", "50", "--erase", "vdc"]);
            let m = map(&layout(), &o, &scan(&s, &o, &[]), &s);
            assert!(codes(&m).contains(&ProblemCode::InUse), "{fs}: {:?}", m.problems);
            mount("/");
            assert_eq!(refusals("/", &[]), [Some(R::RunningRoot), Some(R::RunningRoot)], "{fs}");
            mount("/cdrom");
            assert_eq!(refusals("/cdrom", &[]), [Some(R::BootDisk), Some(R::BootDisk)], "{fs}");
            // Under --target it is load's own, as on one device.
            mount("/mnt/bko-target/home");
            assert_eq!(refusals("", &[]), [None, None], "{fs}");
            let o = opts(&[]);
            let system = scan(&s, &o, &[]);
            for d in ["vdb", "vdc"] {
                assert!(loads_own(&s, &system, &o, &[], d), "{fs}: {d}");
            }
            // Two filesystems, one on each, don't touch each other.
            t.file("/proc/self/mountinfo", "30 1 253:17 / /mnt/a rw - ext4 /dev/vdb1 rw\n");
            assert_eq!(refusals("/mnt/a", &[]), [Some(R::InUse), None]);
        }
    }

    /// The same of one on two LUKS containers, under mdev, where the mount's
    /// source is a node of its own and no link to dm-N.
    #[test]
    fn a_filesystem_on_two_mappings_has_both_disks_in_use() {
        let t = tree_of_two();
        for (dm, name, on, disk) in [("dm-0", "cr0", "vdb1", "vdb"), ("dm-1", "cr1", "vdc1", "vdc")] {
            let b = format!("/sys/block/{dm}");
            t.disk(dm, &dm.replace("dm-", "252:"), &[], 512)
                .file(&format!("{b}/size"), "2048\n")
                .file(&format!("{b}/slaves/{on}"), "")
                .file(&format!("{b}/dm/name"), format!("{name}\n"))
                .file(&format!("{b}/dm/uuid"), format!("CRYPT-LUKS2-0123-{name}\n"))
                .file(&format!("/sys/block/{disk}/{on}/holders/{dm}"), "")
                .file(&format!("/dev/mapper/{name}"), "")
                .file(&format!("/sys/fs/btrfs/aaaa/devices/{dm}"), "");
        }
        let s = sys(&t);
        let mount = |at: &str| {
            t.file(
                "/proc/self/mountinfo",
                format!("30 1 0:40 / {at} rw - btrfs /dev/mapper/cr0 rw\n"),
            );
        };
        mount("/mnt/backup");
        let o = opts(&["--map", "vda=vdc", "--fit-largest", "50", "--erase", "vdc"]);
        let system = scan(&s, &o, &[]);
        let held = super::super::release::plan(&s, &system, &["vdc".into()], &["vdc".into()]);
        assert_eq!(
            held.problems,
            [("vdc".to_string(), "dm-1 (cr1) is mounted at /mnt/backup".to_string())]
        );
        assert_eq!(
            other_uses(&s, &system, &o, &[], "vdc"),
            ["dm-1 (cr1) is mounted at /mnt/backup"]
        );
        assert!(holds_mount(None, &s, &system, system.disk("vdc").unwrap(), "/mnt/backup"));
        assert_eq!(
            way_past(&s, &system, "/dev/mapper/cr1", "dm-1"),
            "close it (umount --recursive /mnt/backup, then cryptsetup close cr1) or disconnect that disk"
        );
        mount("/");
        let system = scan(&s, &o, &[]);
        for d in ["vdb", "vdc"] {
            assert!(system.disk(d).unwrap().holds_root, "{d}");
        }
    }

    /// Another system's tree at --target, on a target and on a disk that is
    /// none: refused whichever of its devices the mount names.  The run's own
    /// tree on two targets isn't, nor one on a single device across both disks.
    #[test]
    fn a_tree_on_a_target_and_another_disk() {
        let t = tree_of_two();
        let s = sys(&t);
        let at = "/mnt/bko-target";
        let on = |fs: &str, targets: &[&str]| {
            t.file("/proc/self/mountinfo", format!("30 1 0:40 / {at} rw - {fs} rw\n"));
            let system = scan(&s, &opts(&[]), &[]);
            let targets: Vec<String> = targets.iter().map(ToString::to_string).collect();
            foreign_tree(&s, &system, &targets, at, &[at.to_string()])
        };
        for fs in TWO_DEVICES {
            assert_eq!(on(fs, &["vdc"]), [(at.to_string(), "vdb".to_string())], "{fs}");
            assert_eq!(on(fs, &["vdb"]), [(at.to_string(), "vdc".to_string())], "{fs}");
            assert!(on(fs, &["vdb", "vdc"]).is_empty(), "{fs}");
        }
        t.disk("dm-0", "252:0", &[], 512)
            .file("/sys/block/dm-0/size", "2048\n")
            .file("/sys/block/dm-0/slaves/vdb1", "")
            .file("/sys/block/dm-0/slaves/vdc1", "")
            .file("/sys/block/vdb/vdb1/holders/dm-0", "")
            .file("/sys/block/vdc/vdc1/holders/dm-0", "")
            .file("/sys/fs/btrfs/aaaa/devices/dm-0", "");
        assert!(on("btrfs /dev/dm-0", &["vdc"]).is_empty());
    }

    /// RT14: a scan that fills in no device numbers (the BSDs', illumos')
    /// leaves them empty on the mounts and the disks alike, and two empty
    /// ones are no match: the disk the repository's mount is on is still
    /// known by its name, and no other disk holds it.
    #[test]
    fn an_empty_device_number_holds_nothing() {
        let t = tree();
        let s = sys(&t);
        let o = opts(&[]);
        let mut sy = scan(&s, &o, &[]);
        for d in &mut sy.disks {
            d.b.devno.clear();
            d.parts.iter_mut().for_each(|p| p.devno.clear());
        }
        sy.devs.clear();
        let holds = |sy: &System, d: &TargetDisk, m: &Mount| {
            holds_on(crate::other::Family::current(), &s, sy, d, m)
        };
        let at = |source: &str| Mount {
            source: source.into(),
            target: "/mnt/share".into(),
            ..Default::default()
        };
        let held = |m: &Mount| -> Vec<String> {
            sy.disks
                .iter()
                .filter(|d| holds(&sy, d, m))
                .map(|d| d.b.name.clone())
                .collect()
        };
        assert!(held(&at("/dev/da1p1")).is_empty());
        assert_eq!(held(&at("/dev/sda3")), ["sda"]);
        // Linux's own, with its numbers, as before.
        let linux = scan(&s, &o, &[]);
        let m = Mount {
            devno: "253:16".into(),
            ..at("/dev/mapper/x")
        };
        assert!(linux.disks.iter().any(|d| d.b.name == "vdb" && holds(&linux, d, &m)));
        assert!(!linux.disks.iter().any(|d| d.b.name != "vdb" && holds(&linux, d, &m)));
    }

    /// RT14 (haiku6, rt15b/rt16a): Haiku's mounts name a partition by its
    /// /dev/disk node, /dev/disk/scsi/2/3/0/0, which isn't a link, so its
    /// last component ("0") named no disk and the disk holding the
    /// repository was offered as a target.  On Haiku every node form names
    /// the scan's disk or partition; on Linux the same paths are read as
    /// ever (canonicalized), and its by-id links still resolve.
    #[test]
    fn haiku_device_paths_name_the_scans_disks() {
        use crate::other::Family::Haiku;
        let t = tree();
        let s = sys(&t);
        let haiku = |p: &str| resolve_name_on(Some(Haiku), &s, p);
        for (path, name) in [
            ("/dev/disk/scsi/2/3/0/0", "scsi_2_3_0_0"),
            ("/dev/disk/scsi/2/3/0/1", "scsi_2_3_0_1"),
            ("/dev/disk/scsi/2/3/0/raw", "scsi_2_3_0"),
            ("/dev/disk/scsi/2/3/0", "scsi_2_3_0"),
            ("/dev/disk/scsi/2/3/0/0_1", "scsi_2_3_0_0_1"),
            ("/dev/disk/ata/0/master/raw", "ata_0_master"),
            ("/dev/disk/ata/0/master/2", "ata_0_master_2"),
            ("/dev/disk/usb/0/0/raw", "usb_0_0"),
            ("/dev/disk/usb/0/0/0", "usb_0_0_0"),
            ("/dev/disk/nvme/0/n1/raw", "nvme_0_n1"),
            ("/dev/disk/nvme/0/n1/0", "nvme_0_n1_0"),
            ("/dev/disk/virtual/virtio_block/0/raw", "virtual_virtio_block_0"),
            ("/dev/disk/virtual/virtio_block/0/0", "virtual_virtio_block_0_0"),
            ("/dev/disk/mmc/0/0/raw", "mmc_0_0"),
        ] {
            assert_eq!(haiku(path), name, "{path}");
        }
        // Each partition's name is the scan's (`part_name`), and each
        // disk's directory and raw node the scan's disk (`name_of`).
        let mut mbr = [0u8; 512];
        for slot in [0, 2] {
            parttable::build::mbr_entry(&mut mbr, slot, 0, 0xeb, 1 + slot as u32, 1);
        }
        let table = parttable::read_table(&crate::bytes::MemSource(mbr.to_vec()), 512).unwrap();
        for (disk, n, name) in [
            ("scsi_2_3_0", 1, "scsi_2_3_0_0"),
            ("virtual_virtio_block_1", 3, "virtual_virtio_block_1_1"),
        ] {
            let d = crate::other::RawDisk {
                name: disk.into(),
                path: String::new(),
                size: 1 << 20,
                sector: 512,
                model: None,
                serial: None,
            };
            assert_eq!(
                haiku(&crate::other::haiku::part_path(&d, n, &table).unwrap()),
                name
            );
            assert_eq!(crate::other::haiku::part_name(&d, n, &table), name);
        }
        assert_eq!(haiku(&format!("{}/raw", crate::other::haiku::dir_of("ata_0_master"))), "ata_0_master");
        // What isn't a /dev/disk node goes as before.
        assert_eq!(haiku("scsi_2_3_0_0"), "scsi_2_3_0_0");
        assert_eq!(haiku("/dev/dsk/c1t0d0s0"), "c1t0d0s0");
        for odd in ["/dev/disk/", "/dev/disk/raw", "/dev/disk/scsi//0/raw", "/dev/disk/../sda"] {
            assert_eq!(crate::other::haiku::dev_name(odd), None, "{odd}");
        }
        // Linux, the same tree: a by-id link to its disk, and Haiku's form
        // read as Linux always read it (its last component), unchanged.
        assert_eq!(resolve_name_on(None, &s, "/dev/disk/by-id/virtio-tgt"), "vdb");
        assert_eq!(resolve_name_on(None, &s, "/dev/disk/scsi/2/3/0/0"), "disk/scsi/2/3/0/0");
        assert_eq!(resolve_name_on(None, &s, "/dev/disk/by-id/virtio-tgt"), resolve_name(&s, "/dev/disk/by-id/virtio-tgt"));
    }

    /// Only what leads to a device is called by its last part.
    #[test]
    fn paths_that_lead_to_no_device_keep_all_of_themselves() {
        use crate::other::Family::{FreeBsd, Haiku, Illumos};
        let t = tree();
        t.file("/mnt/backups/sda", "")
            .dir("/mnt/backups/vdb")
            .file("/swapfile", "")
            .file("/dev/shm/sda", "")
            .file("/dev/dm-0", "")
            .file("/dev/zd0", "")
            .file("/dev/mapper/mdev", "")
            .symlink("/dev/mapper/vg-lv", "../dm-0")
            .symlink("/dev/zvol/tank/v", "../../zd0")
            .symlink("/dev/image", "../mnt/backups/sda")
            .symlink("/run/x/sda", "../../dev/vdb")
            .symlink("/mnt/disk", "backups/sda")
            .symlink("/sys/class/block/sda", "../../block/sda")
            // (This machine's own: a node that isn't in the tree's /dev.)
            .symlink("/mnt/chroot/node", "/dev/null");
        let table = "\
/mnt/backups/sda /mnt/backups/sda
/mnt/backups/../backups/sda /mnt/backups/../backups/sda
/mnt/backups/vdb /mnt/backups/vdb
/mnt/disk /mnt/disk
/mnt/none/sda /mnt/none/sda
/swapfile /swapfile
/dev/shm/sda /dev/shm/sda
/dev/image /dev/image
/ /
/dev/sda sda
/dev/sda3 sda3
/dev/none none
/dev/none/sda none/sda
/dev/mapper/vg-lv dm-0
/dev/mapper/mdev mdev
/dev/zvol/tank/v zd0
/run/x/sda vdb
/mnt/chroot/node null
/sys/block/sda sda
/sys/class/block/sda sda
sda sda
tank/data tank/data";
        let s = sys(&t);
        for fam in [None, Some(FreeBsd), Some(Haiku), Some(Illumos)] {
            let named = |row: &str| {
                let spec = row.split(' ').next().unwrap();
                format!("{spec} {}", resolve_name_on(fam, &s, spec))
            };
            let got: Vec<String> = table.lines().map(named).collect();
            assert_eq!(got.join("\n"), table, "{fam:?}");
        }
        // A /dev that is itself a link.
        let t = Tree::new("load-target-dev");
        t.file("/system/dev/sda", "").symlink("/dev", "system/dev");
        assert_eq!(resolve_name_on(None, &sys(&t), "/dev/sda"), "sda");
    }

    /// A file or a directory that has a disk's name stands for no disk: to no
    /// flag that takes one, and not as a swap file.
    #[test]
    fn files_named_as_disks_choose_none() {
        let t = tree();
        t.file("/mnt/backups/sda", "").dir("/mnt/backups/vdb").file(
            "/proc/swaps",
            "Filename\tType\tSize\tUsed\tPriority\n/mnt/backups/sda\tfile\t8\t0\t-2\n",
        );
        let s = sys(&t);
        for flag in ["--only-disk", "--exclude-disk"] {
            assert_eq!(
                choose_disks(&s, &opts(&[flag, "/mnt/backups/sda"])).err(),
                Some(format!(
                    "{flag} /mnt/backups/sda: that is no whole disk here (disks here: sda, vdb, vdc)"
                ))
            );
        }
        let o = opts(&["--map", "vda=/mnt/backups/vdb"]);
        let here = scan(&s, &o, &[]);
        assert!(here.disk("sda").unwrap().hard_use.is_empty());
        let m = map(&layout(), &o, &here, &s);
        assert!(m.pairs.is_empty());
        assert_eq!(codes(&m), [ProblemCode::NoSuchDisk]);
        assert_eq!(
            m.problems.0[0].text,
            "--map vda=/mnt/backups/vdb: no whole disk /mnt/backups/vdb here"
        );
        let o = opts(&["--map", "vda=/dev/vdb", "--erase", "/mnt/backups/vdb"]);
        let m = map(&layout(), &o, &here, &s);
        assert!(m.erased.is_empty());
        assert_eq!(codes(&m), [ProblemCode::EraseNotTarget]);
        assert!(!is_erased(&o, here.disk("vdb").unwrap(), &s));
        let o = opts(&["--erase", "/dev/disk/by-id/virtio-tgt"]);
        assert!(is_erased(&o, here.disk("vdb").unwrap(), &s));
    }

    /// RT14 (haiku6, rt17c): Haiku's MBRs carry no disk signature (0), so
    /// a target can't be told the layout's by its table (`is_ours`), and
    /// after the restart between partition and format Go on's plan said
    /// "the target isn't blank (a partition table); give --erase".  On
    /// Haiku load's partition record makes it ours while it carries the
    /// table the record names and is still the disk the partition stage
    /// left: its partitions begin as the restart mark says (another disk
    /// of the size under the name, the source's own with its data, isn't
    /// ours: the review of 602cbef6).  Once a format stage onto it has
    /// begun, it is ours in that boot, or after a restart while it begins
    /// with what format made by its end; not after a restart otherwise (the
    /// review of e83e39e6).  With no record, no restart mark or another
    /// layout's, on another system, or with another table on it, it is
    /// refused as before.
    #[test]
    fn haiku_a_table_this_session_wrote_is_ours_by_its_record() {
        use crate::load::codes::ProblemCode as C;
        use crate::other::Family::Haiku;
        let t = tree();
        let text = sample::bios_mbr().replacen(r#""disk_signature": "1f2e3d4c""#, r#""disk_signature": "00000000""#, 1);
        assert!(text.contains(r#""disk_signature": "00000000""#));
        let l = Layout::from_json(crate::json::parse(&text).unwrap()).unwrap();
        let d = l.disk("vda").unwrap();
        // The table the partition stage writes, as the kernel shows it.
        let write = |shift: u64| {
            let mut mbr = vec![0u8; 512];
            for (slot, p) in d.parts.iter().enumerate() {
                let (start, n) = ((p.start_lba + shift) as u32, p.sectors as u32);
                parttable::build::mbr_entry(&mut mbr, slot, 0, 0x83, start, n);
            }
            mbr[510..512].copy_from_slice(&[0x55, 0xaa]);
            t.file("/dev/vdb", &mbr);
            // (Haiku's raw node, the disk's size, for the heads.)
            t.file("/dev/disk/vdb/raw", &mbr);
            std::fs::OpenOptions::new().write(true).open(t.p("/dev/disk/vdb/raw")).unwrap().set_len(d.size_bytes).unwrap();
            for p in &d.parts {
                let b = format!("/sys/block/vdb/vdb{}", p.number);
                t.file(&format!("{b}/dev"), format!("253:{}\n", 16 + p.number))
                    .file(&format!("{b}/partition"), format!("{}\n", p.number))
                    .file(&format!("{b}/start"), format!("{}\n", p.start_lba + shift))
                    .file(&format!("{b}/size"), format!("{}\n", p.sectors))
                    .dir(&format!("{b}/holders"))
                    .file(&format!("/dev/vdb{}", p.number), "");
            }
        };
        write(0);
        let s = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
        let o = opts(&["--map", "vda=vdb"]);
        let sy = scan(&s, &o, &[]);
        let tg = sy.disk("vdb").unwrap();
        let ours = layout_uuids(&l);
        assert!(partition_done(d, tg), "{:?} {:?}", tg.table, tg.parts);
        assert!(!tg.is_ours(d, &ours), "a signature of 0 is no identity");
        let codes = |recorded: bool| {
            let mut m = Mapping::default();
            check_target(d, tg, &o, &ours, false, recorded, false, None, true, &mut m, &s);
            m.problems.iter().map(|p| p.code).collect::<Vec<_>>()
        };
        assert!(codes(false).contains(&C::NotBlank));
        assert!(!codes(true).contains(&C::NotBlank), "{:?}", codes(true));
        let id = |c: &str| crate::sys::BootId::parse(&c.repeat(32)).unwrap();
        let (boot, after) = (id("a"), id("b"));
        let later = Some(&after);
        let ours_at = |b: Option<&crate::sys::BootId>| recorded_ours(Some(Haiku), b, &l, d, tg, &s);
        // No record yet: not ours, on Haiku too.
        assert!(!ours_at(later));
        // The record the partition stage writes: not enough alone.
        let m = map(&l, &o, &sy, &s);
        let (path, rec) = m.records.iter().find(|(p, _)| p.ends_with("/vdb")).unwrap();
        t.file(path, rec.as_str());
        assert!(!ours_at(later), "no restart mark");
        // The restart mark the stage ends with: what the partitions began
        // with then, as now.
        let heads = partition_heads(rec, "vdb", d.sector_size, &s).unwrap();
        let mark = |l: &Layout, b: &crate::sys::BootId, h: &str| {
            let hs: Vec<(String, String)> = (!h.is_empty()).then(|| ("vdb".to_string(), h.to_string())).into_iter().collect();
            crate::load::status::restart_mark_text(l, &m, b, None, &hs)
        };
        let began = crate::load::status::format_began_marker();
        t.file(&crate::load::status::restart_marker(), mark(&l, &boot, &heads));
        assert!(ours_at(later));
        // A format stage that began after the restart and wrote nothing
        // yet (a failure at its first step), then another restart: the
        // partitions begin as the partition stage left them, ours.
        t.file(&began, mark(&l, &boot, ""));
        assert!(ours_at(later));
        std::fs::remove_file(t.p(&began)).unwrap();
        // Another disk of the size under vdb, with the same table and
        // something in a partition (the source's own, its data): not ours.
        let p1 = d.parts[0].start_lba * d.sector_size;
        let raw = t.p("/dev/disk/vdb/raw");
        let patch = |b: &[u8]| {
            use std::io::{Seek, SeekFrom, Write};
            let mut f = std::fs::OpenOptions::new().write(true).open(&raw).unwrap();
            f.seek(SeekFrom::Start(p1 + 1024)).unwrap();
            f.write_all(b).unwrap();
        };
        patch(b"BFS1 the old system's");
        let old = partition_heads(rec, "vdb", d.sector_size, &s).unwrap();
        assert_ne!(old, heads);
        assert!(!ours_at(later));
        // Once a format stage onto it began, what's there is format's: ours
        // in the boot format began in (T's node can't have moved since)...
        t.file(&began, mark(&l, &boot, ""));
        assert!(ours_at(Some(&boot)));
        // ...but not after a restart (another boot), nor where the boot is
        // unknown: the format.began of a format that didn't end says
        // nothing of the disk now under vdb (review of e83e39e6, high).
        assert!(!ours_at(later));
        assert!(!ours_at(None));
        // An older bko-holt's format.began, its boot by the clock (`boot
        // SECS`): it names no boot, so not ours in any (a clock set back
        // to the same time each boot made a restart look like none).
        let old_began = mark(&l, &boot, "").replace(&format!("boot_id {}", boot.as_str()), "boot 1800000000");
        assert!(old_began.contains("\nboot 1800000000\n"), "{old_began}");
        t.file(&began, old_began.as_str());
        assert!(!ours_at(Some(&boot)));
        assert!(!ours_at(later));
        t.file(&began, mark(&l, &boot, ""));
        // Another layout's format.began: not ours in that boot either.
        let other = {
            assert!(text.contains(r#""hostname": "deb13""#));
            Layout::from_json(crate::json::parse(&text.replacen(r#""hostname": "deb13""#, r#""hostname": "other""#, 1)).unwrap()).unwrap()
        };
        t.file(&began, mark(&other, &boot, ""));
        assert!(!ours_at(Some(&boot)));
        // A format that ended: what it made on vdb (here the patched bytes)
        // ties it to the disk after a restart, while vdb begins with that.
        t.file(&began, mark(&l, &boot, &old));
        assert!(ours_at(later));
        patch(b"BFS1 another system's");
        assert!(!ours_at(later), "not what format made, nor what partition left");
        assert!(ours_at(Some(&boot)));
        t.file(&began, mark(&other, &boot, &old));
        patch(b"BFS1 the old system's");
        assert!(!ours_at(later), "another layout's heads");
        std::fs::remove_file(t.p(&began)).unwrap();
        patch(&[0u8; 21]);
        assert!(ours_at(later));
        // The restart mark another layout's (an earlier restore's): not ours.
        t.file(&crate::load::status::restart_marker(), mark(&other, &boot, &heads));
        assert!(!ours_at(later));
        t.file(&crate::load::status::restart_marker(), mark(&l, &boot, &heads));
        assert!(ours_at(later));
        // Linux and the BSDs: refusals as before.
        assert!(!recorded_ours(None, later, &l, d, tg, &s));
        assert!(!recorded_ours(Some(crate::other::Family::FreeBsd), later, &l, d, tg, &s));
        // Another table on it (the partitions moved): the record isn't it.
        write(2048);
        let sy = scan(&s, &o, &[]);
        let tg = sy.disk("vdb").unwrap();
        assert!(!partition_done(d, tg));
        assert!(!recorded_ours(Some(Haiku), later, &l, d, tg, &s));
    }

    /// The disk holding the repository on Haiku (RT14, haiku6): its
    /// partition mounted at /tmp/bko-repo, as df names it, is refused as
    /// `backup_drive`; the blank target beside it isn't, and nor is the
    /// disk under the stick's /boot as the backup's.  Read as Linux reads
    /// paths (the bug), nothing names it: Linux's refusals are as before.
    #[test]
    fn haiku_the_disk_holding_the_repository_is_refused() {
        use crate::load::codes::RefusalCode as R;
        use crate::other::Family::Haiku;
        let t = tree();
        let s = sys(&t);
        let disk = |name: &str, parts: &[&str]| TargetDisk {
            b: BlockDev {
                name: name.into(),
                size_bytes: 17_179_869_184,
                logical_block_size: 512,
                physical_block_size: 512,
                ..BlockDev::default()
            },
            parts: parts
                .iter()
                .map(|p| BlockDev {
                    name: (*p).into(),
                    kind: Kind::Partition,
                    parent: Some(name.into()),
                    ..BlockDev::default()
                })
                .collect(),
            table: None,
            signatures: vec![],
            uuids: vec![],
            in_use: vec![],
            hard_use: vec![],
            boot_medium: false,
            holds_root: false,
            use_unknown: None,
            unread: None,
            mounted: vec![],
        };
        let mount = |source: &str, target: &str| Mount {
            source: source.into(),
            target: target.into(),
            fstype: "bfs".into(),
            ..Default::default()
        };
        let with_repo = |dev: &str| System {
            disks: vec![disk("scsi_2_1_0", &[]), disk("scsi_2_3_0", &["scsi_2_3_0_0"]), disk("virtual_virtio_block_0", &["virtual_virtio_block_0_0"])],
            mounts: vec![mount("/dev/disk/scsi/2/0/0/0", "/boot"), mount(dev, "/tmp/bko-repo")],
            pools: vec![],
            pvs: vec![],
            devs: vec![],
            swaps: vec![],
        };
        let system = with_repo("/dev/disk/scsi/2/3/0/0");
        let l = layout();
        let o = opts(&["--repo", "/tmp/bko-repo/home/repo"]);
        let code = |fam: Option<crate::other::Family>, sy: &System, name: &str| {
            refusal_on(fam, &l, &o, sy, &s, sy.disk(name).unwrap()).map(|(c, _)| c)
        };
        assert_eq!(code(Some(Haiku), &system, "scsi_2_3_0"), Some(R::BackupDrive));
        let (_, why) = refusal_on(Some(Haiku), &l, &o, &system, &s, system.disk("scsi_2_3_0").unwrap()).unwrap();
        assert!(why.contains("holds /tmp/bko-repo, where the repository /tmp/bko-repo/home/repo is"), "{why}");
        assert_eq!(code(Some(Haiku), &system, "scsi_2_1_0"), None);
        // The same repository on a virtio-blk disk, and on a disk with no
        // table (its BFS on the raw device).
        let sy = with_repo("/dev/disk/virtual/virtio_block/0/0");
        assert_eq!(code(Some(Haiku), &sy, "virtual_virtio_block_0"), Some(R::BackupDrive));
        assert_eq!(code(Some(Haiku), &sy, "scsi_2_3_0"), None);
        let sy = with_repo("/dev/disk/scsi/2/1/0/raw");
        assert_eq!(code(Some(Haiku), &sy, "scsi_2_1_0"), Some(R::BackupDrive));
        assert_eq!(code(Some(Haiku), &sy, "scsi_2_3_0"), None);
        // Any partition's node of the disk, a logical one's (1_0, 0_1)
        // too: the disk's directory tells it, whatever the scan has for it
        // (the review of 602cbef6).  Linux's reading as before.
        for dev in ["/dev/disk/scsi/2/3/0/1_0", "/dev/disk/scsi/2/3/0/0_1", "/dev/disk/scsi/2/3/0/2"] {
            let sy = with_repo(dev);
            assert_eq!(code(Some(Haiku), &sy, "scsi_2_3_0"), Some(R::BackupDrive), "{dev}");
            assert_eq!(code(Some(Haiku), &sy, "scsi_2_1_0"), None, "{dev}");
            assert_eq!(code(Some(Haiku), &sy, "virtual_virtio_block_0"), None, "{dev}");
            assert_eq!(code(None, &sy, "scsi_2_3_0"), None, "{dev}");
        }
        assert!(haiku_node_of("virtual_virtio_block_0", "/dev/disk/virtual/virtio_block/0/raw"));
        assert!(haiku_node_of("virtual_virtio_block_0", "/dev/disk/virtual/virtio_block/0/3"));
        for (disk, spec) in [
            ("scsi_2_3", "/dev/disk/scsi/2/3/0/0"),
            ("scsi_2_3_0", "/dev/disk/scsi/2/3/01/0"),
            ("scsi_2_3_0", "/dev/disk/scsi/2/3/0"),
            ("scsi_2_3_0", "/dev/disk/scsi/2/3/0/"),
            ("scsi_2_3_0", "/dev/disk/scsi/2/3/0/0_"),
            ("virtual_virtio_block_0", "/dev/disk/virtual/virtio_block/0/x"),
        ] {
            assert!(!haiku_node_of(disk, spec), "{disk} {spec}");
        }
        // A repository on the stick's /boot (where the scan says / is) is
        // no other disk's.
        let o2 = opts(&["--repo", "/boot/home/repo"]);
        assert_eq!(refusal_on(Some(Haiku), &l, &o2, &system, &s, system.disk("scsi_2_3_0").unwrap()).map(|(c, _)| c), None);
        // Linux's reading of the same paths names no disk: as before.
        assert_eq!(code(None, &system, "scsi_2_3_0"), None);
        // haiku6 (rt17a): /tmp is a link to /boot/system/cache/tmp, and df
        // names the volume mounted at /tmp/bko-repo by that real path.
        t.file("/boot/system/cache/tmp/bko-repo/home/repo/config", "")
            .symlink("/tmp", "boot/system/cache/tmp");
        let s = sys(&t);
        let real = with_repo("/dev/disk/scsi/2/3/0/0");
        let real = System {
            mounts: vec![real.mounts[0].clone(), mount("/dev/disk/scsi/2/3/0/0", "/boot/system/cache/tmp/bko-repo")],
            ..real
        };
        assert_eq!(real_path(&s, "/tmp/bko-repo/home/repo").as_deref(), Some("/boot/system/cache/tmp/bko-repo/home/repo"));
        assert_eq!(real_path(&s, "/tmp/bko-repo/not/made").as_deref(), Some("/boot/system/cache/tmp/bko-repo/not/made"));
        let got = refusal_on(Some(Haiku), &l, &o, &real, &s, real.disk("scsi_2_3_0").unwrap());
        assert_eq!(got.as_ref().map(|g| g.0), Some(R::BackupDrive), "{got:?}");
        assert!(got.unwrap().1.contains("holds /boot/system/cache/tmp/bko-repo, where the repository /tmp/bko-repo/home/repo is"));
        assert_eq!(refusal_on(Some(Haiku), &l, &o, &real, &s, real.disk("scsi_2_1_0").unwrap()).map(|g| g.0), None);
        // Elsewhere the path is taken as given, as before.
        assert_eq!(refusal_on(None, &l, &o, &real, &s, real.disk("scsi_2_3_0").unwrap()).map(|g| g.0), None);
    }

    /// A target a few sectors smaller read "16 GiB < 16 GiB", and one for
    /// FreeBSD was sent to --fit-largest, which fit.rs refuses there.
    #[test]
    fn a_smaller_target_is_told_what_can_be_done() {
        let t = tree();
        t.disk("vde", "253:64", &[], 512)
            .file("/sys/block/vde/size", "33554424\n");
        let s = sys(&t);
        let says = |l: &Layout| {
            let o = opts(&["--map", "vda=vde"]);
            map(l, &o, &scan(&s, &o, &[]), &s).problems[0].text.clone()
        };
        let mut l = Layout::from_json(crate::json::parse(&sample::bios_mbr()).unwrap()).unwrap();
        let less = "vda -> /dev/vde: the target is smaller (17179865088 bytes < 17179869184 bytes); version 1 needs the same size or bigger";
        assert_eq!(says(&l), format!("{less}, or --fit-largest PCT to fit the layout to it"));
        l.v.at_mut(&["os"]).unwrap().put("family", "freebsd");
        assert_eq!(says(&l), less);
    }

    /// OG4 C-LOAD (4Kn): a source of 4096-byte logical sectors goes onto a
    /// 4Kn target of its size with no sector-size problem; onto a 512-byte
    /// one it is refused with `sector_size`, its figures the other way
    /// round from the 512-onto-4096 case of `problems_carry_their_codes`.
    #[test]
    fn a_4kn_source_onto_a_4kn_target_is_accepted() {
        use crate::load::codes::ProblemCode as C;
        let t = tree();
        // 33554432 512-byte units (sysfs's size is in them whatever the
        // logical sector): 16 GiB, the source's size.
        t.disk("vde", "253:64", &[], 4096)
            .file("/sys/block/vde/size", "33554432\n");
        let s = sys(&t);
        let text = sample::bios_mbr()
            .replacen(
                r#""logical_sector_size": 512"#,
                r#""logical_sector_size": 4096"#,
                1,
            )
            .replacen(
                r#""type": "dos", "sector_size": 512"#,
                r#""type": "dos", "sector_size": 4096"#,
                1,
            );
        let l = Layout::from_json(crate::json::parse(&text).unwrap()).unwrap();
        assert_eq!(l.disks[0].sector_size, 4096);
        let m = |a: &[&str]| {
            let o = opts(a);
            map(&l, &o, &scan(&s, &o, &[]), &s)
        };
        let ok = m(&["--map", "vda=vde"]);
        assert_eq!(ok.pairs, vec![("vda".to_string(), "vde".to_string())]);
        assert!(
            ok.problems.iter().all(|p| p.code != C::SectorSize),
            "{:?}",
            ok.problems
        );
        assert!(ok.problems.is_empty(), "{:?}", ok.problems);
        let bad = m(&["--map", "vda=vdb"]);
        let p: Vec<_> = bad
            .problems
            .iter()
            .filter(|p| p.code == C::SectorSize)
            .collect();
        assert_eq!(p.len(), 1, "{:?}", bad.problems);
        assert_eq!(
            p[0].text,
            "vda -> /dev/vdb: logical sector size 512 here, 4096 on the source; version 1 needs them equal"
        );
    }

    /// Every problem and note `map_disks`, `check_target`, `release_holders` and
    /// prepare code: the code, the subject fields, and the text as before.
    #[test]
    fn problems_carry_their_codes() {
        use crate::load::codes::{NoteCode, ProblemCode as C};
        let t = tree();
        let s = sys(&t);
        let m = |a: &[&str]| {
            let o = opts(a);
            map(&layout(), &o, &scan(&s, &o, &[]), &s)
        };
        let one = |m: &Mapping, code: C| -> Problem {
            let p: Vec<&Problem> = m.problems.iter().filter(|p| p.code == code).collect();
            assert_eq!(
                p.len(),
                1,
                "{code:?} in {:?}",
                m.problems
                    .iter()
                    .map(|p| (p.code, p.text.clone()))
                    .collect::<Vec<_>>()
            );
            p[0].clone()
        };
        let f = |p: &Problem, k: &str| {
            p.field(k)
                .map(crate::json::Value::compact)
                .unwrap_or_default()
        };
        let p = one(&m(&[]), C::NotMapped);
        assert!(
            p.starts_with("source disk vda (16 GiB) has no target: give --map vda=DISK"),
            "{p}"
        );
        assert_eq!(p.str_field("disk"), Some("vda"));
        let p = one(&m(&["--map", "vda=vdc"]), C::TargetTooSmall);
        assert_eq!(
            p.text,
            "vda -> /dev/vdc: the target is smaller (8 GiB < 16 GiB); version 1 needs the same size or bigger, or --fit-largest PCT to fit the layout to it"
        );
        // (Not for another system's, whose fit fit.rs refuses: bsd-night U.)
        let mut l = layout();
        let family = crate::json::parse(r#"{"family": "freebsd"}"#).unwrap();
        l.v.put("os", family);
        let o = opts(&["--map", "vda=vdc"]);
        let said = one(&map(&l, &o, &scan(&s, &o, &[]), &s), C::TargetTooSmall).text;
        assert!(said.ends_with("version 1 needs the same size or bigger"), "{said}");
        assert_eq!(
            (p.str_field("disk"), p.str_field("target")),
            (Some("vda"), Some("vdc"))
        );
        assert_eq!(
            (f(&p, "target_bytes"), f(&p, "source_bytes")),
            ((8u64 << 30).to_string(), (16u64 << 30).to_string())
        );
        let p = one(&m(&["--map", "vda=sda", "--erase", "sda"]), C::BootDisk);
        assert_eq!(
            p.text,
            "vda -> /dev/sda: /dev/sda is the disk this system booted from; never a target"
        );
        let p = one(&m(&["--map", "vdz=vdb"]), C::MapUnknownSource);
        assert_eq!(
            (p.text.as_str(), p.str_field("disk")),
            (
                "--map vdz=...: the layout has no disk vdz (it has vda)",
                Some("vdz")
            )
        );
        let p = one(&m(&["--map", "vda=vdq"]), C::NoSuchDisk);
        assert_eq!(
            (p.text.as_str(), p.str_field("disk"), p.str_field("target")),
            (
                "--map vda=vdq: no whole disk vdq here",
                Some("vda"),
                Some("vdq")
            )
        );
        let p = one(
            &m(&["--map", "vda=vdb", "--erase", "vdc"]),
            C::EraseNotTarget,
        );
        assert_eq!(
            (p.text.as_str(), p.str_field("target")),
            (
                "--erase vdc: that isn't a target of this layout, so it isn't erased",
                Some("vdc")
            )
        );
        // A path: the text as given, the target its disk's name.
        let p = one(
            &m(&["--map", "vda=vdb", "--erase", "/dev/vdc"]),
            C::EraseNotTarget,
        );
        assert_eq!(
            (p.text.as_str(), p.str_field("target")),
            (
                "--erase /dev/vdc: that isn't a target of this layout, so it isn't erased",
                Some("vdc")
            )
        );
        // The rescue system's /, a 4 KiB-sector disk, a read-only one, a
        // bigger one and one with someone else's table.
        t.disk("vde", "253:64", &[], 4096).file(
            "/sys/block/vde/size",
            format!(
                "{}
",
                33_554_432
            ),
        );
        t.disk("vdf", "253:80", &[], 512)
            .file(
                "/sys/block/vdf/size",
                format!(
                    "{}
",
                    33_554_432
                ),
            )
            .file(
                "/sys/block/vdf/ro",
                "1
",
            );
        t.disk("vdg", "253:96", &[], 512).file(
            "/sys/block/vdg/size",
            format!(
                "{}
",
                2 * 33_554_432
            ),
        );
        let mut other = vec![0u8; 1 << 20];
        other[440..444].copy_from_slice(&0xdead_beef_u32.to_le_bytes());
        other[446 + 4] = 0x83;
        other[446 + 8..446 + 12].copy_from_slice(&2048u32.to_le_bytes());
        other[446 + 12..446 + 16].copy_from_slice(&1024u32.to_le_bytes());
        other[510] = 0x55;
        other[511] = 0xaa;
        t.disk("vdh", "253:112", &other, 512).file(
            "/sys/block/vdh/size",
            format!(
                "{}
",
                33_554_432
            ),
        );
        t.disk("vdi", "253:128", &[], 512).file(
            "/sys/block/vdi/size",
            format!(
                "{}
",
                33_554_432
            ),
        );
        t.file(
            "/proc/self/mountinfo",
            "30 1 253:128 / / rw - ext4 /dev/vdi rw
",
        );
        let s = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
        let m = |a: &[&str]| {
            let o = opts(a);
            map(&layout(), &o, &scan(&s, &o, &[]), &s)
        };
        let p = one(&m(&["--map", "vda=vde"]), C::SectorSize);
        assert_eq!(
            p.text,
            "vda -> /dev/vde: logical sector size 4096 here, 512 on the source; version 1 needs them equal"
        );
        assert_eq!(
            (f(&p, "here"), f(&p, "source")),
            ("4096".to_string(), "512".to_string())
        );
        assert_eq!(
            one(&m(&["--map", "vda=vdf"]), C::ReadOnly).text,
            "vda -> /dev/vdf: the target is read-only"
        );
        let p = one(&m(&["--map", "vda=vdh"]), C::NotBlank);
        assert!(
            p.text
                .starts_with("vda -> /dev/vdh: the target isn't blank ("),
            "{p}"
        );
        assert!(
            p.text.ends_with("); give --erase /dev/vdh to wipe it"),
            "{p}"
        );
        assert_eq!(p.str_field("target"), Some("vdh"));
        assert!(
            p.field("contents")
                .and_then(crate::json::Value::as_array)
                .is_some()
        );
        assert!(
            m(&["--map", "vda=vdh", "--erase", "vdh"])
                .problems
                .iter()
                .all(|p| p.code != C::NotBlank)
        );
        assert_eq!(
            one(&m(&["--map", "vda=vdi", "--erase", "vdi"]), C::RunningRoot).text,
            "vda -> /dev/vdi: /dev/vdi holds the running system's /; never a target"
        );
        let big = m(&["--map", "vda=vdg"]);
        assert!(big.problems.is_empty(), "{:?}", big.problems);
        let n = big
            .notes
            .iter()
            .find(|n| n.code == NoteCode::TargetBigger)
            .unwrap();
        assert_eq!(
            n.text,
            "vda -> /dev/vdg: the target is bigger; the extra 16 GiB stays unused"
        );
        assert_eq!(
            (
                n.str_field("disk"),
                n.str_field("target"),
                n.field("bytes").and_then(crate::json::Value::as_u64)
            ),
            (Some("vda"), Some("vdg"), Some(16 << 30))
        );
        // The source empty, a note of its own.
        let empty = sample::bios_mbr().replacen(r#""disks": ["#, r#""disks": [{"name": "vdy", "kind": "disk", "size_bytes": 1048576, "logical_sector_size": 512, "partition_table": null, "partitions": [], "content": null},"#, 1);
        let el = Layout::from_json(crate::json::parse(&empty).unwrap()).unwrap();
        let o = opts(&["--map", "vda=vdb"]);
        let em = map(&el, &o, &scan(&s, &o, &[]), &s);
        let n = em
            .notes
            .iter()
            .find(|n| n.contains("holds nothing"))
            .unwrap_or_else(|| panic!("{:?}", em.notes));
        assert_eq!(
            (n.code, n.str_field("disk")),
            (NoteCode::SourceEmpty, Some("vdy"))
        );
        // --fit-largest past its percentage: fit's own code, through prepare.
        let o = opts(&["--map", "vda=vdc", "--fit-largest", "50"]);
        let l = layout();
        let pr = prepare(&l, &o, &s);
        let p = pr
            .mapping
            .problems
            .iter()
            .find(|p| p.code == C::FitOverPct)
            .unwrap_or_else(|| panic!("{:?}", pr.mapping.problems));
        assert!(
            p.text.contains("more than 50%")
                && p.text.starts_with("vda -> /dev/vdc: --fit-largest 50%: "),
            "{p}"
        );
        assert_eq!(
            (
                p.str_field("disk"),
                p.str_field("target"),
                p.field("given_pct").and_then(crate::json::Value::as_u64)
            ),
            (Some("vda"), Some("vdc"), Some(50))
        );
        assert!(
            p.field("needed_pct")
                .and_then(crate::json::Value::as_u64)
                .is_some_and(|n| n > 50)
        );
    }

    /// The held, unreleasable, in-use and release codes, on the old vg0.
    #[test]
    fn held_targets_carry_their_codes() {
        use crate::load::codes::{NoteCode, ProblemCode as C};
        let t = tree();
        old_vg0(&t);
        let s = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
        let m = |a: &[&str]| {
            let o = opts(a);
            map(&layout(), &o, &scan(&s, &o, &[]), &s)
        };
        let held = m(&["--map", "vda=vdb"]);
        let p = held.problems.iter().find(|p| p.code == C::Held).unwrap();
        assert_eq!(
            p.text,
            "vda -> /dev/vdb: the target is held (vdb2 is held by dm-0, dm-1); give --erase /dev/vdb to let go of what holds it and wipe it"
        );
        assert_eq!(
            p.field("uses").map(crate::json::Value::compact).as_deref(),
            Some(r#"["vdb2 is held by dm-0, dm-1"]"#)
        );
        let m2 = m(&["--map", "vda=vdb", "--erase", "/dev/vdb"]);
        let n = m2
            .notes
            .iter()
            .find(|n| n.code == NoteCode::Release)
            .unwrap();
        assert_eq!(
            n.text,
            "--erase /dev/vdb: volume group vg0 deactivated (dm-0 (vg0-root), dm-1 (vg0-swap)) before it's wiped"
        );
        assert_eq!(
            n.field("targets")
                .map(crate::json::Value::compact)
                .as_deref(),
            Some(r#"["vdb"]"#)
        );
        t.file(
            "/proc/swaps",
            "Filename	Type	Size	Used	Priority
/dev/dm-1                               partition	1048572	0	-2
",
        );
        let m3 = m(&["--map", "vda=vdb", "--erase", "/dev/vdb"]);
        let p = m3
            .problems
            .iter()
            .find(|p| p.code == C::HeldUnreleasable)
            .unwrap_or_else(|| panic!("{:?}", m3.problems));
        assert_eq!(
            p.text,
            "vda -> /dev/vdb: the target is held, and what holds it can't be let go: dm-1 (vg0-swap) is in use as swap; refused even with --erase"
        );
        assert_eq!(
            (
                p.str_field("disk"),
                p.str_field("target"),
                p.str_field("why")
            ),
            (
                Some("vda"),
                Some("vdb"),
                Some("dm-1 (vg0-swap) is in use as swap")
            )
        );
        t.file(
            "/proc/swaps",
            "Filename	Type	Size	Used	Priority
",
        );
        t.file(
            "/proc/self/mountinfo",
            "30 1 253:18 / /mnt/old rw - ext4 /dev/vdb2 rw
",
        );
        let m4 = m(&["--map", "vda=vdb", "--erase", "/dev/vdb"]);
        let p = m4
            .problems
            .iter()
            .find(|p| p.code == C::InUse)
            .unwrap_or_else(|| panic!("{:?}", m4.problems));
        assert!(p.text.ends_with("refused even with --erase"), "{p}");
        assert!(p.field("uses").is_some());
    }

    #[test]
    fn a_same_named_volume_group_elsewhere_is_refused() {
        let t = tree();
        // vdd: a whole-disk PV of the volume group vg0.
        t.disk(
            "vdd",
            "253:48",
            &crate::probe::lvm::sample::pv(512, 1 << 20),
            512,
        );
        // Privileged: scan reads the devices.
        let s = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
        let with = |vg: &str| {
            let j = sample::bios_mbr().replace(
                r#""lvm": {"volume_groups": []}"#,
                &format!(r#""lvm": {{"volume_groups": [{{"name": "{vg}"}}]}}"#),
            );
            assert_ne!(j, sample::bios_mbr());
            Layout::from_json(crate::json::parse(&j).unwrap()).unwrap()
        };
        let o = opts(&["--map", "vda=vdb"]);
        let system = scan(&s, &o, &[]);
        assert_eq!(
            system.pvs,
            vec![HostPv {
                dev: "vdd".into(),
                uuid: "Hc7n2m-aaaa-bbbb-cccc-dddd-eeee-ffffff".into(),
                vg: "vg0".into(),
                vg_uuid: "Yb3kFa-0Pz1-AbCd-EfGh-IjKl-MnOp-QrStUv".into(),
                disks: vec!["vdd".into()]
            }],
            "vdd: {:?}",
            system.disk("vdd").map(|d| &d.signatures)
        );
        let vm = map(&with("vg0"), &o, &system, &s);
        let dup = vm
            .problems
            .iter()
            .find(|p| p.code == ProblemCode::DuplicateVg)
            .unwrap();
        assert_eq!(
            (dup.str_field("vg"), dup.str_field("dev")),
            (Some("vg0"), Some("vdd"))
        );
        let p = vm.problems.join("\n");
        assert!(
            p.contains("a volume group named vg0 is on vdd (vdd), which isn't a target"),
            "{p}"
        );
        assert!(map(&with("ubuntu-vg"), &o, &system, &s).problems.is_empty());
        // Renamed, but with the same UUIDs (vgrename keeps them).
        let ids = |vg: &str, id: &str, pv: &str| {
            let j = sample::bios_mbr().replace(
                r#""lvm": {"volume_groups": []}"#,
                &format!(r#""lvm": {{"volume_groups": [{{"name": "{vg}", "id": "{id}", "physical_volumes": [{{"id": "{pv}"}}]}}]}}"#),
            );
            Layout::from_json(crate::json::parse(&j).unwrap()).unwrap()
        };
        let p = map(
            &ids("ubuntu-vg", "Yb3kFa-0Pz1-AbCd-EfGh-IjKl-MnOp-QrStUv", "x"),
            &o,
            &system,
            &s,
        )
        .problems
        .join("\n");
        assert!(
            p.contains("volume group ubuntu-vg's UUID (as vg0) is on vdd"),
            "{p}"
        );
        let p = map(
            &ids("ubuntu-vg", "y", "Hc7n2m-aaaa-bbbb-cccc-dddd-eeee-ffffff"),
            &o,
            &system,
            &s,
        )
        .problems
        .join("\n");
        assert!(
            p.contains("the UUID of one of ubuntu-vg's PVs (in vg0) is on vdd"),
            "{p}"
        );
        assert!(
            map(&ids("ubuntu-vg", "y", "z"), &o, &system, &s)
                .problems
                .is_empty()
        );
        // On a target, it's the old system's, which load replaces.
        let o = opts(&["--map", "vda=vdd", "--erase", "vdd"]);
        let p = map(&with("vg0"), &o, &scan(&s, &o, &[]), &s)
            .problems
            .join("\n");
        assert!(!p.contains("volume group named"), "{p}");
    }

    /// The old vg0 on vdb2, its root (dm-0, 252:0) and swap (dm-1) LVs
    /// active: what the rescue system's LVM autoactivated at boot.
    fn old_vg0(t: &Tree) {
        let vg = "Yb3kFa0Pz1AbCdEfGhIjKlMnOpQrStUv";
        t.partition("vdb", "vdb2", "253:18", 2, 4096, 65536, &[]);
        t.file("/dev/vdb2", crate::probe::lvm::sample::pv(512, 1 << 20));
        for (i, lv) in ["root", "swap"].iter().enumerate() {
            let dm = format!("dm-{i}");
            t.file(&format!("/sys/block/vdb/vdb2/holders/{dm}"), "");
            t.disk(&dm, &format!("252:{i}"), &vec![0u8; 65536], 512)
                .file(&format!("/sys/block/{dm}/dm/name"), format!("vg0-{lv}\n"))
                .file(
                    &format!("/sys/block/{dm}/dm/uuid"),
                    format!("LVM-{vg}{}\n", i.to_string().repeat(32)),
                )
                .file(&format!("/sys/block/{dm}/slaves/vdb2"), "");
        }
    }

    /// `BackShot2`'s leftovers L3: the rescue system autoactivated the old
    /// vg0 (root and swap LVs on vdb2) at boot.  Without --erase the target
    /// is refused as before; with it, vg0 is deactivated (LVM seeing vdb2
    /// only) before the partition stage's wipefs; a swap LV refuses it.
    #[test]
    fn a_held_target_is_let_go_of_with_erase_only() {
        let t = tree();
        old_vg0(&t);
        let s = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
        let o = opts(&["--map", "vda=vdb"]);
        let m = map(&layout(), &o, &scan(&s, &o, &[]), &s);
        let p = m.problems.join("\n");
        assert!(p.contains("vda -> /dev/vdb: the target is held (vdb2 is held by dm-0, dm-1); give --erase /dev/vdb to let go of what holds it and wipe it"), "{p}");
        assert!(m.release.is_empty());

        let o = opts(&["--map", "vda=vdb", "--erase", "/dev/vdb"]);
        let m = map(&layout(), &o, &scan(&s, &o, &[]), &s);
        assert!(m.problems.is_empty(), "{:?}", m.problems);
        assert_eq!(m.release.len(), 1);
        assert_eq!(
            m.release[0].action,
            super::super::release::Action::Lvm {
                vg: "vg0".into(),
                pvs: vec!["/dev/vdb2".into()]
            }
        );
        assert!(m.notes.iter().any(|n| n == "--erase /dev/vdb: volume group vg0 deactivated (dm-0 (vg0-root), dm-1 (vg0-swap)) before it's wiped"), "{:?}", m.notes);
        let b = super::super::commands::build(&layout(), &o, &m);
        let text: String = b
            .stage(Stage::Partition)
            .iter()
            .map(super::super::commands::Cmd::shell)
            .collect();
        let at = |x: &str| {
            text.find(x)
                .unwrap_or_else(|| panic!("no {x:?} in\n{text}"))
        };
        assert!(
            at("# volume group vg0 deactivated (dm-0 (vg0-root), dm-1 (vg0-swap))\n")
                < at("vgchange --devicesfile '' --devices /dev/vdb2 --activate n vg0"),
            "{text}"
        );
        assert!(
            text.starts_with("# --erase /dev/vdb: what this system started on it"),
            "{text}"
        );
        assert!(
            at("vgchange --devicesfile") < at("O_EXCL\nudevadm settle\n"),
            "{text}"
        );
        assert!(
            at("O_EXCL\nudevadm settle\n") < at("wipefs --all /dev/vdb\n"),
            "{text}"
        );

        // The swap LV in use: refused even with --erase, and nothing let go.
        t.file("/proc/swaps", "Filename\tType\tSize\tUsed\tPriority\n/dev/dm-1                               partition\t1048572\t0\t-2\n");
        let m = map(&layout(), &o, &scan(&s, &o, &[]), &s);
        let p = m.problems.join("\n");
        assert!(p.contains("vda -> /dev/vdb: the target is held, and what holds it can't be let go: dm-1 (vg0-swap) is in use as swap; refused even with --erase"), "{p}");
        assert!(m.release.is_empty());
        // A partition mounted: refused as before, --erase or not.
        t.file("/proc/swaps", "Filename\tType\tSize\tUsed\tPriority\n");
        t.file(
            "/proc/self/mountinfo",
            "30 1 253:18 / /mnt/old rw - ext4 /dev/vdb2 rw\n",
        );
        let p = map(&layout(), &o, &scan(&s, &o, &[]), &s)
            .problems
            .join("\n");
        assert!(p.contains("the target is in use (vdb2 is mounted at /mnt/old; vdb2 is held by dm-0, dm-1); refused even with --erase"), "{p}");
        // Mounted through a loop device, as bko-store looks for backups.
        t.disk("loop3", "7:3", &[0; 4096], 512)
            .file("/sys/block/loop3/loop/backing_file", "/dev/vdb2\n")
            .file(
                "/proc/self/mountinfo",
                "30 1 7:3 / /mnt/old ro - ext4 /dev/loop3 ro\n",
            );
        let through = map(&layout(), &o, &scan(&s, &o, &[]), &s);
        assert_eq!(through.problems.join("\n"), p);
        // A file of a mounted disk (casper's squashfs) is no disk's mount.
        t.file(
            "/sys/block/loop3/loop/backing_file",
            "/cdrom/casper/x.squashfs\n",
        );
        let m = map(&layout(), &o, &scan(&s, &o, &[]), &s);
        assert!(m.problems.is_empty(), "{:?}", m.problems);
    }

    /// A target bigger than its source is one for the whole plan, whatever
    /// refuses it first: held, in use, the running system's own, or a fit
    /// that can't be made (og2 review 2026-12-23).  Such a target was taken
    /// for one of the source's size, so a damaged dump's partition a sector
    /// past its last usable LBA, which the target's table takes, was called
    /// past that table's end too, and the partition stage's script was
    /// shown with the source's end.  On a target of the source's size, held
    /// or not, that problem is real, and stays.
    #[test]
    fn a_refused_target_that_is_bigger_is_planned_as_bigger() {
        // The corpus's arm64-grub-shim: vda 64 MiB, its GPT's last usable
        // LBA 131038, and vda2 here to sector 131039.
        let mut text = include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/corpus/arm64-grub-shim/src.json"
        ))
        .to_string();
        for (from, to) in [
            ("\"sectors\": 57311,", "\"sectors\": 57312,"),
            ("\"end_lba\": 131038,", "\"end_lba\": 131039,"),
            ("\"size_bytes\": 29343232,", "\"size_bytes\": 29343744,"),
        ] {
            assert_eq!(text.matches(from).count(), 1, "{from}");
            text = text.replace(from, to);
        }
        let l = Layout::from_json(crate::json::parse(&text).unwrap()).unwrap();
        // SECTORS of vdb and of sda (the boot medium); vdb2 held by dm-0
        // and dm-1 where HELD; mounts as MOUNTS gives them.
        let rescue = |sectors: u64, held: bool, mounts: &str| {
            let t = tree();
            for d in ["vdb", "sda"] {
                t.file(&format!("/sys/block/{d}/size"), format!("{sectors}\n"));
            }
            if held {
                old_vg0(&t);
            }
            t.file("/proc/self/mountinfo", mounts);
            t
        };
        // The problems, the source disks whose table ends where the target
        // does, and the script the partition stage has for vda.
        let plan = |t: &Tree, a: &[&str]| {
            let s = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
            let o = opts(a);
            let p = prepare(&l, &o, &s);
            let b = super::super::commands::build(&p.layout, &o, &p.mapping);
            let script = b
                .stage(Stage::Partition)
                .iter()
                .find(|c| c.argv.first().is_some_and(|x| x == "sfdisk") && c.stdin.is_some())
                .and_then(|c| c.stdin.clone())
                .unwrap_or_else(|| panic!("{a:?}: no sfdisk script"));
            (p.mapping.problems.clone(), p.mapping.bigger.clone(), script)
        };
        const SAME: u64 = 131_072;
        const MORE: u64 = SAME + 2048;
        let old = "30 1 253:18 / /mnt/old rw - ext4 /dev/vdb2 rw\n";
        let root = "30 1 253:16 / / rw - ext4 /dev/vdb rw\n";
        // What load does on the bigger target once nothing refuses it.
        let (none, bigger, script) = plan(&rescue(MORE, true, ""), &["--map", "vda=vdb", "--erase", "vdb"]);
        assert!(none.is_empty(), "{none:?}");
        assert_eq!(bigger, ["vda"]);
        assert!(!script.contains("last-lba"), "{script}");
        let cases: &[(&str, Tree, &[&str], ProblemCode)] = &[
            ("held", rescue(MORE, true, ""), &["--map", "vda=vdb"], ProblemCode::Held),
            ("mounted", rescue(MORE, true, old), &["--map", "vda=vdb", "--erase", "vdb"], ProblemCode::InUse),
            ("the running /", rescue(MORE, false, root), &["--map", "vda=vdb", "--erase", "vdb"], ProblemCode::RunningRoot),
            ("the boot medium", rescue(MORE, false, ""), &["--map", "vda=sda", "--erase", "sda"], ProblemCode::BootDisk),
            ("no LV to grow", rescue(MORE, false, ""), &["--map", "vda=vdb", "--fit", "vda=fill-lv"], ProblemCode::FitRefused),
        ];
        for (what, t, a, code) in cases {
            let (p, bigger, shown) = plan(t, a);
            assert_eq!(p.0.iter().map(|p| p.code).collect::<Vec<_>>(), [*code], "{what}: {p:?}");
            assert_eq!(bigger, ["vda"], "{what}");
            assert_eq!(
                shown.replace("/dev/sda", "/dev/vdb"),
                script,
                "{what}: not the script that would run"
            );
        }
        // The source's size: sfdisk would refuse the table there.
        for (held, code) in [(true, Some(ProblemCode::Held)), (false, None)] {
            let (p, bigger, shown) = plan(&rescue(SAME, held, ""), &["--map", "vda=vdb"]);
            let want: Vec<ProblemCode> = code.into_iter().chain([ProblemCode::LayoutInconsistent]).collect();
            assert_eq!(p.0.iter().map(|p| p.code).collect::<Vec<_>>(), want, "{p:?}");
            let last = p.0.last().unwrap();
            assert_eq!((last.str_field("disk"), last.str_field("dev")), (Some("vda"), Some("vda2")));
            assert!(
                last.contains("end past the last its GPT can use here (sector 131038, the dump's last usable LBA, which a target of the source's size keeps)"),
                "{last}"
            );
            assert!(bigger.is_empty() && shown.contains("last-lba: 131038\n"), "{bigger:?}\n{shown}");
        }
    }

    /// An MBR with the sample layout's signature and PARTS (slot, start,
    /// sectors).
    fn mbr(parts: &[(usize, u32, u32)]) -> Vec<u8> {
        let mut s = vec![0u8; 512];
        s[440..444].copy_from_slice(&0x1f2e_3d4cu32.to_le_bytes());
        for &(slot, start, n) in parts {
            parttable::build::mbr_entry(&mut s, slot, 0, 0x83, start, n);
        }
        s
    }

    /// The source's own disk (`BackShot1`'s case): its table carries the
    /// layout's identifier, so the target `is_ours`, and the rescue system
    /// autoactivated the old vg0 on it.  With --erase it's let go of as on
    /// any other disk, when the partition stage will run and what holds it
    /// isn't load's own; otherwise nothing changes.
    #[test]
    fn the_sources_own_disk_is_let_go_of_too() {
        let t = tree();
        old_vg0(&t);
        // The old table: the layout's signature, other partitions.
        t.file("/dev/vdb", mbr(&[(1, 4096, 65536)]));
        let s = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
        let l = layout();
        let run = |a: &[&str]| prepare(&l, &opts(a), &s).mapping;
        let lvm = super::super::release::Action::Lvm {
            vg: "vg0".into(),
            pvs: vec!["/dev/vdb2".into()],
        };
        let o = opts(&["--map", "vda=vdb"]);
        let system = scan(&s, &o, &[]);
        assert!(
            system
                .disk("vdb")
                .unwrap()
                .is_ours(l.disk("vda").unwrap(), &layout_uuids(&l))
        );
        assert!(!partition_done(
            l.disk("vda").unwrap(),
            system.disk("vdb").unwrap()
        ));

        // Without --erase: as before, neither refused nor let go of.
        let m = run(&["--map", "vda=vdb"]);
        assert!(
            m.problems.is_empty() && m.release.is_empty(),
            "{:?} {:?}",
            m.problems,
            m.release
        );

        // With it, the plan and a --through run let go of vg0, then wipe.
        for a in [
            &["--map", "vda=vdb", "--erase", "/dev/vdb"][..],
            &[
                "--map",
                "vda=vdb",
                "--erase",
                "/dev/vdb",
                "--through",
                "mount",
            ],
        ] {
            let m = run(a);
            assert!(m.problems.is_empty(), "{a:?}: {:?}", m.problems);
            assert_eq!(
                m.release.iter().map(|x| &x.action).collect::<Vec<_>>(),
                vec![&lvm],
                "{a:?}"
            );
            let b = super::super::commands::build(&l, &opts(a), &m);
            let text: String = b
                .stage(Stage::Partition)
                .iter()
                .map(super::super::commands::Cmd::shell)
                .collect();
            let at = |x: &str| {
                text.find(x)
                    .unwrap_or_else(|| panic!("no {x:?} in\n{text}"))
            };
            assert!(
                at("vgchange --devicesfile '' --devices /dev/vdb2 --activate n vg0")
                    < at("wipefs --all /dev/vdb\n"),
                "{text}"
            );
        }
        // The same refusals: an LV mounted outside --target.
        t.file(
            "/proc/self/mountinfo",
            "30 1 252:0 / /mnt/old rw - ext4 /dev/mapper/vg0-root rw\n",
        );
        let p = run(&["--map", "vda=vdb", "--erase", "/dev/vdb"])
            .problems
            .join("\n");
        assert!(p.contains("vda -> /dev/vdb: the target is held, and what holds it can't be let go: dm-0 (vg0-root) is mounted at /mnt/old; refused even with --erase"), "{p}");
        // A partition mounted: refused with --erase, as before without.
        t.file(
            "/proc/self/mountinfo",
            "30 1 253:18 / /mnt/old rw - ext4 /dev/vdb2 rw\n",
        );
        let m = run(&["--map", "vda=vdb", "--erase", "/dev/vdb"]);
        assert!(m.problems.join("\n").contains("vda -> /dev/vdb: the target is in use (vdb2 is mounted at /mnt/old; vdb2 is held by dm-0, dm-1); refused even with --erase"), "{:?}", m.problems);
        let m = run(&["--map", "vda=vdb"]);
        assert!(
            m.problems.is_empty() && m.release.is_empty(),
            "{:?}",
            m.problems
        );

        // An LV mounted under --target, from an earlier partial run: load's
        // own, so nothing is let go of; the partition stage runs (the table
        // isn't the layout's), and wipefs couldn't open the disk under it,
        // so with --erase the plan refuses it.  Without, taken as it is.
        t.file(
            "/proc/self/mountinfo",
            "30 1 252:0 / /mnt/bko-target rw - ext4 /dev/mapper/vg0-root rw\n",
        );
        for a in [
            &["--map", "vda=vdb", "--erase", "/dev/vdb"][..],
            &[
                "--map",
                "vda=vdb",
                "--erase",
                "/dev/vdb",
                "--through",
                "mount",
            ],
        ] {
            let m = run(a);
            assert!(m.release.is_empty(), "{a:?}: {:?}", m.release);
            let p = m.problems.join("\n");
            assert!(p.contains("vda -> /dev/vdb: the partition stage would wipe it, but load's own is on it, from an earlier stage (mounted under /mnt/bko-target, or a pool of the layout's imported there); `--only close` first lets go of it"), "{a:?}: {p}");
        }
        let m = run(&["--map", "vda=vdb"]);
        assert!(
            m.problems.is_empty() && m.release.is_empty(),
            "{:?} {:?}",
            m.problems,
            m.release
        );
        t.file("/proc/self/mountinfo", "");

        // Another stage alone never reaches the partition stage.
        let m = run(&[
            "--map", "vda=vdb", "--erase", "/dev/vdb", "--only", "status",
        ]);
        assert!(
            m.problems.is_empty() && m.release.is_empty(),
            "{:?}",
            m.problems
        );
    }

    /// A GPT name the partition stage sets from argv after the script (a
    /// double quote or a backslash: `commands::sfdisk_late_names`, OG4 H-1)
    /// is part of status's check: a stage stopped between the script and
    /// `sfdisk --part-label` left the name blank, and a --through rerun
    /// must run the stage again.  A name the script writes isn't compared.
    #[test]
    fn partition_done_checks_the_names_set_from_argv() {
        use crate::parttable::build::{GptSpec, write_gpt};
        const LINUX: &str = "0FC63DAF-8483-4772-8E79-3D47DE7984A4";
        let guid = "6B9C2E4A-1D3F-4E5A-9B8C-7D6E5F4A3B2C";
        let gpt = |names: [&str; 2]| {
            let mut img = vec![0u8; 8 << 20];
            write_gpt(
                &mut img,
                512,
                &GptSpec {
                    disk_guid: guid,
                    parts: vec![
                        (
                            LINUX,
                            "11111111-2222-4333-8444-555555555555",
                            2048,
                            4095,
                            0,
                            names[0],
                        ),
                        (
                            LINUX,
                            "11111111-2222-4333-8444-666666666666",
                            4096,
                            8191,
                            0,
                            names[1],
                        ),
                    ],
                },
            );
            parttable::read_table(&crate::bytes::MemSource(img), 512).unwrap()
        };
        let part =
            |number: u32, start_lba: u64, sectors: u64, label: &str| super::super::layout::Part {
                number,
                name: format!("vda{number}"),
                start_lba,
                sectors,
                ptype: LINUX.into(),
                uuid: None,
                label: Some(label.into()),
                attributes: 0,
                bootable: false,
                extended: false,
                logical: false,
                content: crate::json::Value::Null,
            };
        let d = Disk {
            name: "vda".into(),
            size_bytes: 8 << 20,
            sector_size: 512,
            model: None,
            serial: None,
            wwid: None,
            table: Some(super::super::layout::Table {
                kind: super::super::layout::TableKind::Gpt,
                id: Some(guid.to_ascii_lowercase()),
                first_usable_lba: None,
                last_usable_lba: None,
                backup_lba: None,
                entry_count: None,
            }),
            parts: vec![
                part(1, 2048, 2048, "root"),
                part(2, 4096, 4096, "da\\ta \"x"),
            ],
            content: crate::json::Value::Null,
            used: true,
        };
        let target = |names| TargetDisk {
            b: BlockDev::default(),
            parts: vec![],
            table: Some(gpt(names)),
            signatures: vec![],
            uuids: vec![],
            in_use: vec![],
            hard_use: vec![],
            boot_medium: false,
            holds_root: false,
            use_unknown: None,
            unread: None,
            mounted: vec![],
        };
        assert!(partition_done(&d, &target(["root", "da\\ta \"x"])));
        // The script's name isn't compared (the script wrote it with the table).
        assert!(partition_done(&d, &target(["", "da\\ta \"x"])));
        // The one set from argv is: blank (stopped before it), or another.
        assert!(!partition_done(&d, &target(["root", ""])));
        assert!(!partition_done(&d, &target(["root", "da\\ta x"])));
    }

    /// The sample layout's own table, every partition at its sectors.
    fn own_table() -> Vec<u8> {
        mbr(&[
            (0, 2048, 1_953_792),
            (1, 1_955_840, 3_905_536),
            (2, 5_861_376, 27_693_056),
        ])
    }

    /// The source's own disk as found, its table unchanged (the usual
    /// bare-metal restore: same disk, same table), the old vg0 active on it.
    /// The table passes status's check, but with --erase that isn't enough:
    /// only this session's record that load wrote it makes the partition
    /// stage done.  Without the record, the stage runs, letting go of vg0
    /// with the usual refusals; with it, a rerun skips the stage, as before.
    #[test]
    fn the_sources_own_table_as_found_is_wiped_with_erase() {
        let t = tree();
        old_vg0(&t);
        t.file("/dev/vdb", own_table());
        let s = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
        let l = layout();
        let run = |a: &[&str]| prepare(&l, &opts(a), &s).mapping;
        let lvm = super::super::release::Action::Lvm {
            vg: "vg0".into(),
            pvs: vec!["/dev/vdb2".into()],
        };
        let o = opts(&["--map", "vda=vdb"]);
        let (d, system) = (l.disk("vda").unwrap(), scan(&s, &o, &[]));
        let vdb = system.disk("vdb").unwrap();
        assert!(partition_done(d, vdb));
        let partition = |a: &[&str]| {
            super::super::status::rows(&l, &opts(a), &s)
                .0
                .into_iter()
                .find(|r| r.0 == Stage::Partition)
                .map(|r| (r.1, r.2))
                .unwrap()
        };
        use super::super::status::State;
        let erase = ["--map", "vda=vdb", "--erase", "/dev/vdb"];
        let through = [
            "--map",
            "vda=vdb",
            "--erase",
            "/dev/vdb",
            "--through",
            "mount",
        ];
        let note = "vda -> /dev/vdb: the partition stage runs: --erase and no record that load wrote this table";

        // Without --erase: as before, the stage done and nothing let go of.
        for a in [
            &["--map", "vda=vdb"][..],
            &["--map", "vda=vdb", "--through", "mount"],
        ] {
            let m = run(a);
            assert!(
                m.problems.is_empty() && m.release.is_empty(),
                "{a:?}: {:?} {:?}",
                m.problems,
                m.release
            );
            assert!(
                !m.notes.iter().any(|n| n.contains(note)),
                "{a:?}: {:?}",
                m.notes
            );
        }
        assert_eq!(partition(&["--map", "vda=vdb"]).0, State::Done);

        // With it and no record: the stage runs, vg0 let go of, then wiped.
        for a in [&erase[..], &through] {
            let m = run(a);
            assert!(m.problems.is_empty(), "{a:?}: {:?}", m.problems);
            assert_eq!(
                m.release.iter().map(|x| &x.action).collect::<Vec<_>>(),
                vec![&lvm],
                "{a:?}"
            );
            assert!(
                m.notes
                    .iter()
                    .any(|n| n.starts_with(note)
                        && n.contains(&format!("{RUN_DIR}/partitioned/vdb"))),
                "{a:?}: {:?}",
                m.notes
            );
            let b = super::super::commands::build(&l, &opts(a), &m);
            let text: String = b
                .stage(Stage::Partition)
                .iter()
                .map(super::super::commands::Cmd::shell)
                .collect();
            let at = |x: &str| {
                text.find(x)
                    .unwrap_or_else(|| panic!("no {x:?} in\n{text}"))
            };
            assert!(
                at("vgchange --devicesfile '' --devices /dev/vdb2 --activate n vg0")
                    < at("wipefs --all /dev/vdb\n"),
                "{text}"
            );
            assert_eq!(
                m.records,
                vec![(table_record("vdb"), table_record_text(&l, d, vdb, &s))]
            );
        }
        assert_eq!(partition(&erase), (State::NotDone, "/dev/vdb: the source's table, but no record that load wrote it, and --erase wipes it".to_string()));
        // The same refusals: an LV mounted outside --target.
        t.file(
            "/proc/self/mountinfo",
            "30 1 252:0 / /mnt/old rw - ext4 /dev/mapper/vg0-root rw\n",
        );
        for a in [&erase[..], &through] {
            let p = run(a).problems.join("\n");
            assert!(p.contains("vda -> /dev/vdb: the target is held, and what holds it can't be let go: dm-0 (vg0-root) is mounted at /mnt/old; refused even with --erase"), "{a:?}: {p}");
        }
        assert!(run(&["--map", "vda=vdb"]).problems.is_empty());
        t.file("/proc/self/mountinfo", "");

        // A record of another layout's table (another dump) is no record.
        t.file(
            &table_record("vdb"),
            table_record_text(&l, d, vdb, &s).replace("layout deb13 ", "layout other "),
        );
        assert_eq!(run(&erase).release.len(), 1);
        assert_eq!(partition(&erase).0, State::NotDone);

        // With this session's record: load wrote the table, so --through
        // (and the plan) skip the stage and let go of nothing; --only
        // partition runs it, and lets go first.
        t.file(&table_record("vdb"), table_record_text(&l, d, vdb, &s));
        for a in [&erase[..], &through] {
            let m = run(a);
            assert!(
                m.problems.is_empty() && m.release.is_empty(),
                "{a:?}: {:?} {:?}",
                m.problems,
                m.release
            );
            assert!(
                !m.notes.iter().any(|n| n.contains(note)),
                "{a:?}: {:?}",
                m.notes
            );
        }
        assert_eq!(partition(&erase).0, State::Done);
        // udev's serial and WWID coming (or going) between runs leave the
        // record standing: it names the disk by sysfs only.  The kernel's
        // own serial changing is another disk.
        t.file(
            "/run/udev/data/b253:16",
            "E:ID_SERIAL_SHORT=SER123\nE:ID_WWN=0x5000c500a1b2c3d4\n",
        );
        assert_eq!(
            scan(&s, &o, &[]).disk("vdb").unwrap().b.serial.as_deref(),
            Some("SER123")
        );
        assert_eq!(partition(&erase).0, State::Done);
        assert!(run(&through).release.is_empty());
        t.file("/sys/block/vdb/device/serial", "OTHER\n");
        assert_eq!(partition(&erase).0, State::NotDone);
        std::fs::remove_file(t.p("/sys/block/vdb/device/serial")).unwrap();
        assert_eq!(partition(&erase).0, State::Done);
        let m = run(&[
            "--map",
            "vda=vdb",
            "--erase",
            "/dev/vdb",
            "--only",
            "partition",
        ]);
        assert!(m.problems.is_empty(), "{:?}", m.problems);
        assert_eq!(
            m.release.iter().map(|x| &x.action).collect::<Vec<_>>(),
            vec![&lvm]
        );

        // Load's own under --target (the mount stage's, of this session):
        // a rerun goes on from it, but --only partition would wipe the disk
        // under it, so the plan refuses it rather than wipefs failing.
        t.file(
            "/proc/self/mountinfo",
            "30 1 252:0 / /mnt/bko-target rw - ext4 /dev/mapper/vg0-root rw\n",
        );
        for a in [&erase[..], &through] {
            let m = run(a);
            assert!(
                m.problems.is_empty() && m.release.is_empty(),
                "{a:?}: {:?} {:?}",
                m.problems,
                m.release
            );
        }
        let m = run(&[
            "--map",
            "vda=vdb",
            "--erase",
            "/dev/vdb",
            "--only",
            "partition",
        ]);
        assert!(m.release.is_empty(), "{:?}", m.release);
        let p = m.problems.join("\n");
        assert!(p.contains("vda -> /dev/vdb: the partition stage would wipe it, but load's own is on it, from an earlier stage (mounted under /mnt/bko-target"), "{p}");
        assert!(p.contains("`--only close` first lets go of it"), "{p}");
        // A partition mounted there, too: the same refusal, not wipefs's.
        t.file(
            "/proc/self/mountinfo",
            "30 1 253:18 / /mnt/bko-target rw - ext4 /dev/vdb2 rw\n",
        );
        let p = run(&[
            "--map",
            "vda=vdb",
            "--erase",
            "/dev/vdb",
            "--only",
            "partition",
        ])
        .problems
        .join("\n");
        assert!(p.contains("vda -> /dev/vdb: the partition stage would wipe it, but load's own is on it, from an earlier stage (mounted under /mnt/bko-target"), "{p}");
        assert!(!p.contains("refused even with --erase"), "{p}");
    }

    /// A source disk with no table, its XFS on the whole disk (UUID
    /// a0a1a2a3-...: the sample superblock's).
    const VDX: &str = r#"{"name": "vdx", "kind": "disk", "size_bytes": 8589934592, "logical_sector_size": 512, "model": null, "serial": null, "wwid": null,
      "partition_table": null, "partitions": [],
      "content": {"type": "xfs", "usage": "filesystem", "uuid": "a0a1a2a3-a4a5-a6a7-a8a9-aaabacadaeaf", "label": null}}"#;

    /// The sample layout with vdx beside vda, or (ALONE) instead of it.
    fn with_vdx(alone: bool) -> Layout {
        let j = sample::bios_mbr();
        let j = if alone {
            let (a, rest) = j.split_at(j.find("\"disks\": [").unwrap());
            format!(
                "{a}\"disks\": [{VDX}],\n    {}",
                &rest[rest.find("\"md_arrays\"").unwrap()..]
            )
        } else {
            j.replace(
                "\"content\": null, \"boot_code\": {\"kind\": \"grub2\"}\n    }]",
                &format!(
                    "\"content\": null, \"boot_code\": {{\"kind\": \"grub2\"}}\n    }}, {VDX}]"
                ),
            )
        };
        let l = Layout::from_json(crate::json::parse(&j).unwrap()).unwrap();
        assert_eq!(
            l.disks.iter().map(|d| d.name.as_str()).collect::<Vec<_>>(),
            if alone {
                vec!["vdx"]
            } else {
                vec!["vda", "vdx"]
            }
        );
        l
    }

    fn row(l: &Layout, a: &[&str], s: &Sys, st: Stage) -> (super::super::status::State, String) {
        super::super::status::rows(l, &opts(a), s)
            .0
            .into_iter()
            .find(|r| r.0 == st)
            .map(|r| (r.1, r.2))
            .unwrap()
    }

    /// The whole-disk XFS layout onto the source's own disk, the old XFS
    /// (the layout's UUID) still there: with --erase the partition stage,
    /// the one that wipes and zeroes it, runs until this session's record
    /// says it did, though there's no table for status to check; format's
    /// check would take the old filesystem for its own.  Without --erase,
    /// as before: nothing to do.
    #[test]
    fn a_disk_with_no_table_named_with_erase_is_wiped_until_recorded() {
        use super::super::status::State;
        let t = tree();
        t.disk("vdc", "253:32", &crate::probe::xfs::sample::image(""), 512)
            .file("/sys/block/vdc/size", "16777216\n");
        let s = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
        let l = with_vdx(true);
        let plain = ["--map", "vdx=vdc"];
        let erase = ["--map", "vdx=vdc", "--erase", "/dev/vdc"];
        let through = [
            "--map",
            "vdx=vdc",
            "--erase",
            "/dev/vdc",
            "--through",
            "mount",
        ];
        assert_eq!(row(&l, &plain, &s, Stage::Partition).0, State::Nothing);
        assert_eq!(
            row(&l, &plain, &s, Stage::Format).0,
            State::Done,
            "the old XFS passes format's check"
        );
        let m = prepare(&l, &opts(&plain), &s).mapping;
        assert!(
            m.problems.is_empty() && !m.notes.iter().any(|n| n.contains("no record")),
            "{:?} {:?}",
            m.problems,
            m.notes
        );

        assert_eq!(
            row(&l, &erase, &s, Stage::Partition),
            (
                State::NotDone,
                "/dev/vdc: no record that load wiped it, and --erase wipes it".to_string()
            )
        );
        for a in [&erase[..], &through] {
            let m = prepare(&l, &opts(a), &s).mapping;
            assert!(m.problems.is_empty(), "{a:?}: {:?}", m.problems);
            assert!(m.notes.iter().any(|n| n.starts_with("vdx -> /dev/vdc: the partition stage runs: --erase and no record that load wiped this disk (its source has no table")), "{a:?}: {:?}", m.notes);
            let vdc = scan(&s, &opts(a), &[]);
            assert_eq!(
                m.records,
                vec![(
                    table_record("vdc"),
                    table_record_text(&l, l.disk("vdx").unwrap(), vdc.disk("vdc").unwrap(), &s)
                )]
            );
            assert!(
                m.records[0].1.contains("no table: wiped\n"),
                "{:?}",
                m.records
            );
        }
        let (path, text) = prepare(&l, &opts(&erase), &s).mapping.records.remove(0);
        t.file(&path, text);
        assert_eq!(row(&l, &erase, &s, Stage::Partition).0, State::Done);
        let m = prepare(&l, &opts(&through), &s).mapping;
        assert!(
            m.problems.is_empty() && !m.notes.iter().any(|n| n.contains("no record")),
            "{:?} {:?}",
            m.problems,
            m.notes
        );
    }

    /// A disk with a read error where the scan looks, or that can't be
    /// opened, isn't blank though nothing is found on it: it may be the
    /// failing one with the only copy of the files.  It needs --erase; the
    /// plan's note stays with that.  A bad sector doesn't hide what is
    /// after it, and udev's word counts where nothing could be read.
    #[test]
    fn a_disk_with_a_read_error_is_never_blank() {
        const SIZE: usize = 4 << 20;
        let l = layout();
        let plain = ["--map", "vda=vdb"];
        let erase = ["--map", "vda=vdb", "--erase", "/dev/vdb"];
        let root = |t: &Tree| Sys::new(t.root(), Box::new(FakeRunner::default()), true);
        let problems = |s: &Sys, a: &[&str]| {
            let o = opts(a);
            let p = prepare(&l, &o, s);
            let mut all: Vec<(ProblemCode, String)> = p
                .mapping
                .problems
                .iter()
                .map(|p| (p.code, p.text.clone()))
                .collect();
            let gate = erase_gate(&p.layout, &o, &p.system, s, &p.mapping);
            all.extend(gate.into_iter().map(|p| (p.code, p.text)));
            all
        };
        let notes = |s: &Sys, a: &[&str]| -> Vec<String> {
            let m = prepare(&l, &opts(a), s).mapping;
            m.notes
                .iter()
                .filter(|n| n.code == NoteCode::TargetUnread)
                .map(|n| n.text.clone())
                .collect()
        };
        let disk = |s: &Sys| {
            let system = scan(s, &opts(&plain), &[]);
            let d = system.disk("vdb").unwrap();
            (d.blank(), d.unread.clone(), d.signatures.clone())
        };

        let t = tree();
        t.file("/dev/vdb", vec![0u8; SIZE]);
        let s = root(&t);
        assert_eq!(disk(&s), (true, None, vec![]));
        assert!(problems(&s, &plain).is_empty() && notes(&s, &plain).is_empty());

        // Its first sector, one of the first MiB, its last.
        for at in [0, 700_000, SIZE as u64 - 1] {
            let t = tree();
            t.file("/dev/vdb", vec![0u8; SIZE]);
            let s = root(&t);
            crate::bytes::fail_read(&s.p("/dev/vdb"), at);
            let (blank, unread, found) = disk(&s);
            let why = unread.unwrap_or_default();
            assert!(!blank && found.is_empty(), "{at}: {found:?}");
            assert!(why.starts_with("vdb can't be read at byte "), "{at}: {why}");
            let p = problems(&s, &plain);
            assert_eq!(p.len(), 1, "{at}: {p:?}");
            assert_eq!(p[0].0, ProblemCode::EraseRequired);
            let text = &p[0].1;
            assert!(
                text.starts_with(&format!("vda -> /dev/vdb: {why}, so what is on it "))
                    && text.contains("; give --erase /dev/vdb "),
                "{at}: {text}"
            );
            assert!(problems(&s, &erase).is_empty(), "{at}");
            for a in [&plain[..], &erase] {
                let n = notes(&s, a);
                assert!(n.len() == 1 && n[0].contains(&why), "{at}: {a:?}: {n:?}");
            }
        }

        // No node to open: the same.
        let t = tree();
        std::fs::remove_file(t.p("/dev/vdb")).unwrap();
        let s = root(&t);
        let (blank, unread, _) = disk(&s);
        assert!(!blank && unread.unwrap().starts_with("vdb can't be opened ("));
        assert_eq!(problems(&s, &plain)[0].0, ProblemCode::EraseRequired);
        assert!(problems(&s, &erase).is_empty());

        // A filesystem after the bad sector is still found.
        let t = tree();
        let mut img = vec![0u8; SIZE];
        let btrfs = crate::probe::btrfs::sample::image("", 0);
        img[..btrfs.len()].copy_from_slice(&btrfs);
        t.file("/dev/vdb", img);
        let s = root(&t);
        crate::bytes::fail_read(&s.p("/dev/vdb"), 5000);
        let found = disk(&s).2;
        assert_eq!(found.len(), 1);
        assert!(found[0].starts_with("vdb: btrfs"), "{found:?}");
        assert_eq!(problems(&s, &plain)[0].0, ProblemCode::NotBlank);

        // Nothing found, and udev knew it: its word.
        let t = tree();
        t.file("/dev/vdb", vec![0u8; SIZE])
            .file("/run/udev/data/b253:16", "E:ID_FS_TYPE=ext4\n");
        let s = root(&t);
        assert_eq!(disk(&s).2, Vec::<String>::new());
        crate::bytes::fail_read(&s.p("/dev/vdb"), 0);
        assert_eq!(disk(&s).2, ["vdb: ext4 (from udev)"]);
        let p = problems(&s, &plain);
        assert!(p.len() == 1 && p[0].0 == ProblemCode::NotBlank, "{p:?}");
    }

    /// A disk this session's partition stage wiped (its source has no
    /// table), with a bad sector: the stages after it go on without
    /// --erase, as on a good disk.
    #[test]
    fn a_wiped_disk_with_a_read_error_passes_the_later_stages() {
        let t = tree();
        t.file("/dev/vdc", vec![0u8; 4 << 20]);
        let s = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
        crate::bytes::fail_read(&s.p("/dev/vdc"), 700_000);
        let l = with_vdx(true);
        let gate = |a: &[&str]| {
            let o = opts(a);
            let p = prepare(&l, &o, &s);
            assert!(p.mapping.problems.is_empty(), "{:?}", p.mapping.problems);
            erase_gate(&p.layout, &o, &p.system, &s, &p.mapping)
        };
        let plain = ["--map", "vdx=vdc"];
        assert_eq!(gate(&plain).len(), 1);
        let erase = opts(&["--map", "vdx=vdc", "--erase", "/dev/vdc"]);
        let (path, text) = prepare(&l, &erase, &s).mapping.records.remove(0);
        t.file(&path, text);
        let p = gate(&plain);
        assert!(p.is_empty(), "{p:?}");
    }

    /// With ZFS loaded and a zpool that gives no answer, a disk that may be
    /// a pool's (LUKS on it) is no target, --erase or not; one this
    /// session's load wrote itself stays one.
    #[test]
    fn without_the_pools_a_disk_that_may_hold_one_is_refused() {
        let t = tree();
        let mut luks = vec![0u8; 4 << 20];
        let head = crate::probe::luks::sample::luks2("0a1b2c3d-0000-4000-8000-000000000001", "");
        luks[..head.len()].copy_from_slice(&head);
        t.file("/dev/vdc", luks);
        let s = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
        let l = with_vdx(true);
        let codes = |a: &[&str]| {
            let m = prepare(&l, &opts(a), &s).mapping;
            m.problems.iter().map(|p| p.code).collect::<Vec<_>>()
        };
        let (plain, erase) = (
            ["--map", "vdx=vdc"],
            ["--map", "vdx=vdc", "--erase", "/dev/vdc"],
        );
        assert_eq!(codes(&erase), []);
        let (path, text) = prepare(&l, &opts(&erase), &s).mapping.records.remove(0);
        t.dir("/sys/module/zfs");
        assert_eq!(codes(&plain), [ProblemCode::UseUnknown]);
        assert_eq!(codes(&erase), [ProblemCode::UseUnknown]);
        // Nor does the plan say to name it with --erase, as a restore may be
        // in what is there (`anew::problems`).
        let all = crate::load::plan::check(&l, &opts(&plain), &s).problems;
        let of = all.iter().filter(|p| p.str_field("target") == Some("vdc"));
        let of: Vec<ProblemCode> = of.map(|p| p.code).collect();
        assert_eq!(of, [ProblemCode::UseUnknown]);
        // The blank disk beside it stays one.
        let o = opts(&["--map", "vdx=vdb"]);
        let system = scan(&s, &o, &[]);
        assert_eq!(system.disk("vdb").unwrap().use_unknown, None);
        t.file(&path, text);
        assert_eq!(codes(&erase), []);
        // Not to be wiped once more.
        let again = [&erase[..], &["--only", "partition"]].concat();
        assert_eq!(codes(&again), [ProblemCode::UseUnknown]);

        // The record has the sizes --fit gave the partitions: the same.
        let t = tree();
        t.file("/dev/vdc", vec![0u8; 4 << 20])
            .file("/sys/block/vdc/size", "35651584\n");
        let s = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
        crate::bytes::fail_read(&s.p("/dev/vdc"), 0);
        let l = Layout::from_json(crate::json::parse(&sample::fittable()).unwrap()).unwrap();
        let of = |a: &[&str]| prepare(&l, &opts(a), &s).mapping;
        let plain = of(&["--map", "vda=vdc"]).records.remove(0).1;
        let all = [
            "--map", "vda=vdc", "--fit", "vda=fill", "--erase", "/dev/vdc",
        ];
        let fit = [&all[..], &["--only", "format"]].concat();
        let (path, text) = of(&fit).records.remove(0);
        assert_ne!(without_fit(&text), plain);
        t.dir("/sys/module/zfs");
        let unknown = |m: Mapping| m.problems.iter().any(|p| p.code == ProblemCode::UseUnknown);
        assert!(unknown(of(&fit)));
        t.file(&path, text);
        assert!(!unknown(of(&fit)));
        // The table isn't there, so here the partition stage would run.
        assert!(unknown(of(&all)));
    }

    /// A disk with a table (vda -> vdb, the old vg0 on it) and one without
    /// (vdx -> vdc), both named with --erase: plan, status and --through
    /// agree on whether the partition stage runs, both records needed.  A
    /// resume with both recorded and load's own mount under --target goes
    /// on, neither refused nor let go of.
    #[test]
    fn a_resume_over_disks_with_and_without_a_table_agrees() {
        use super::super::status::State;
        let t = tree();
        old_vg0(&t);
        t.file("/dev/vdb", own_table());
        let s = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
        let l = with_vdx(false);
        let erase = [
            "--map", "vda=vdb", "--map", "vdx=vdc", "--erase", "/dev/vdb", "--erase", "/dev/vdc",
        ];
        let through = [
            "--map",
            "vda=vdb",
            "--map",
            "vdx=vdc",
            "--erase",
            "/dev/vdb",
            "--erase",
            "/dev/vdc",
            "--through",
            "mount",
        ];
        let lvm = super::super::release::Action::Lvm {
            vg: "vg0".into(),
            pvs: vec!["/dev/vdb2".into()],
        };
        let runs = |a: &[&str]| {
            let m = prepare(&l, &opts(a), &s).mapping;
            assert!(m.problems.is_empty(), "{a:?}: {:?}", m.problems);
            m.release
                .iter()
                .map(|x| x.action.clone())
                .collect::<Vec<_>>()
        };
        // No records: both disks unrecorded, the stage runs.
        assert_eq!(row(&l, &erase, &s, Stage::Partition).0, State::NotDone);
        assert_eq!(runs(&through), vec![lvm.clone()]);
        let records = prepare(&l, &opts(&erase), &s).mapping.records;
        assert_eq!(
            records.iter().map(|r| r.0.clone()).collect::<Vec<_>>(),
            vec![
                format!("{RUN_DIR}/partitioned/vdb"),
                format!("{RUN_DIR}/partitioned/vdc")
            ]
        );
        // vdb's alone: vdc still unrecorded, so the stage still runs.
        t.file(&records[0].0, records[0].1.as_str());
        let (st, why) = row(&l, &erase, &s, Stage::Partition);
        assert_eq!(
            (st, why.as_str()),
            (
                State::Partly,
                "/dev/vdc: no record that load wiped it, and --erase wipes it"
            )
        );
        assert_eq!(runs(&through), vec![lvm.clone()]);
        // Both: done, by status and by the plan alike.
        t.file(&records[1].0, records[1].1.as_str());
        assert_eq!(row(&l, &erase, &s, Stage::Partition).0, State::Done);
        assert!(runs(&through).is_empty() && runs(&erase).is_empty());
        t.file(
            "/proc/self/mountinfo",
            "30 1 252:0 / /mnt/bko-target rw - ext4 /dev/mapper/vg0-root rw\n",
        );
        assert_eq!(row(&l, &through, &s, Stage::Partition).0, State::Done);
        assert!(runs(&through).is_empty() && runs(&erase).is_empty());
    }

    // Mutation audit (load's target checks): each test below passes on the
    // code as it is and fails on one small, dangerous change to a refusal.

    /// An MBR whose signature is SIG with PARTS as (slot, start, sectors).
    fn mbr_signed(sig: u32, parts: &[(usize, u32, u32)]) -> Vec<u8> {
        let mut s = mbr(parts);
        s[440..444].copy_from_slice(&sig.to_le_bytes());
        s
    }

    /// vdb2 on the blank vdb, with no filesystem signature.
    fn with_vdb2(t: &Tree) {
        t.partition("vdb", "vdb2", "253:18", 2, 4096, 65536, &[]);
    }

    /// vdb as `check_target` sees it, mapped from the sample's vda.
    fn mapped_to_vdb(t: &Tree, l: &Layout, erase: bool) -> Mapping {
        let s = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
        let mut a = vec!["--map", "vda=vdb"];
        if erase {
            a.extend(["--erase", "/dev/vdb"]);
        }
        prepare(l, &opts(&a), &s).mapping
    }

    /// Only mounts at or under --target are load's own: a path that merely
    /// starts with its name (/mnt/bko-target-old) is somebody else's, and
    /// the disk under it is refused even with --erase.
    #[test]
    fn a_mount_beside_the_target_dir_is_not_loads_own() {
        let t = tree();
        with_vdb2(&t);
        let at = |dir: &str| {
            t.file(
                "/proc/self/mountinfo",
                format!("30 1 253:18 / {dir} rw - ext4 /dev/vdb2 rw\n"),
            );
            mapped_to_vdb(&t, &layout(), true)
        };
        for dir in ["/mnt/bko-target-old", "/mnt/bko-target2/boot"] {
            let m = at(dir);
            assert_eq!(codes(&m), [ProblemCode::InUse], "{dir}: {:?}", m.problems);
        }
        for dir in ["/mnt/bko-target", "/mnt/bko-target/boot"] {
            let m = at(dir);
            assert!(m.problems.is_empty(), "{dir}: {:?}", m.problems);
        }
    }

    /// What a killed run left mounted in `RUN_DIR` (audit r2rerun-3): a btrfs
    /// top level of this layout's or the keystore, on a disk that is this
    /// layout's, is load's own.  The disk can be chosen (`refusal`), and a
    /// partition stage that would wipe it names close; without --erase
    /// nothing is said.  Another layout's top level, a disk that isn't this
    /// layout's, and one mounted elsewhere too are in use, as before.
    #[test]
    fn what_a_killed_run_left_in_run_dir_is_loads_own() {
        use crate::load::codes::RefusalCode;
        let top = super::super::commands::btrfs_top("b7b7b7b7-0000-4000-8000-000000000003");
        let other = super::super::commands::btrfs_top("bc000000-0000-4000-8000-000000000004");
        let keys = format!("{RUN_DIR}/keystore");
        let l = Layout::from_json(crate::json::parse(&sample::bios_mbr()).unwrap()).unwrap();
        let t = tree();
        t.file("/dev/vdb", own_table());
        t.partition("vdb", "vdb3", "253:19", 3, 5_861_376, 27_693_056, &[]);
        let s = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
        let look = |l: &Layout, at: &[&str], a: &[&str]| {
            let line = |at: &&str| format!("40 35 0:45 / {at} rw - btrfs /dev/vdb3 rw,subvolid=5\n");
            t.file("/proc/self/mountinfo", at.iter().map(line).collect::<String>());
            let o = opts(&[&["--map", "vda=vdb"], a].concat());
            let p = prepare(l, &o, &s);
            let r = refusal(l, &o, &p.system, &s, p.system.disk("vdb").unwrap());
            (p.mapping, r.map(|(c, _)| c))
        };
        let wipe = ["--erase", "/dev/vdb", "--only", "partition"];
        for at in [&top, &keys] {
            let (m, refused) = look(&l, &[at], &wipe);
            assert_eq!(refused, None, "{at}: {:?}", m.problems);
            assert_eq!(codes(&m), [ProblemCode::OursBusy], "{at}: {:?}", m.problems);
            let text = m.problems.join("\n");
            assert!(text.contains(at.as_str()) && text.contains("`--only close` first lets go of it"), "{text}");
            let (m, refused) = look(&l, &[at], &[]);
            assert!(refused.is_none() && !codes(&m).contains(&ProblemCode::InUse), "{at}: {:?}", m.problems);
        }
        for at in [&[other.as_str()][..], &[&top, "/mnt/old"]] {
            assert_eq!(look(&l, at, &wipe).1, Some(RefusalCode::InUse), "{at:?}");
        }
        // The plan says so too, and names what close wouldn't take off.
        let (m, _) = look(&l, &[&top, "/mnt/old", "/mnt/bko-target"], &wipe);
        assert_eq!(codes(&m), [ProblemCode::InUse], "{:?}", m.problems);
        let text = m.problems.join("\n");
        assert!(text.contains("the target is in use (vdb3 is mounted at /mnt/old); refused"), "{text}");
        t.file("/proc/swaps", "Filename\tType\tSize\tUsed\tPriority\n/dev/vdb3 partition 1 0 -2\n");
        assert_eq!(codes(&look(&l, &[&top], &wipe).0), [ProblemCode::InUse]);
        t.file("/proc/swaps", "Filename\tType\tSize\tUsed\tPriority\n");
        // With --reformat, a btrfs that is made another type of still counts,
        // by the UUID the dump has; no other file system does.
        let edited = |mount: &str, to: &str| {
            super::super::reformat::edited(&l, &[(mount.to_string(), to.to_string())]).unwrap()
        };
        let (ext4, boot) = (edited("/", "ext4"), edited("/boot", "xfs"));
        assert!(ext4.arr(&["storage", "btrfs"]).is_empty());
        assert_eq!(super::super::commands::run_mounts(&ext4), [top.clone(), keys.clone()]);
        assert_eq!(super::super::commands::run_mounts(&boot), [top.clone(), keys.clone()]);
        let (m, refused) = look(&ext4, &[&top], &wipe);
        assert_eq!((codes(&m), refused), (vec![ProblemCode::OursBusy], None), "{:?}", m.problems);
        assert_eq!(codes(&look(&ext4, &[&other], &wipe).0), [ProblemCode::InUse]);
        assert_eq!(codes(&look(&l, &[&other], &wipe).0), [ProblemCode::InUse]);
        // Nobody's: a table and nothing of the layout's.
        let mut table = own_table();
        table[440..444].copy_from_slice(&0x0bad_cafe_u32.to_le_bytes());
        t.file("/dev/vdb", table);
        let (m, refused) = look(&l, &[&top], &wipe);
        assert_eq!((codes(&m), refused), (vec![ProblemCode::InUse], Some(RefusalCode::InUse)), "{:?}", m.problems);
    }

    /// Swap on a partition of the target (not the whole disk, which is
    /// what a rescue system's `swapon -a` takes) is refused even with
    /// --erase.
    #[test]
    fn swap_on_a_target_partition_is_refused_even_with_erase() {
        let t = tree();
        with_vdb2(&t);
        t.file(
            "/proc/swaps",
            "Filename\tType\tSize\tUsed\tPriority\n/dev/vdb2 partition 32764 0 -2\n",
        );
        for erase in [false, true] {
            let m = mapped_to_vdb(&t, &layout(), erase);
            let p = m
                .problems
                .iter()
                .find(|p| p.code == ProblemCode::InUse)
                .unwrap_or_else(|| panic!("erase={erase}: {:?}", m.problems));
            assert!(p.text.contains("vdb2 is in use as swap"), "{p}");
        }
    }

    /// The running system's / on an LV of the source's own disk: its table
    /// is the layout's, so nothing else (not `held`, not `not_blank`)
    /// stops the plan.  Only seeing / through the LVM stack does.
    #[test]
    fn root_stacked_on_the_sources_own_disk_is_never_a_target() {
        let t = tree();
        old_vg0(&t);
        t.file("/dev/vdb", own_table());
        t.file(
            "/proc/self/mountinfo",
            "30 1 252:0 / / rw - ext4 /dev/mapper/vg0-root rw\n",
        );
        for erase in [false, true] {
            let m = mapped_to_vdb(&t, &layout(), erase);
            assert!(
                m.problems
                    .iter()
                    .any(|p| p.code == ProblemCode::RunningRoot),
                "erase={erase}: {:?}",
                m.problems
            );
        }
    }

    /// A pool that only shares a layout pool's name (imported by the system
    /// load runs on, not under --target) holds its disk: not load's own.
    #[test]
    fn a_same_named_pool_not_under_the_target_dir_holds_its_disk() {
        let t = tree();
        with_vdb2(&t);
        let s = |altroot: &str| {
            Sys::new(
                t.root(),
                Box::new(
                    FakeRunner::default()
                        .with("zpool list -H -o name,altroot", &format!("rpool\t{altroot}\n"))
                        .with(
                            "zpool status -P",
                            "  pool: rpool\n state: ONLINE\nconfig:\n\n\tNAME        STATE     READ WRITE CKSUM\n\trpool       ONLINE       0     0     0\n\t  /dev/vdb2 ONLINE       0     0     0\n\nerrors: No known data errors\n",
                        ),
                ),
                true,
            )
        };
        let held = |altroot: &str| {
            let sys = s(altroot);
            scan(&sys, &opts(&["--map", "vda=vdb"]), &["rpool".into()])
                .disk("vdb")
                .unwrap()
                .in_use
                .clone()
        };
        assert_eq!(held("-"), ["vdb2 is a vdev of the imported pool rpool"]);
        assert_eq!(
            held("/mnt/other"),
            ["vdb2 is a vdev of the imported pool rpool"]
        );
        assert!(held("/mnt/bko-target").is_empty());
    }

    /// Audit exec-3's reguid stop (open-findings-A 2): assemble made the
    /// layout's pool on vdb2, imported under --target, and stopped.  A pool
    /// takes no holders, so the disk never counted as busy: `--only
    /// partition --erase` planned clean, and wipefs then failed, "Device or
    /// resource busy".  It's load's own, as a mount under --target is: with
    /// --erase, when the partition stage runs, refused, naming `--only
    /// close`; once close has exported it, planned clean.  Neighbours: no
    /// --erase; the stage done (this session's record) under --through; a
    /// pool of that name imported elsewhere, the system's, let go of.
    #[test]
    fn loads_own_pool_on_a_target_named_with_erase_is_ours_busy() {
        let t = tree();
        t.file("/dev/vdb", own_table());
        for (n, start, size) in [
            (1u32, 2048u64, 1_953_792u64),
            (2, 1_955_840, 3_905_536),
            (3, 5_861_376, 27_693_056),
        ] {
            t.partition(
                "vdb",
                &format!("vdb{n}"),
                &format!("253:{}", 16 + n),
                n,
                start,
                size,
                &[],
            );
        }
        let j = sample::bios_mbr().replace(
            "\"zfs\": {\"pools_from_labels\": [], \"tools\": null}",
            "\"zfs\": {\"pools_from_labels\": [], \"tools\": {\"imported_pools\": [{\"name\": \"rpool\", \"vdevs\": {}}], \"datasets\": []}}",
        );
        assert_ne!(j, sample::bios_mbr());
        let l = Layout::from_json(crate::json::parse(&j).unwrap()).unwrap();
        // rpool imported with ALTROOT, or (None) not imported.
        let sys = |altroot: Option<&str>| {
            let r = FakeRunner::default();
            let r = match altroot {
                Some(a) => r
                    .with("zpool list -H -o name,altroot", &format!("rpool\t{a}\n"))
                    .with(
                        "zpool status -P",
                        "  pool: rpool\n state: ONLINE\nconfig:\n\n\tNAME        STATE     READ WRITE CKSUM\n\trpool       ONLINE       0     0     0\n\t  /dev/vdb2 ONLINE       0     0     0\n\nerrors: No known data errors\n",
                    ),
                None => r,
            };
            Sys::new(t.root(), Box::new(r), true)
        };
        let run = |s: &Sys, a: &[&str]| prepare(&l, &opts(a), s).mapping;
        let only = ["--map", "vda=vdb", "--erase", "/dev/vdb", "--only", "partition"];
        let erase = ["--map", "vda=vdb", "--erase", "/dev/vdb"];
        let through = [
            "--map",
            "vda=vdb",
            "--erase",
            "/dev/vdb",
            "--through",
            "mount",
        ];
        let refusal = "vda -> /dev/vdb: the partition stage would wipe it, but load's own is on it, from an earlier stage (mounted under /mnt/bko-target, or a pool of the layout's imported there); `--only close` first lets go of it";

        // Load's own pool: refused where the partition stage runs, nothing
        // let go of (close exports it).
        let own = sys(Some("/mnt/bko-target"));
        for a in [&only[..], &erase] {
            let m = run(&own, a);
            assert_eq!(codes(&m), [ProblemCode::OursBusy], "{a:?}: {:?}", m.problems);
            assert!(m.problems.join("\n").contains(refusal), "{a:?}: {:?}", m.problems);
            assert!(m.release.is_empty(), "{a:?}: {:?}", m.release);
        }
        // Without --erase: no ours_busy, as before.
        let m = run(&own, &["--map", "vda=vdb", "--only", "partition"]);
        assert!(!codes(&m).contains(&ProblemCode::OursBusy), "{:?}", m.problems);
        assert!(m.release.is_empty(), "{:?}", m.release);
        // The stage done in this session: --through goes on from the pool,
        // nothing refused or let go of.
        let (d, system) = (l.disk("vda").unwrap(), scan(&own, &opts(&erase), &[]));
        let vdb = system.disk("vdb").unwrap();
        t.file(&table_record("vdb"), table_record_text(&l, d, vdb, &own));
        let m = run(&own, &through);
        assert!(
            m.problems.is_empty() && m.release.is_empty(),
            "{:?} {:?}",
            m.problems,
            m.release
        );
        // --only partition still runs it, so still refused.
        assert_eq!(codes(&run(&own, &only)), [ProblemCode::OursBusy]);

        // After --only close: the pool exported, nothing in the way.
        let none = sys(None);
        let m = run(&none, &only);
        assert!(
            m.problems.is_empty() && m.release.is_empty(),
            "{:?} {:?}",
            m.problems,
            m.release
        );

        // The same name imported elsewhere: the system's, exported first.
        let other = sys(Some("-"));
        let m = run(&other, &only);
        assert!(m.problems.is_empty(), "{:?}", m.problems);
        assert_eq!(
            m.release.iter().map(|x| &x.action).collect::<Vec<_>>(),
            vec![&super::super::release::Action::Pool("rpool".into())]
        );
    }

    /// One of the layout's UUIDs on a disk doesn't make the disk this
    /// layout's: with anything else there too, it isn't blank.
    #[test]
    fn one_of_the_layouts_uuids_beside_other_data_is_not_ours() {
        let t = tree();
        let s = sys(&t);
        let l = layout();
        let o = opts(&["--map", "vda=vdb"]);
        let problems = |uuids: &[&str]| {
            let mut system = scan(&s, &o, &[]);
            let d = system.disks.iter_mut().find(|d| d.b.name == "vdb").unwrap();
            d.uuids = uuids.iter().map(ToString::to_string).collect();
            d.signatures = uuids
                .iter()
                .map(|u| format!("vdb1: ext4 UUID={u}"))
                .collect();
            codes(&map(&l, &o, &system, &s))
        };
        let ours = "0b0e2c6e-1111-4222-8333-444455556666";
        let other = "99999999-9999-4999-8999-999999999999";
        assert!(problems(&[ours]).is_empty());
        assert_eq!(problems(&[ours, other]), [ProblemCode::NotBlank]);
        assert_eq!(problems(&[other, ours]), [ProblemCode::NotBlank]);
    }

    /// An MBR signature of 0 is no identity: a disk that shares it with the
    /// source (any FAT boot sector does) is not this layout's.
    #[test]
    fn a_zero_mbr_signature_does_not_make_a_disk_ours() {
        let t = tree();
        t.file("/dev/vdb", mbr_signed(0, &[(0, 2048, 4096)]));
        let zero = sample::bios_mbr().replace("1f2e3d4c", "00000000");
        let l = Layout::from_json(crate::json::parse(&zero).unwrap()).unwrap();
        assert_eq!(
            l.disks[0].table.as_ref().and_then(|t| t.id.as_deref()),
            Some("0x00000000")
        );
        let m = mapped_to_vdb(&t, &l, false);
        assert_eq!(codes(&m), [ProblemCode::NotBlank], "{:?}", m.problems);
    }

    /// Identity is the WWID when both sides have one, else serial and model
    /// together: a differing WWID or model is another disk, whatever else
    /// matches, and it is never picked by identity.
    #[test]
    fn identity_needs_the_wwid_or_serial_and_model() {
        let disk = |wwid: Option<&str>, serial: &str, model: &str| {
            let mut d = layout().disks[0].clone();
            d.wwid = wwid.map(str::to_string);
            d.serial = Some(serial.into());
            d.model = Some(model.into());
            d
        };
        let dev = |wwid: Option<&str>, serial: &str, model: &str| BlockDev {
            wwid: wwid.map(str::to_string),
            serial: Some(serial.into()),
            model: Some(model.into()),
            ..BlockDev::default()
        };
        let src = disk(Some("naa.1"), "S1", "M1");
        assert!(same_identity(&src, &dev(Some("naa.1"), "S9", "M9")));
        assert!(!same_identity(&src, &dev(Some("naa.2"), "S1", "M1")));
        assert!(same_identity(&src, &dev(None, "S1", "M1")));
        assert!(!same_identity(&src, &dev(None, "S1", "M2")));
        assert!(!same_identity(&src, &dev(None, "S2", "M1")));
        // One WWID on both is one disk, whatever the serials say.
        assert!(!other_disk(&src, &dev(Some("naa.1"), "S9", "M9")));
        assert!(other_disk(&src, &dev(Some("naa.2"), "S1", "M1")));
    }

    /// A volume group of the layout's name on an md array with one member
    /// on the target and one off it is not the target's: the member left
    /// attached carries it into the restored system.
    #[test]
    fn a_volume_group_only_partly_on_the_targets_is_refused() {
        let t = tree();
        let s = sys(&t);
        let o = opts(&["--map", "vda=vdb"]);
        let j = sample::bios_mbr().replace(
            r#""lvm": {"volume_groups": []}"#,
            r#""lvm": {"volume_groups": [{"name": "vg0"}]}"#,
        );
        let l = Layout::from_json(crate::json::parse(&j).unwrap()).unwrap();
        let dup = |disks: &[&str]| {
            let mut system = scan(&s, &o, &[]);
            system.pvs = vec![HostPv {
                dev: "md0".into(),
                uuid: "u".into(),
                vg: "vg0".into(),
                vg_uuid: "v".into(),
                disks: disks.iter().map(ToString::to_string).collect(),
            }];
            codes(&map(&l, &o, &system, &s))
        };
        assert!(dup(&["vdb"]).is_empty());
        for disks in [&["vdb", "vdc"][..], &["vdc", "vdb"], &["vdc"]] {
            assert_eq!(dup(disks), [ProblemCode::DuplicateVg], "{disks:?}");
        }
    }

    /// A record of another table on the same disk (another fit's, or an
    /// earlier layout's partitions) doesn't say load wrote this one: with
    /// --erase the partition stage runs again.
    #[test]
    fn a_record_of_other_partitions_is_not_this_tables() {
        let t = tree();
        t.file("/dev/vdb", own_table());
        let s = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
        let l = layout();
        let o = opts(&["--map", "vda=vdb", "--erase", "/dev/vdb"]);
        let system = scan(&s, &o, &[]);
        let (d, vdb) = (l.disk("vda").unwrap(), system.disk("vdb").unwrap());
        let record = table_record_text(&l, d, vdb, &s);
        assert!(
            record.contains("\npartition 3 5861376 27693056\n"),
            "{record}"
        );
        for (text, wrote) in [
            (record.clone(), true),
            (record.replace("27693056", "20000000"), false),
            (
                record.replace("table 0x1f2e3d4c", "table 0x00000001"),
                false,
            ),
            (record.replace("partition 3 5861376 27693056\n", ""), false),
        ] {
            t.file(&table_record("vdb"), text);
            assert_eq!(load_wrote(&l, d, vdb, &s), wrote);
            assert_eq!(partition_counts_done(&l, d, vdb, &o, &s), wrote);
        }
    }

    /// --fit of one disk leaves the others at the source's size: a smaller
    /// target for one of those is still refused.
    #[test]
    fn a_fit_of_one_disk_does_not_excuse_anothers_small_target() {
        let t = tree();
        let s = sys(&t);
        let two = sample::bios_mbr().replacen(
            r#""disks": ["#,
            r#""disks": [{"name": "vdy", "kind": "disk", "size_bytes": 1048576, "logical_sector_size": 512, "partition_table": null, "partitions": [], "content": {"type": "ext4", "usage": "filesystem", "uuid": "77777777-0000-4000-8000-000000000007"}},"#,
            1,
        );
        let l = Layout::from_json(crate::json::parse(&two).unwrap()).unwrap();
        let o = opts(&["--map", "vda=vdc", "--map", "vdy=vdb", "--fit", "vdy=fill"]);
        assert!(o.fitting() && o.fit_by("vda").is_none());
        let m = map(&l, &o, &scan(&s, &o, &[]), &s);
        assert_eq!(codes(&m), [ProblemCode::TargetTooSmall], "{:?}", m.problems);
        assert_eq!(m.problems.0[0].str_field("disk"), Some("vda"));
    }

    /// --leave-out-disk: a target here that is the disk left out, by its
    /// identity, its table's identifier or (alone) a filesystem of it, is
    /// refused.
    #[test]
    fn a_left_out_disk_is_known_by_identity_table_or_filesystem() {
        let t = tree();
        t.file("/dev/vdb", own_table());
        t.file("/sys/block/vdb/device/serial", "LEFT1\n")
            .file("/sys/block/vdb/device/model", "M\n");
        let s = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
        let kept = layout();
        let o = opts(&["--map", "vda=vdb"]);
        let system = scan(&s, &o, &[]);
        let m = Mapping {
            pairs: vec![("vda".into(), "vdb".into())],
            ..Mapping::default()
        };
        let uuid = "88888888-0000-4000-8000-000000000008";
        let other = |f: &dyn Fn(&mut Disk)| {
            let mut d = kept.disks[0].clone();
            d.name = "vdx".into();
            d.table = None;
            d.parts.clear();
            d.content = crate::json::Value::Null;
            f(&mut d);
            let left = crate::load::layout::LeftOut {
                layout: kept.clone(),
                notes: vec![],
                problems: vec![],
                disks: vec![d],
                why: vec![],
            };
            left_out_disk_problems(&o, &left, &m, &system, &s).len()
        };
        assert_eq!(other(&|_| {}), 0);
        let fs = |d: &mut Disk| {
            d.content =
                crate::json::parse(&format!(r#"{{"type": "ext4", "uuid": "{uuid}"}}"#)).unwrap();
        };
        assert_eq!(other(&fs), 0, "not on this target");
        assert_eq!(
            other(&|d| {
                d.serial = Some("LEFT1".into());
                d.model = Some("M".into());
            }),
            1
        );
        let mut with_fs = scan(&s, &o, &[]);
        with_fs
            .disks
            .iter_mut()
            .find(|d| d.b.name == "vdb")
            .unwrap()
            .uuids = vec![uuid.into()];
        let mut d = kept.disks[0].clone();
        d.name = "vdx".into();
        d.table = None;
        d.parts.clear();
        fs(&mut d);
        let left = crate::load::layout::LeftOut {
            layout: kept.clone(),
            notes: vec![],
            problems: vec![],
            disks: vec![d],
            why: vec![],
        };
        let p = left_out_disk_problems(&o, &left, &m, &with_fs, &s);
        assert_eq!(p.len(), 1, "{p:?}");
        assert_eq!(p[0].str_field("target"), Some("vdb"));
    }

    /// --pools: a target holding a left-out pool's label anywhere on it is
    /// refused, whatever else its partitions hold before it (a pool's data
    /// partition usually follows an ESP).
    #[test]
    fn a_left_out_pool_is_found_after_other_filesystems() {
        let t = tree();
        let s = sys(&t);
        let o = opts(&["--map", "vda=vdb"]);
        let m = Mapping {
            pairs: vec![("vda".into(), "vdb".into())],
            ..Mapping::default()
        };
        let only = crate::load::layout::OnlyPools {
            layout: layout(),
            notes: vec![],
            problems: vec![],
            disks: vec![],
            guids: vec![("data".into(), "1234567890".into())],
        };
        for uuids in [&["1234567890"][..], &["abcd-ef01", "1234567890"]] {
            let mut system = scan(&s, &o, &[]);
            system
                .disks
                .iter_mut()
                .find(|d| d.b.name == "vdb")
                .unwrap()
                .uuids = uuids.iter().map(ToString::to_string).collect();
            let p = left_out_pool_problems(&o, &only, &m, &system);
            assert_eq!(p.len(), 1, "{uuids:?}: {p:?}");
            assert_eq!(p[0].code, ProblemCode::PoolLeftOut);
        }
    }

    /// --erase of one target says nothing about another: a fitted table on a
    /// disk not named with --erase still needs its fit again.
    #[test]
    fn erasing_one_target_keeps_the_fitted_check_on_the_others() {
        let t = tree();
        t.file(
            "/sys/block/vdb/size",
            format!("{}\n", 33_554_432 - 2_097_152),
        )
        .file(
            "/dev/vdb",
            mbr(&[
                (0, 2048, 1_953_792),
                (1, 1_955_840, 3_905_536),
                (2, 5_861_376, 27_693_056 - 2_097_152),
            ]),
        );
        let s = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
        let two = sample::fittable().replacen(
            r#""disks": ["#,
            r#""disks": [{"name": "vdy", "kind": "disk", "size_bytes": 1048576, "logical_sector_size": 512, "partition_table": null, "partitions": [], "content": {"type": "ext4", "usage": "filesystem", "uuid": "77777777-0000-4000-8000-000000000007"}},"#,
            1,
        );
        let l = Layout::from_json(crate::json::parse(&two).unwrap()).unwrap();
        for erase in [&[][..], &["--erase", "/dev/vdc"]] {
            let mut a = vec!["--map", "vda=vdb", "--map", "vdy=vdc"];
            a.extend(erase);
            let p = prepare(&l, &opts(&a), &s).mapping.problems;
            assert!(
                p.iter().any(|p| p.code == ProblemCode::FittedOtherPct
                    && p.str_field("target") == Some("vdb")),
                "{erase:?}: {p:?}"
            );
        }
    }

    /// Audit mut-10: a used target named to --erase by its
    /// /dev/disk/by-id link (as bko-rescue names every target,
    /// holt-json.md "by_id"; --map takes it) is the disk that may be
    /// wiped, as named by its /dev path: not "isn't blank".
    #[test]
    fn erase_takes_the_by_id_link_map_takes() {
        let t = tree();
        let mut other = mbr(&[(1, 2048, 65536)]);
        other[440..444].copy_from_slice(&0x0bad_cafeu32.to_le_bytes());
        t.file("/dev/vdb", other);
        let s = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
        let l = layout();
        // Used, and not by this layout.
        let system = scan(&s, &opts(&["--map", "vda=vdb"]), &[]);
        let vdb = system.disk("vdb").unwrap();
        assert!(!vdb.blank() && !vdb.is_ours(l.disk("vda").unwrap(), &layout_uuids(&l)));
        let link = "/dev/disk/by-id/virtio-tgt";
        let map = format!("vda={link}");
        for erase in ["/dev/vdb", link] {
            for json in [false, true] {
                let mut a = vec!["--map", map.as_str(), "--erase", erase];
                if json {
                    a.push("--json");
                }
                let m = prepare(&l, &opts(&a), &s).mapping;
                assert_eq!(m.pairs, [("vda".to_string(), "vdb".to_string())]);
                assert!(m.problems.is_empty(), "{a:?}: {:?}", m.problems);
            }
        }
    }

    /// Audit mut-10, the source's own disk as found: --erase by a link is
    /// the whole disk the link resolves to, as --map's is, so the partition
    /// stage doesn't count done there without this session's record (it
    /// did, and `--through` then skipped partition, format and restore over
    /// the old system).  A link to one of its partitions, or to another
    /// disk, names nothing to erase.
    #[test]
    fn erase_by_a_link_is_the_disk_it_resolves_to() {
        let t = tree();
        t.file(
            "/dev/vdb",
            mbr(&[
                (0, 2048, 1_953_792),
                (1, 1_955_840, 3_905_536),
                (2, 5_861_376, 27_693_056),
            ]),
        );
        t.partition("vdb", "vdb1", "253:17", 1, 2048, 1_953_792, &[])
            .symlink("/dev/disk/by-id/virtio-tgt-part1", "../../vdb1")
            .symlink("/dev/disk/by-id/virtio-other", "../../vdc");
        let s = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
        let l = layout();
        let d = l.disk("vda").unwrap();
        let system = scan(&s, &opts(&["--map", "vda=vdb"]), &[]);
        let vdb = system.disk("vdb").unwrap();
        assert!(partition_done(d, vdb) && vdb.is_ours(d, &layout_uuids(&l)));
        for (erase, named) in [
            ("/dev/vdb", true),
            ("vdb", true),
            ("/dev/disk/by-id/virtio-tgt", true),
            ("/dev/disk/by-id/virtio-tgt-part1", false),
            ("/dev/disk/by-id/virtio-other", false),
        ] {
            let o = opts(&["--map", "vda=vdb", "--erase", erase]);
            assert_eq!(is_erased(&o, vdb, &s), named, "{erase}");
            let m = map(&l, &o, &scan(&s, &o, &[]), &s);
            assert_eq!(m.erased, if named { vec!["vdb"] } else { vec![] }, "{erase}");
            assert_eq!(partition_counts_done(&l, d, vdb, &o, &s), !named, "{erase}");
            assert_eq!(unrecorded(&l, d, vdb, &o, &s), named, "{erase}");
        }
    }
}
