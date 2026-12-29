//! The machine's facts that `others.rs` judges (Linux), read and never
//! changed:
//!
//! - the mount table of the tool's own namespace, and fstab;
//! - the block device each mount and fstab line names, and the file system
//!   UUIDs, by udev's links;
//! - the devices of each mounted btrfs and bcachefs on several (sysfs);
//! - the whole disks under each block device (sysfs): a partition is on its
//!   parent, a stacked device on its `slaves`, down to devices with a
//!   `device` of their own.  A ZFS volume is on its pool's disks.  A loop
//!   device and memory are on none; nor is a network block device, which is
//!   marked;
//! - every whole disk's marks (removable, USB, SD), model, serials and size;
//! - each imported pool's vdevs and GUID (`zpool list`), only when ZFS is
//!   mounted, or a file system on a ZFS volume is mounted or in fstab.

use super::others::{Disk, Facts};
use crate::tool;
use bko_holt::sys::Sys;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::time::Duration;

/// The kernel name of the block device that the node or link P leads to.
fn kname(p: &Path) -> Option<String> {
    let node = std::fs::canonicalize(p).ok()?;
    let name = node.file_name()?.to_str()?;
    let known = Path::new("/sys/class/block").join(name).exists();
    known.then(|| name.to_string())
}

/// S without udev's escapes (`\x20` for a space), as fstab names a label.
/// What only looks like an escape stays as it is.
fn udev_unescape(s: &str) -> String {
    // autorewritten
    let mut parts = s.split("\\x");
    let mut out = parts.next().unwrap_or_default().as_bytes().to_vec();
    for part in parts {
        if let Some((hex, rest)) = part.split_at_checked(2)
            && let Ok(byte) = u8::from_str_radix(hex, 16)
        {
            out.push(byte);
            out.extend_from_slice(rest.as_bytes());
        } else {
            out.extend_from_slice(b"\\x");
            out.extend_from_slice(part.as_bytes());
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// The device a mount's source names: the first of a bcachefs on several,
/// whose source names them all (`/dev/sda2:/dev/sdb2`).
fn first_device(source: &str) -> &str {
    source
        .split_once(":/dev/")
        .map_or(source, |(first, _)| first)
}

/// Each ZFS volume's pool, by the volume's kernel name, from udev's links
/// under DIR: `/dev/zvol/POOL/...`, with a `+` for a space in POOL.
fn volumes(dir: &Path) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    for e in entries(dir) {
        let pool = e.file_name().to_string_lossy().replace('+', " ");
        add_volumes(&e.path(), &pool, &mut out);
    }
    out
}

/// Adds the volumes of POOL linked in DIR and the folders in it.
fn add_volumes(dir: &Path, pool: &str, out: &mut BTreeMap<String, String>) {
    // autorewritten
    for e in entries(dir) {
        let path = e.path();
        if !path.is_symlink() {
            add_volumes(&path, pool, out);
        } else if let Ok(node) = std::fs::canonicalize(&path)
            && let Some(name) = node.file_name()
        {
            out.insert(name.to_string_lossy().into_owned(), pool.to_string());
        }
    }
}

/// What is under block device K, through partitions and stacks, as sysfs
/// (at SYS) has them: whole disks, and what rests on none there (a ZFS
/// volume, a network block device).  Not a loop device (its file is in a
/// file system judged by itself) nor memory.
fn under(sys: &Path, k: &str) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    add_under(&sys.join("class/block"), k, 0, &mut out);
    out
}

/// Adds what is under K, itself DEPTH steps down, to OUT.  CLASS is sysfs's
/// folder of all block devices.
fn add_under(class: &Path, k: &str, depth: u32, out: &mut BTreeSet<String>) {
    // autorewritten
    // Damaged `slaves` could go in circles, or a name lead out of CLASS.
    if depth > 16 || k.contains('/') {
        return;
    }
    let device = class.join(k);
    if device.join("partition").exists() {
        // CLASS has links: the real folder is in the whole disk's.
        let real = std::fs::canonicalize(&device).ok();
        let disk = real.as_deref().and_then(Path::parent);
        if let Some(name) = disk.and_then(Path::file_name) {
            add_under(class, &name.to_string_lossy(), depth + 1, out);
        }
        return;
    }
    let slaves = sysfs_names(&device.join("slaves"));
    for slave in &slaves {
        add_under(class, slave, depth + 1, out);
    }
    let file_or_memory = ["loop", "zram", "ram"].iter().any(|p| k.starts_with(p));
    if slaves.is_empty() && device.exists() && !file_or_memory {
        out.insert(k.to_string());
    }
}

/// The devices (kernel names) of each mounted btrfs and bcachefs on
/// several, as sysfs (its `fs` folder FS) lists them:
/// `btrfs/FSID/devices/NAME`, `bcachefs/UUID/dev-N/block` (a link to the
/// device).
fn members(fs: &Path) -> Vec<Vec<String>> {
    // autorewritten
    let (btrfs, bcachefs) = (fs.join("btrfs"), fs.join("bcachefs"));
    let mut all = Vec::new();
    for id in sysfs_names(&btrfs) {
        all.push(sysfs_names(&btrfs.join(id).join("devices")));
    }
    for id in sysfs_names(&bcachefs) {
        all.push(bcachefs_devices(&bcachefs.join(id)));
    }
    all.retain(|devices| devices.len() > 1);
    all
}

/// The devices of the bcachefs whose sysfs folder is DIR, sorted.
fn bcachefs_devices(dir: &Path) -> Vec<String> {
    let mut devices: Vec<String> = sysfs_names(dir)
        .iter()
        .filter(|name| name.starts_with("dev-"))
        .filter_map(|name| std::fs::read_link(dir.join(name).join("block")).ok())
        .filter_map(|link| Some(link.file_name()?.to_string_lossy().into_owned()))
        .collect();
    devices.sort();
    devices
}

/// The names in folder DIR, sorted.
fn sysfs_names(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = entries(dir)
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

/// What is in folder DIR: nothing when it can't be read.
fn entries(dir: &Path) -> impl Iterator<Item = std::fs::DirEntry> {
    std::fs::read_dir(dir).into_iter().flatten().flatten()
}

/// The disks USED, and every other whole disk with a `device` (one that no
/// link or mount leads to may still be one the system needs: a PV of its
/// volume group), with the serials bko-holt's `--only-disk` takes each by.
fn disks(sys: &Sys, mut used: BTreeSet<String>) -> BTreeMap<String, Disk> {
    // autorewritten
    let mut serials: BTreeMap<_, _> = bko_holt::report::whole_disks(sys).into_iter().collect();
    let real = |d: &&String| sys.exists(&format!("/sys/block/{d}/device"));
    used.extend(serials.keys().filter(real).cloned());
    used.into_iter()
        .map(|name| {
            let disk = disk(sys, &name, serials.remove(&name).unwrap_or_default());
            (name, disk)
        })
        .collect()
}

/// Whole disk NAME, as sysfs describes it.  The first of SERIALS is the one
/// shown.
fn disk(sys: &Sys, name: &str, serials: Vec<String>) -> Disk {
    // autorewritten
    let dir = sys.p(&format!("/sys/block/{name}"));
    let attr = |file: &str| read_trim(&dir.join(file));
    let sectors = attr("size").and_then(|s| s.parse::<u64>().ok());
    let mut serials = serials.into_iter();
    Disk {
        removable: attr("removable").as_deref() == Some("1"),
        // The real folder's path goes through the USB port's.
        usb: std::fs::canonicalize(&dir).is_ok_and(|p| p.to_string_lossy().contains("/usb")),
        // An eMMC is an mmcblk too, of type MMC.
        sd: name.starts_with("mmcblk") && attr("device/type").as_deref() == Some("SD"),
        model: attr("device/model"),
        serial: serials.next(),
        other_serials: serials.collect(),
        // sysfs counts in 512 bytes, whatever the disk's own sectors are.
        size_bytes: sectors.unwrap_or(0).saturating_mul(512),
    }
}

/// File P's text, trimmed; None when nothing is left or it can't be read.
fn read_trim(p: &Path) -> Option<String> {
    let text = std::fs::read_to_string(p).ok()?;
    let text = text.trim();
    (!text.is_empty()).then(|| text.to_string())
}

/// `zpool list -vHP`'s vdev paths by pool.
///
/// A pool's line starts with its name.  Its vdevs' lines follow, indented:
/// the devices by path, among groups (`mirror-0`).
pub fn parse_zpool_list(out: &str) -> BTreeMap<String, Vec<String>> {
    // autorewritten
    let mut pools = BTreeMap::new();
    // The vdevs of the pool whose lines these are.
    let mut vdevs: Option<&mut Vec<String>> = None;
    for line in out.lines() {
        let Some(first) = line.split('\t').find(|field| !field.is_empty()) else {
            continue;
        };
        let indented = line.starts_with(['\t', ' ']);
        // The classes of a pool's vdevs are said at the line's start too.
        // No class comes before the first pool: that is a pool of that name.
        let class =
            vdevs.is_some() && matches!(first, "logs" | "cache" | "spares" | "special" | "dedup");
        if !indented && !class {
            vdevs = Some(pools.entry(first.to_string()).or_default());
        } else if first.starts_with("/dev/")
            && let Some(vdevs) = &mut vdevs
        {
            vdevs.push(first.to_string());
        }
    }
    pools
}

/// `zpool list -H -o name,guid`'s GUIDs by pool.
pub fn parse_guids(out: &str) -> BTreeMap<String, String> {
    out.lines()
        .filter_map(|line| line.split_once('\t'))
        .map(|(pool, guid)| (pool.to_string(), guid.trim().to_string()))
        .collect()
}

/// The entries of fstab P; none when it isn't there.
///
/// # Errors
///
/// It is there and can't be read.
pub fn fstab(p: &Path) -> Result<Vec<bko_holt::mounts::FstabEntry>, String> {
    match crate::ns::read_lossy(p) {
        Ok(text) => Ok(bko_holt::mounts::parse_fstab(&text)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(e) => Err(format!("{}: {e}", p.display())),
    }
}

/// The udev link folders an fstab spec is resolved through, with the
/// spec's tag.
const BY: &[(&str, &str)] = &[
    ("UUID", "/dev/disk/by-uuid"),
    ("LABEL", "/dev/disk/by-label"),
    ("PARTUUID", "/dev/disk/by-partuuid"),
    ("PARTLABEL", "/dev/disk/by-partlabel"),
];

/// The facts, gathered now.
///
/// # Errors
///
/// The mount table or fstab can't be read, or the pools are needed and `zpool
/// list` fails.
pub fn gather() -> Result<Facts, String> {
    // autorewritten
    let mountinfo = "/proc/thread-self/mountinfo";
    let text = crate::ns::read_lossy(mountinfo).map_err(|e| format!("{mountinfo}: {e}"))?;
    let mut f = Facts {
        mounts: bko_holt::mounts::parse_mountinfo(&text),
        fstab: fstab(Path::new("/etc/fstab"))?,
        ..Facts::default()
    };
    gather_links(&mut f);
    gather_named(&mut f);
    for devices in members(Path::new("/sys/fs")) {
        for device in &devices {
            f.members.insert(device.clone(), devices.clone());
        }
    }
    let volumes = volumes(Path::new("/dev/zvol"));
    if needs_pools(&f, &volumes) {
        gather_pools(&mut f)?;
    }
    place(&mut f, &Sys::host(), &volumes);
    Ok(f)
}

/// The devices udev's links name (`UUID=...`), and their file systems' UUIDs.
fn gather_links(f: &mut Facts) {
    // autorewritten
    for (tag, dir) in BY {
        for link in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let Some(device) = kname(&link.path()) else {
                continue;
            };
            let name = udev_unescape(&link.file_name().to_string_lossy());
            if *tag == "UUID" {
                // fstab may write it in either case.
                for uuid in [name.to_lowercase(), name.to_uppercase()] {
                    f.resolve.insert(format!("UUID={uuid}"), device.clone());
                }
                f.uuid_of.insert(device.clone(), name.clone());
            }
            f.resolve.insert(format!("{tag}={name}"), device);
        }
    }
}

/// The device of each `/dev/` path that is mounted or in fstab, and of each
/// mount's device number.
fn gather_named(f: &mut Facts) {
    // autorewritten
    let sources = f.mounts.iter().map(|m| &m.source);
    let specs = f.fstab.iter().map(|e| &e.spec);
    for path in sources.chain(specs).filter(|s| s.starts_with("/dev/")) {
        if let Some(device) = kname(Path::new(first_device(path))) {
            f.resolve.insert(path.clone(), device);
        }
    }
    let devnos: BTreeSet<&String> = f.mounts.iter().map(|m| &m.devno).collect();
    // Major number 0 is no block device's.
    for devno in devnos.into_iter().filter(|d| !d.starts_with("0:")) {
        if let Some(device) = kname(&Path::new("/sys/dev/block").join(devno)) {
            f.resolve.insert(devno.clone(), device);
        }
    }
}

/// Whether ZFS is mounted (in fstab alone it doesn't count), or a file system
/// that is mounted or in fstab is on one of VOLUMES.
fn needs_pools(f: &Facts, volumes: &BTreeMap<String, String>) -> bool {
    // autorewritten
    let on_volume = |fstype: &str, source: &str, devno: Option<&str>| {
        f.devices(fstype, source, devno)
            .iter()
            .flat_map(|device| under(Path::new("/sys"), device))
            .any(|d| volumes.contains_key(&d))
    };
    f.mounts
        .iter()
        .any(|m| m.fstype == "zfs" || on_volume(&m.fstype, &m.source, Some(&m.devno)))
        || f.fstab
            .iter()
            .any(|e| e.vfstype != "zfs" && on_volume(&e.vfstype, &e.spec, None))
}

/// The imported pools' vdevs and GUIDs.
fn gather_pools(f: &mut Facts) -> Result<(), String> {
    for (pool, vdevs) in parse_zpool_list(&zpool(&["list", "-vHP"])?) {
        let devices = vdevs.iter().filter_map(|v| kname(Path::new(v))).collect();
        f.pools.insert(pool, devices);
    }
    f.pool_guids = parse_guids(&zpool(&["list", "-H", "-o", "name,guid"])?);
    Ok(())
}

/// What `zpool ARGS` prints.
fn zpool(args: &[&str]) -> Result<String, String> {
    let out = tool::system("zpool", args, Duration::from_secs(60))?;
    if out.ok() {
        Ok(out.stdout)
    } else {
        Err(out.why(&tool::shown("zpool", args)))
    }
}

/// The disks under each device F names, and what every disk is, from SYS's
/// sysfs; those of a ZFS volume (VOLUMES) are its pool's.
fn place(f: &mut Facts, sys: &Sys, volumes: &BTreeMap<String, String>) {
    // autorewritten
    let sysfs = sys.p("/sys");
    let class = sysfs.join("class/block");
    let devices: BTreeSet<String> = f
        .resolve
        .values()
        .chain(f.pools.values().flatten())
        .chain(f.members.keys())
        .cloned()
        .collect();
    for device in devices {
        let mut on = BTreeSet::new();
        for d in under(&sysfs, &device) {
            if let Some(pool) = volumes.get(&d)
                && let Some(vdevs) = f.pools.get(pool)
                && !vdevs.is_empty()
            {
                on.extend(vdevs.iter().flat_map(|v| under(&sysfs, v)));
                let pools = f.volume_pools.entry(device.clone()).or_default();
                pools.insert(pool.clone());
            } else {
                on.insert(d);
            }
        }
        // Only a disk of this machine has a `device`.
        let (here, elsewhere): (Vec<String>, Vec<String>) = on
            .into_iter()
            .partition(|d| class.join(d).join("device").exists());
        if here.is_empty() && !elsewhere.is_empty() {
            f.elsewhere.insert(device.clone());
        }
        f.disks_of.insert(device, here);
    }
    let used = f.disks_of.values().flatten().cloned().collect();
    f.disks = disks(sys, used);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{LeftOut, LeftOutId};
    use crate::setup::disks::{record_id, survey};
    use crate::tree::{Setup, others};
    use bko_holt::report::{choose_disks, needed_by_system};
    use bko_holt::sys::FakeRunner;
    use bko_holt::testutil::Tree;

    /// NAMES as the collection of strings that is wanted.
    fn strings<T: FromIterator<String>>(names: &[&str]) -> T {
        names.iter().map(ToString::to_string).collect()
    }

    /// The machine whose root folder is T.
    fn machine(t: &Tree) -> Sys {
        Sys::new(t.root(), Box::new(FakeRunner::default()), true)
    }

    // ---- names ----

    /// Only the node's name counts, so an empty file will do for a node.
    #[test]
    fn kernel_name_of_a_node() {
        // autorewritten
        let t = Tree::new("bkob-kname");
        t.file("/dev/no-device", "")
            .symlink("/dev/to-no-device", "no-device")
            .symlink("/dev/to-nothing", "gone");
        for p in ["/dev/no-device", "/dev/to-no-device", "/dev/to-nothing"] {
            assert_eq!(kname(&t.p(p)), None, "{p}");
        }
        assert_eq!(kname(Path::new("/")), None);
        // A device this machine has, if it shows any.
        let devices = std::fs::read_dir("/sys/class/block").into_iter().flatten();
        let names = devices.map(|e| e.unwrap().file_name().into_string().unwrap());
        if let Some(name) = names.max() {
            t.file(&format!("/dev/{name}"), "")
                .symlink("/dev/disk/by-label/data", &format!("../../{name}"));
            for p in [format!("/dev/{name}"), "/dev/disk/by-label/data".into()] {
                assert_eq!(kname(&t.p(&p)).as_ref(), Some(&name), "{p}");
            }
        }
    }

    #[test]
    fn unescaped() {
        // autorewritten
        for (escaped, name) in [
            ("", ""),
            ("plain", "plain"),
            ("my\\x20disk", "my disk"),
            ("\\x41\\x2F\\x2f", "A//"),
            // A character's bytes, and one that is no character's.
            ("caf\\xc3\\xa9", "café"),
            ("caf\\xe9!", "caf\u{fffd}!"),
            // An escaped backslash starts no other escape.
            ("\\x5cx20", "\\x20"),
            ("\\\\x20", "\\ "),
            // No escapes.
            ("a\\x", "a\\x"),
            ("a\\x2", "a\\x2"),
            ("a\\x2é", "a\\x2é"),
            ("\\xzz\\x20", "\\xzz "),
            ("\\x\\x20", "\\x "),
            ("\\n\\040x20", "\\n\\040x20"),
        ] {
            assert_eq!(udev_unescape(escaped), name, "{escaped}");
        }
    }

    #[test]
    fn first_of_several() {
        // autorewritten
        let by_path = "/dev/disk/by-path/pci-0000:00:1f.2-ata-1";
        for (source, first) in [
            ("/dev/sda2:/dev/sdb2:/dev/sdc", "/dev/sda2"),
            ("/dev/sda2:/dev/", "/dev/sda2"),
            ("/dev/sda2", "/dev/sda2"),
            (by_path, by_path),
            ("server:/export", "server:/export"),
            ("", ""),
        ] {
            assert_eq!(first_device(source), first);
        }
    }

    // ---- sysfs ----

    /// Adds a block device to T's sysfs: its folder PATH in /sys/devices, and
    /// the link by its name.  In sysfs a partition's folder is in its disk's.
    fn device(t: &Tree, path: &str) {
        let (_, name) = path.rsplit_once('/').unwrap();
        t.dir(&format!("/sys/devices/{path}")).symlink(
            &format!("/sys/class/block/{name}"),
            &format!("../../devices/{path}"),
        );
    }

    /// `device`, for a disk of the machine.
    fn real_disk(t: &Tree, path: &str) {
        device(t, path);
        t.dir(&format!("/sys/devices/{path}/device"));
    }

    /// `device`, for a partition.
    fn partition(t: &Tree, path: &str) {
        device(t, path);
        t.file(&format!("/sys/devices/{path}/partition"), "1\n");
    }

    /// `device`, for virtual device NAME, stacked on SLAVES.
    fn stacked(t: &Tree, name: &str, slaves: &[&str]) {
        device(t, &format!("virtual/{name}"));
        for slave in slaves {
            t.dir(&format!("/sys/devices/virtual/{name}/slaves/{slave}"));
        }
    }

    #[test]
    fn volumes_by_udevs_links() {
        // autorewritten
        let t = Tree::new("bkob-volumes");
        assert_eq!(volumes(&t.p("/dev/zvol")), BTreeMap::new());
        for node in ["zd0", "zd16", "zd32"] {
            t.file(&format!("/dev/{node}"), "");
        }
        t.symlink("/dev/zvol/my+big+tank/vol", "../../zd0")
            .symlink("/dev/zvol/my+big+tank/a/b/vm+1", "../../../../zd16")
            .symlink("/dev/zvol/rpool/swap", "../../zd32")
            // None of these is a volume's.
            .symlink("/dev/zvol/rpool/gone", "../../zd48")
            .file("/dev/zvol/rpool/file", "")
            .file("/dev/zvol/zd64", "");
        let pools = [
            ("zd0", "my big tank"),
            ("zd16", "my big tank"),
            ("zd32", "rpool"),
        ];
        let pools = pools.map(|(volume, pool)| (volume.to_string(), pool.to_string()));
        assert_eq!(volumes(&t.p("/dev/zvol")), pools.into());
    }

    #[test]
    fn under_each_kind_of_device() {
        // autorewritten
        let t = Tree::new("bkob-under");
        for disk in ["sda", "sdb", "cciss!c0d0"] {
            device(&t, &format!("pci/{disk}"));
        }
        for path in [
            "pci/sda/sda1",
            "pci/sdb/sdb1",
            "virtual/md0/md0p1",
            "virtual/loop0/loop0p1",
        ] {
            partition(&t, path);
        }
        stacked(&t, "md0", &["sda1", "sdb1"]);
        stacked(&t, "dm-0", &["md0p1"]);
        stacked(&t, "dm-1", &["dm-0", "cciss!c0d0"]);
        for alone in ["zd0", "nbd0", "loop0", "ram0", "zram0"] {
            stacked(&t, alone, &[]);
        }
        stacked(&t, "dm-2", &["loop0", "gone"]);
        // Damage: two that rest on each other, one of them on a disk too.
        stacked(&t, "dm-3", &["dm-4"]);
        stacked(&t, "dm-4", &["dm-3", "sda"]);
        for (k, on) in [
            ("sda", &["sda"][..]),
            ("sda1", &["sda"]),
            ("cciss!c0d0", &["cciss!c0d0"]),
            ("md0", &["sda", "sdb"]),
            ("dm-0", &["sda", "sdb"]),
            ("dm-1", &["cciss!c0d0", "sda", "sdb"]),
            ("zd0", &["zd0"]),
            ("nbd0", &["nbd0"]),
            ("loop0", &[]),
            ("loop0p1", &[]),
            ("ram0", &[]),
            ("zram0", &[]),
            ("dm-2", &[]),
            ("dm-3", &["sda"]),
            ("gone", &[]),
            // A path, though it leads to a partition: no kernel name.
            ("sda/sda1", &[]),
        ] {
            assert_eq!(under(&t.p("/sys"), k), strings(on), "{k}");
        }
    }

    /// A stack is followed 16 steps down, no further.
    #[test]
    fn under_a_deep_stack() {
        let t = Tree::new("bkob-deep");
        for n in 0..17 {
            stacked(&t, &format!("dm-{n}"), &[&format!("dm-{}", n + 1)]);
        }
        stacked(&t, "dm-17", &[]);
        assert_eq!(under(&t.p("/sys"), "dm-1"), strings(&["dm-17"]));
        assert_eq!(under(&t.p("/sys"), "dm-0"), BTreeSet::new());
    }

    #[test]
    fn members_in_sysfs() {
        // autorewritten
        let t = Tree::new("bkob-members");
        assert_eq!(members(&t.p("/sys/fs")), Vec::<Vec<String>>::new());
        t.dir("/sys/fs/btrfs/features");
        // Neither this order nor its reverse, in which a folder may list them,
        // is the sorted one.
        for (id, dev) in [
            ("f2", "sdf"),
            ("f2", "sdg"),
            ("f3", "sdj"),
            ("f3", "sdi"),
            ("f1", "sdb1"),
            ("f1", "sdc1"),
            ("f1", "dm-3"),
        ] {
            t.dir(&format!("/sys/fs/btrfs/{id}/devices/{dev}"));
        }
        // On one device.
        t.dir("/sys/fs/btrfs/f4/devices/sda2")
            .symlink("/sys/fs/bcachefs/b2/dev-0/block", "../../../../block/sdh");
        for (folder, dev) in [("dev-0", "sde1"), ("dev-1", "sdd1"), ("internal", "sdx1")] {
            t.symlink(
                &format!("/sys/fs/bcachefs/b1/{folder}/block"),
                &format!("../../../../block/{}/{dev}", &dev[..3]),
            );
        }
        // A device that is away has no `block`.
        t.dir("/sys/fs/bcachefs/b1/dev-2");
        assert_eq!(
            members(&t.p("/sys/fs")),
            [
                vec!["dm-3", "sdb1", "sdc1"],
                vec!["sdf", "sdg"],
                vec!["sdi", "sdj"],
                vec!["sdd1", "sde1"],
            ]
        );
    }

    // ---- disks ----

    /// Adds whole disk NAME, with a `device`, to T: 4096 bytes, all zero.
    fn whole_disk(t: &Tree, name: &str, devno: &str) {
        t.disk(name, devno, &[0u8; 4096], 512)
            .dir(&format!("/sys/block/{name}/device"));
    }

    /// `whole_disk`, whose driver gives it SERIAL.
    fn disk_with_serial(t: &Tree, name: &str, devno: &str, serial: &str) {
        whole_disk(t, name, devno);
        t.file(
            &format!("/sys/block/{name}/device/serial"),
            format!("{serial}\n"),
        );
    }

    /// What setup records for each of the disks NEEDED, of those that SYS has.
    fn recorded(sys: &Sys, needed: &[&str]) -> Vec<String> {
        let needed: Vec<(String, String)> = needed
            .iter()
            .map(|d| (d.to_string(), "/ is on it".to_string()))
            .collect();
        recorded_of(disks(sys, BTreeSet::new()), &needed)
    }

    /// What setup records for the disks NEEDED (with why), of DISKS.
    fn recorded_of(disks: BTreeMap<String, Disk>, needed: &[(String, String)]) -> Vec<String> {
        let facts = Facts {
            disks,
            ..Facts::default()
        };
        let surveyed = survey(&facts, needed, None);
        surveyed.iter().map(|d| record_id(d).0).collect()
    }

    /// The disks bko-holt takes for `--only-disk` with each of IDS.
    fn taken(sys: &Sys, ids: &[String]) -> Result<Vec<String>, String> {
        choose_disks(sys, ids, &[]).map(|chosen| chosen.0)
    }

    #[test]
    fn what_a_disk_is() {
        // autorewritten
        let t = Tree::new("bkob-marks");
        for (i, name) in ["sda", "mmcblk0", "mmcblk1"].iter().enumerate() {
            whole_disk(&t, name, &format!("8:{i}"));
            // Only an mmcblk's says that it is an SD card.
            t.file(&format!("/sys/block/{name}/device/type"), "SD\n");
        }
        t.file("/sys/block/sda/removable", "1\n")
            .file("/sys/block/sda/device/model", "  My Disk 2  \n")
            .file("/sys/block/mmcblk1/device/type", "MMC\n")
            .file("/sys/block/mmcblk1/device/model", " \n")
            // More bytes than a u64 holds.  In a folder of its own, where
            // bko-holt, whose multiplication would overflow, doesn't look.
            .file("/sys/block/odd/sdc/size", format!("{}\n", u64::MAX))
            // On USB, as its folder's path says.
            .file("/sys/devices/pci/usb1/1-1/sdb/size", "no number\n")
            .symlink("/sys/block/sdb", "../devices/pci/usb1/1-1/sdb");
        let disks = disks(&machine(&t), strings(&["sdb", "gone", "odd/sdc"]));
        let shown: Vec<_> = disks
            .iter()
            .map(|(name, d)| {
                let model = d.model.as_deref();
                (&**name, d.removable, d.usb, d.sd, model, d.size_bytes)
            })
            .collect();
        assert_eq!(
            shown,
            [
                // Name, removable, USB, SD, model, bytes.
                ("gone", false, false, false, None, 0),
                ("mmcblk0", false, false, true, None, 4096),
                ("mmcblk1", false, false, false, None, 4096),
                ("odd/sdc", false, false, false, None, u64::MAX),
                ("sda", true, false, false, Some("My Disk 2"), 4096),
                ("sdb", false, true, false, None, 0),
            ]
        );
    }

    /// A whole disk without a `device` (a RAM disk, an nbd) is there only
    /// when it is used.
    #[test]
    fn disks_used_and_others() {
        // autorewritten
        let t = Tree::new("bkob-used");
        whole_disk(&t, "sda", "8:0");
        for (name, devno) in [("nbd0", "43:0"), ("nbd1", "43:1")] {
            t.disk(name, devno, &[0u8; 4096], 512);
        }
        let names = |used: &[&str]| -> Vec<String> {
            let disks = disks(&machine(&t), strings(used));
            disks.into_keys().collect()
        };
        assert_eq!(names(&[]), ["sda"]);
        assert_eq!(names(&["nbd1", "sda"]), ["nbd1", "sda"]);
    }

    /// Each serial bko-holt reads: a virtio disk's own, udev's for a SATA
    /// or SCSI disk whose driver gives none (Linux before 7.1), and udev's
    /// after the driver's when it gives one.
    #[test]
    fn serials_as_only_disk_takes_them() {
        // autorewritten
        let t = Tree::new("bkob-serials");
        whole_disk(&t, "vda", "254:0");
        whole_disk(&t, "sda", "8:0");
        disk_with_serial(&t, "sdb", "8:16", " Z1Z0ABCD ");
        whole_disk(&t, "sdc", "8:32");
        t.file("/sys/block/vda/serial", "BKO-SYS\n")
            .file("/run/udev/data/b254:0", "E:ID_SERIAL=BKO-SYS\n")
            .file(
                "/run/udev/data/b8:0",
                "E:ID_SERIAL=WDC_WD10_WD-1234\nE:ID_SERIAL_SHORT=WD-1234\n",
            )
            .file(
                "/run/udev/data/b8:16",
                "E:ID_SERIAL=35000c500a1b2c3d4\nE:ID_SERIAL_SHORT=5000c500a1b2c3d4\n",
            );
        let sys = machine(&t);
        let disks = disks(&sys, strings(&["vda", "sda", "sdb", "sdc"]));
        for (name, serials) in [
            ("vda", &["BKO-SYS"][..]),
            ("sda", &["WD-1234", "WDC_WD10_WD-1234"]),
            (
                "sdb",
                &["Z1Z0ABCD", "5000c500a1b2c3d4", "35000c500a1b2c3d4"],
            ),
            ("sdc", &[]),
        ] {
            let disk = &disks[name];
            assert_eq!(disk.serial.as_deref(), serials.first().copied(), "{name}");
            assert_eq!(disk.serials(), serials, "{name}");
            for serial in serials {
                assert_eq!(
                    taken(&sys, &[serial.to_string()]),
                    Ok(strings(&[name])),
                    "{name}: {serial}"
                );
            }
        }
    }

    /// Setup records a disk by its serial only when no other disk here has
    /// it, so bko-holt takes all it recorded: an `NVMe` drive's namespaces
    /// (nvme0) and two cheap disks (sda, sdb) go by kernel name.  A path the
    /// kernel hides under the disk it shows (nvme1c1n1) and an eMMC's boot
    /// partition are no other disk.
    #[test]
    fn serials_two_disks_have() {
        // autorewritten
        let t = Tree::new("bkob-twins");
        for (i, (name, serial)) in [
            ("nvme0n1", "NV0"),
            ("nvme0n2", "NV0"),
            ("nvme1n1", "NV1"),
            ("nvme1c1n1", "NV1"),
            ("sda", "0123456789AB"),
            ("sdb", "0123456789AB"),
            ("mmcblk0", "0x1234"),
            ("mmcblk0boot0", "0x1234"),
        ]
        .into_iter()
        .enumerate()
        {
            disk_with_serial(&t, name, &format!("259:{i}"), serial);
        }
        t.file("/sys/block/nvme1c1n1/hidden", "1\n");
        let sys = machine(&t);
        let mut names = vec!["mmcblk0", "nvme0n1", "nvme0n2", "nvme1n1", "sda", "sdb"];
        let ids = recorded(&sys, &names);
        assert_eq!(ids, ["0x1234", "nvme0n1", "nvme0n2", "NV1", "sda", "sdb"]);
        names.push("mmcblk0boot0");
        assert_eq!(taken(&sys, &ids), Ok(strings(&names)));
    }

    /// An `NVMe` drive's namespaces share its serial, but udev 257 gives
    /// each an `ID_SERIAL` of its own: setup records that one, and bko-holt
    /// finds each namespace by it when the drives have changed names.
    #[test]
    fn namespaces_by_a_serial_of_their_own() {
        // autorewritten
        let drives = |first: &str, second: &str| {
            let t = Tree::new("bkob-namespaces");
            for (i, (controller, drive, namespace)) in
                [(first, "NV0", 1), (first, "NV0", 2), (second, "NV1", 1)]
                    .into_iter()
                    .enumerate()
            {
                let devno = format!("259:{i}");
                disk_with_serial(&t, &format!("{controller}n{namespace}"), &devno, drive);
                t.file(
                    &format!("/run/udev/data/b{devno}"),
                    format!("E:ID_SERIAL_SHORT={drive}\nE:ID_SERIAL=Disk_{drive}_{namespace}\n"),
                );
            }
            t
        };
        let before = drives("nvme0", "nvme1");
        let ids = recorded(&machine(&before), &["nvme0n1", "nvme0n2"]);
        assert_eq!(ids, ["Disk_NV0_1", "Disk_NV0_2"]);
        let after = drives("nvme1", "nvme0");
        assert_eq!(
            taken(&machine(&after), &ids),
            Ok(strings(&["nvme1n1", "nvme1n2"]))
        );
    }

    /// A serial with a space in it (a virtual disk's, given by hand), a ','
    /// or a '/' is recorded too: `--only-disk` takes it.
    #[test]
    fn serials_with_a_space() {
        // autorewritten
        let t = Tree::new("bkob-space");
        for (name, devno, serial) in [("vda", "254:0", "MY DISK 1"), ("vdb", "254:16", "A/1,2")] {
            whole_disk(&t, name, devno);
            t.file(&format!("/sys/block/{name}/serial"), format!("{serial}\n"));
        }
        let sys = machine(&t);
        let ids = recorded(&sys, &["vda", "vdb"]);
        assert_eq!(ids, ["MY DISK 1", "A/1,2"]);
        assert_eq!(taken(&sys, &ids), Ok(strings(&["vda", "vdb"])));
    }

    /// A whole disk that is a PV of volume group vg0: its label, and the
    /// group's metadata in one area at 4096.
    fn pv() -> Vec<u8> {
        // autorewritten
        let vg = b"vg0 {\nid = \"Yb3kFa-0Pz1-AbCd-EfGh-IjKl-MnOp-QrStUv\"\nseqno = 2\n}\n";
        let mut image = vec![0u8; 1 << 20];
        let mut put = |at: usize, d: &[u8]| image[at..at + d.len()].copy_from_slice(d);
        put(512, b"LABELONE");
        put(512 + 20, &32u32.to_le_bytes());
        put(512 + 24, b"LVM2 001Hc7n2maaaabbbbccccddddeeeeffffff");
        put(512 + 88, &4096u64.to_le_bytes());
        put(512 + 96, &(1u64 << 19).to_le_bytes());
        put(4096 + 4, b" LVM2 x[5A%r0N*>");
        put(4096 + 32, &(1u64 << 19).to_le_bytes());
        put(4096 + 40, &512u64.to_le_bytes());
        put(4096 + 48, &(vg.len() as u64).to_le_bytes());
        put(4096 + 512, vg);
        image
    }

    /// A whole disk just added to the system's volume group (`vgextend vg0
    /// /dev/sdb`): no udev link names it and no mount leads to it, but the
    /// system needs it, and bko-holt refuses a dump without it.  So setup
    /// records it; a plain empty disk (sdc) it doesn't.
    #[test]
    fn a_disk_nothing_leads_to() {
        // autorewritten
        let t = Tree::new("bkob-vgextend");
        for (name, devno, image) in [
            ("sda", "8:0", pv()),
            ("sdb", "8:16", pv()),
            ("sdc", "8:32", vec![0u8; 4096]),
        ] {
            t.disk(name, devno, &image, 512).file(
                &format!("/sys/block/{name}/device/serial"),
                format!("SN-{name}\n"),
            );
        }
        t.disk("dm-0", "253:0", &[0u8; 4096], 512)
            .file(
                "/sys/block/dm-0/dm/uuid",
                "LVM-Yb3kFa0Pz1AbCdEfGhIjKlMnOpQrStUvr00t00aaaabbbbccccddddeeeeffffff\n",
            )
            .file("/sys/block/dm-0/slaves/sda", "")
            .file(
                "/proc/self/mountinfo",
                "26 1 253:0 / / rw - ext4 /dev/mapper/vg0-root rw\n",
            );
        let sys = machine(&t);
        // The mount leads to sda alone.
        let disks = disks(&sys, strings(&["sda"]));
        let all: Vec<String> = disks.keys().cloned().collect();
        let ids = recorded_of(disks, &needed_by_system(&sys, &all, true));
        assert_eq!(ids, ["SN-sda", "SN-sdb"]);
        assert_eq!(taken(&sys, &ids), Ok(strings(&["sda", "sdb"])));
        let refused = taken(&sys, &ids[..1]).unwrap_err();
        assert!(refused.contains("--only-disk leaves out sdb"), "{refused}");
    }

    // ---- tables ----

    /// The pools of OUT, a line each: `NAME: VDEV VDEV`.
    fn pools_of(out: &str) -> Vec<String> {
        parse_zpool_list(out)
            .iter()
            .map(|(pool, vdevs)| format!("{pool}: {}", vdevs.join(" ")))
            .collect()
    }

    #[test]
    fn zpool_list() {
        // autorewritten
        let out = "rpool\t15G\t2G\t13G\t-\t-\t1%\t13%\t1.00x\tONLINE\t-\n\
                   \t/dev/vda2\t15G\t2G\t13G\t-\t-\t1%\t13%\t-\tONLINE\n\
                   tank\t1T\t1G\t1T\t-\t-\t0%\t0%\t1.00x\tONLINE\t-\n\
                   \tmirror-0\t1T\t1G\t1T\t-\t-\t0%\t0%\t-\tONLINE\n\
                   \t/dev/sdb1\t-\t-\t-\t-\t-\t-\t-\t-\tONLINE\n\
                   \t/dev/sdc1\t-\t-\t-\t-\t-\t-\t-\t-\tONLINE\n\
                   logs\t-\t-\t-\t-\t-\t-\t-\t-\t-\n\
                   \t/dev/sdd1\t-\t-\t-\t-\t-\t-\t-\t-\tONLINE\n";
        assert_eq!(
            pools_of(out),
            ["rpool: /dev/vda2", "tank: /dev/sdb1 /dev/sdc1 /dev/sdd1"]
        );
    }

    #[test]
    fn zpool_list_line_by_line() {
        // autorewritten
        for class in ["logs", "cache", "spares", "special", "dedup"] {
            let of_a_pool = format!("tank\n\t/dev/sda\n{class}\t-\n\t/dev/sdb\n");
            assert_eq!(pools_of(&of_a_pool), ["tank: /dev/sda /dev/sdb"]);
            // The first line is always a pool's, whatever its name.
            let pool = format!("{class}\t1T\n\t/dev/sda\n");
            assert_eq!(pools_of(&pool), [format!("{class}: /dev/sda")]);
        }
        for (out, pools) in [
            ("", &[][..]),
            ("tank\t1T\n", &["tank: "]),
            ("tank\n\n\t\t\n\t\t/dev/sda\t-\n", &["tank: /dev/sda"]),
            ("tank\r\n\t/dev/sda\r\n", &["tank: /dev/sda"]),
            (
                "tank\n\t/dev/sda\ntank\n\t/dev/sdb\n",
                &["tank: /dev/sda /dev/sdb"],
            ),
            // Names that are no device's, and lines of no pool.
            ("tank\n\t/var/disk.img\n\tsdb\n  mirror-0\n", &["tank: "]),
            ("\tlogs\n\t/dev/sda\ntank\n", &["tank: "]),
            (
                "b pool\n\t/dev/sdb\na\n\t/dev/sda\n",
                &["a: /dev/sda", "b pool: /dev/sdb"],
            ),
        ] {
            assert_eq!(pools_of(out), pools, "{out:?}");
        }
    }

    #[test]
    fn guids() {
        let out = "rpool\t9874510984736574123\nmy tank\t 77 \r\nno guid\n";
        let guids = [("my tank", "77"), ("rpool", "9874510984736574123")];
        let guids = guids.map(|(pool, guid)| (pool.to_string(), guid.to_string()));
        assert_eq!(parse_guids(out), guids.into());
    }

    #[test]
    fn fstabs() {
        // autorewritten
        let t = Tree::new("bkob-fstab");
        let p = t.p("/etc/fstab");
        assert_eq!(fstab(&p).unwrap().len(), 0);
        // A comment and a mount point in Latin-1.
        t.file(
            "/etc/fstab",
            b"# Datentr\xe4ger\nUUID=a /data ext4 defaults 0 2\nUUID=b /mnt/caf\xe9 ext4 nofail 0 2\n",
        );
        let entries = fstab(&p).unwrap();
        let shown: Vec<_> = entries.iter().map(|e| (&*e.spec, &*e.file)).collect();
        assert_eq!(shown, [("UUID=a", "/data"), ("UUID=b", "/mnt/caf\u{fffd}")]);
        // There, and not to be read: a folder.
        let why = std::fs::read(t.root()).unwrap_err();
        assert_eq!(
            fstab(t.root()).unwrap_err(),
            format!("{}: {why}", t.root().display())
        );
    }

    // ---- gather ----

    /// QA 43's machine, placed: file systems on devices that sysfs has no
    /// disk under.  `my tank` is on vdb1, and three of them on its volumes.
    fn placed() -> Facts {
        // autorewritten
        let t = Tree::new("bkob-placed");
        for disk in ["vda", "vdb", "vdc"] {
            real_disk(&t, &format!("pci/{disk}"));
            partition(&t, &format!("pci/{disk}/{disk}1"));
        }
        for alone in ["zd0", "zd16", "zd32", "zd48", "nbd0", "loop0", "zram0"] {
            stacked(&t, alone, &[]);
        }
        partition(&t, "virtual/zd16/zd16p1");
        stacked(&t, "dm-0", &["zd0"]);
        stacked(&t, "dm-1", &["loop0"]);
        stacked(&t, "md0", &["nbd0", "vda1", "vdc1"]);
        for (link, node) in [
            ("my+tank/vol", "zd0"),
            ("my+tank/a/vm", "zd16"),
            ("my+tank/a/vm-part1", "zd16p1"),
            ("no+vdevs/vol", "zd32"),
            ("not+listed/vol", "zd48"),
        ] {
            let node = format!("/dev/{node}");
            t.file(&node, "")
                .symlink(&format!("/dev/zvol/{link}"), t.p(&node).to_str().unwrap());
        }
        let info = "30 1 254:1 / / rw - ext4 /dev/vda1 rw\n\
                    31 30 230:0 / /srv rw - ext4 /dev/zvol/my+tank/vol rw\n\
                    32 30 230:17 / /vm rw - ext4 /dev/zd16p1 rw\n\
                    33 30 253:0 / /private rw - ext4 /dev/mapper/private rw\n\
                    34 30 43:0 / /far rw - xfs /dev/nbd0 rw\n\
                    35 30 7:0 / /img rw - ext4 /dev/loop0 rw\n\
                    36 30 253:1 / /img2 rw - ext4 /dev/mapper/img2 rw\n\
                    37 30 252:0 / /fast rw - ext4 /dev/zram0 rw\n";
        let resolve = [
            ("254:1", "vda1"),
            ("230:0", "zd0"),
            ("230:17", "zd16p1"),
            ("253:0", "dm-0"),
            ("43:0", "nbd0"),
            ("7:0", "loop0"),
            ("253:1", "dm-1"),
            ("252:0", "zram0"),
            ("LABEL=half-far", "md0"),
            ("LABEL=no-vdevs", "zd32"),
            ("LABEL=not-listed", "zd48"),
        ];
        let mut f = Facts {
            mounts: bko_holt::mounts::parse_mountinfo(info),
            resolve: resolve.map(|(name, k)| (name.into(), k.into())).into(),
            pools: [
                ("my tank".into(), strings(&["vdb1"])),
                ("no vdevs".into(), Vec::new()),
            ]
            .into(),
            pool_guids: [("my tank".into(), "77".into())].into(),
            members: [("vdc1".into(), strings(&["vdc1", "vdz1"]))].into(),
            ..Facts::default()
        };
        place(&mut f, &machine(&t), &volumes(&t.p("/dev/zvol")));
        f
    }

    /// What `others::check` says and refuses of F: setup recorded the disks
    /// RECORDED, and left out LEFT.
    fn check(f: &Facts, recorded: &[&str], left: &[LeftOut]) -> (Vec<String>, Vec<String>) {
        let setup = Setup {
            left_out: left,
            target_uuid: None,
        };
        others::check(&strings(recorded), &setup, f)
    }

    #[test]
    fn disks_under_each_device() {
        // autorewritten
        let f = placed();
        let disks_of = [
            ("dm-0", &["vdb"][..]),
            ("dm-1", &[]),
            ("loop0", &[]),
            ("md0", &["vda", "vdc"]),
            ("nbd0", &[]),
            ("vda1", &["vda"]),
            ("vdb1", &["vdb"]),
            ("vdc1", &["vdc"]),
            ("zd0", &["vdb"]),
            ("zd16p1", &["vdb"]),
            ("zd32", &[]),
            ("zd48", &[]),
            ("zram0", &[]),
        ];
        let disks_of = disks_of.map(|(k, on)| (k.to_string(), strings(on)));
        assert_eq!(f.disks_of, disks_of.into());
        // A volume of a pool whose vdevs aren't known is on no disk either.
        assert_eq!(f.elsewhere, strings(&["nbd0", "zd32", "zd48"]));
        let on_volumes = ["dm-0", "zd0", "zd16p1"];
        let volume_pools = on_volumes.map(|k| (k.to_string(), strings(&["my tank"])));
        assert_eq!(f.volume_pools, volume_pools.into());
        let disks: Vec<&String> = f.disks.keys().collect();
        assert_eq!(disks, ["vda", "vdb", "vdc"]);
    }

    /// A file system on a ZFS volume is judged as one on its pool's disk; one
    /// on a network block device is said.  One in a file or in memory is
    /// neither.
    #[test]
    fn on_no_disk_of_sysfs() {
        // autorewritten
        let f = placed();
        let (said, refused) = check(&f, &["vda"], &[]);
        let why = "is on vdb, an internal disk setup didn't record: run setup again, to record the disk or leave this file system out";
        assert_eq!(
            refused,
            [
                format!("/srv (ext4 /dev/zvol/my+tank/vol) {why}"),
                format!("/vm (ext4 /dev/zd16p1) {why}"),
                format!("/private (ext4 /dev/mapper/private) {why}"),
            ]
        );
        let far = "/far (xfs /dev/nbd0) is on no disk of this machine: not in the backup";
        assert_eq!(said, [far]);
        // With the pool's disk recorded, what is on its volumes is the
        // coverage check's.
        let (said, refused) = check(&f, &["vda", "vdb"], &[]);
        assert_eq!(refused, Vec::<String>::new());
        assert_eq!(said, [far]);
    }

    /// What is on the volumes of a pool that setup left out (one from before
    /// it knew of volumes too) is left out with it.
    #[test]
    fn on_a_left_out_pool() {
        // autorewritten
        let f = placed();
        for id in [
            LeftOutId::Dataset("my tank".into()),
            LeftOutId::Pool {
                name: "my tank".into(),
                guid: "77".into(),
            },
        ] {
            let (said, refused) = check(&f, &["vda"], &[LeftOut { id, path: None }]);
            assert_eq!(refused, Vec::<String>::new());
            for at in ["/srv", "/vm", "/private"] {
                let left_out =
                    |l: &String| l.starts_with(at) && l.contains(" on vdb: left out by setup");
                assert!(said.iter().any(left_out), "{at}: {said:?}");
            }
        }
    }

    /// On this machine, if its facts can be gathered: each device is placed on
    /// whole disks that are described, and the root file system's is known by
    /// all its names.  Only the root's is looked up again: others may come and
    /// go meanwhile.
    #[test]
    fn this_machine() {
        // autorewritten
        let f = match gather() {
            Ok(f) => f,
            Err(e) => {
                // As a user, `zpool` may be refused, and fstab too.
                assert!(e.contains("zpool") || e.contains("/etc/fstab"), "{e}");
                return;
            }
        };
        let named = f.resolve.values().chain(f.pools.values().flatten());
        for k in named.chain(f.members.keys()) {
            assert!(f.disks_of.contains_key(k), "{k}");
        }
        for (k, disks) in &f.disks_of {
            for d in disks {
                assert!(Path::new("/sys/block").join(d).exists(), "{k}: {d}");
                assert!(f.disks.contains_key(d), "{k}: {d}");
            }
        }
        for uuid in f.uuid_of.values() {
            for uuid in [uuid, &uuid.to_lowercase(), &uuid.to_uppercase()] {
                assert!(f.resolve.contains_key(&format!("UUID={uuid}")), "{uuid}");
            }
        }
        let Some(root) = f.mounts.iter().find(|m| m.target == "/") else {
            return;
        };
        let number = Path::new("/sys/dev/block").join(&root.devno);
        assert_eq!(f.resolve.get(&root.devno), kname(&number).as_ref());
        let device = kname(Path::new(first_device(&root.source)));
        assert_eq!(f.resolve.get(&root.source), device.as_ref());
        for (tag, folder) in [
            ("UUID", "/dev/disk/by-uuid"),
            ("LABEL", "/dev/disk/by-label"),
            ("PARTUUID", "/dev/disk/by-partuuid"),
            ("PARTLABEL", "/dev/disk/by-partlabel"),
        ] {
            for link in std::fs::read_dir(folder).into_iter().flatten().flatten() {
                if device.is_some() && kname(&link.path()) == device {
                    let name = udev_unescape(link.file_name().to_str().unwrap());
                    let spec = format!("{tag}={name}");
                    assert_eq!(f.resolve.get(&spec), device.as_ref(), "{spec}");
                    if tag == "UUID" {
                        assert_eq!(f.uuid_of.get(&f.resolve[&spec]), Some(&name));
                    }
                }
            }
        }
    }
}
