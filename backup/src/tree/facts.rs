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
/// The mount table or fstab can't be read, or ZFS is mounted and `zpool
/// list` fails.
pub fn gather() -> Result<Facts, String> {
    let info = crate::ns::read_lossy("/proc/thread-self/mountinfo")
        .map_err(|e| format!("/proc/thread-self/mountinfo: {e}"))?;
    let mounts = bko_holt::mounts::parse_mountinfo(&info);
    let mut f = Facts {
        mounts,
        fstab: fstab(Path::new("/etc/fstab"))?,
        ..Facts::default()
    };
    for (tag, dir) in BY {
        for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            let Some(k) = kname(&e.path()) else {
                continue;
            };
            let name = udev_unescape(&name);
            if *tag == "UUID" {
                f.uuid_of.insert(k.clone(), name.clone());
                f.resolve
                    .insert(format!("UUID={}", name.to_lowercase()), k.clone());
                f.resolve
                    .insert(format!("UUID={}", name.to_uppercase()), k.clone());
            }
            f.resolve.insert(format!("{tag}={name}"), k);
        }
    }
    let mut sources: Vec<String> = f
        .mounts
        .iter()
        .filter(|m| m.source.starts_with("/dev/"))
        .map(|m| m.source.clone())
        .collect();
    sources.extend(
        f.fstab
            .iter()
            .filter(|e| e.spec.starts_with("/dev/"))
            .map(|e| e.spec.clone()),
    );
    for s in sources {
        if let Some(k) = kname(Path::new(first_device(&s))) {
            f.resolve.insert(s, k);
        }
    }
    let devnos: BTreeSet<String> = f
        .mounts
        .iter()
        .map(|m| m.devno.clone())
        .filter(|d| !d.starts_with("0:"))
        .collect();
    for d in devnos {
        if let Some(k) = kname(&Path::new("/sys/dev/block").join(&d)) {
            f.resolve.insert(d, k);
        }
    }
    for devs in members(Path::new("/sys/fs")) {
        for d in &devs {
            f.members.insert(d.clone(), devs.clone());
        }
    }
    let volumes = volumes(Path::new("/dev/zvol"));
    let zfs = |ty: &str, source: &str, devno: Option<&str>| {
        let on = f.devices(ty, source, devno);
        ty == "zfs"
            || on
                .iter()
                .flat_map(|d| under(Path::new("/sys"), d))
                .any(|d| volumes.contains_key(&d))
    };
    if f.mounts
        .iter()
        .any(|m| zfs(&m.fstype, &m.source, Some(&m.devno)))
        || f.fstab
            .iter()
            .any(|e| e.vfstype != "zfs" && zfs(&e.vfstype, &e.spec, None))
    {
        let out = tool::system("zpool", &["list", "-vHP"], Duration::from_secs(60))?;
        if !out.ok() {
            return Err(out.why("zpool list -vHP"));
        }
        for (pool, vdevs) in parse_zpool_list(&out.stdout) {
            let ks: Vec<String> = vdevs.iter().filter_map(|v| kname(Path::new(v))).collect();
            f.pools.insert(pool, ks);
        }
        let ask = ["list", "-H", "-o", "name,guid"];
        let out = tool::system("zpool", &ask, Duration::from_secs(60))?;
        if !out.ok() {
            return Err(out.why("zpool list -H -o name,guid"));
        }
        f.pool_guids = parse_guids(&out.stdout);
    }
    place(&mut f, &Sys::host(), &volumes);
    Ok(f)
}

/// The disks under each device F names, and what every disk is, from SYS's
/// sysfs; those of a ZFS volume (VOLUMES) are its pool's.
fn place(f: &mut Facts, sys: &Sys, volumes: &BTreeMap<String, String>) {
    let sysfs = sys.p("/sys");
    let devs: BTreeSet<String> = f
        .resolve
        .values()
        .cloned()
        .chain(f.pools.values().flatten().cloned())
        .chain(f.members.keys().cloned())
        .collect();
    for k in devs {
        let mut on = BTreeSet::new();
        for d in under(&sysfs, &k) {
            match volumes.get(&d).and_then(|p| f.pools.get_key_value(p)) {
                Some((pool, vdevs)) if !vdevs.is_empty() => {
                    on.extend(vdevs.iter().flat_map(|v| under(&sysfs, v)));
                    let pools = f.volume_pools.entry(k.clone()).or_default();
                    pools.insert(pool.clone());
                }
                _ => {
                    on.insert(d);
                }
            }
        }
        let (ds, other): (Vec<String>, Vec<String>) = on
            .into_iter()
            .partition(|d| sysfs.join("class/block").join(d).join("device").exists());
        if ds.is_empty() && !other.is_empty() {
            f.elsewhere.insert(k.clone());
        }
        f.disks_of.insert(k, ds);
    }
    let used = f.disks_of.values().flatten().cloned().collect();
    f.disks = disks(sys, used);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{LeftOut, LeftOutId};
    use crate::setup::disks::{record_id, survey};
    use bko_holt::sys::FakeRunner;
    use bko_holt::testutil::Tree;

    fn v(a: &[&str]) -> Vec<String> {
        a.iter().map(ToString::to_string).collect()
    }

    #[test]
    fn zpool_list() {
        let out = "rpool\t15G\t2G\t13G\t-\t-\t1%\t13%\t1.00x\tONLINE\t-\n\
                   \t/dev/vda2\t15G\t2G\t13G\t-\t-\t1%\t13%\t-\tONLINE\n\
                   tank\t1T\t1G\t1T\t-\t-\t0%\t0%\t1.00x\tONLINE\t-\n\
                   \tmirror-0\t1T\t1G\t1T\t-\t-\t0%\t0%\t-\tONLINE\n\
                   \t/dev/sdb1\t-\t-\t-\t-\t-\t-\t-\t-\tONLINE\n\
                   \t/dev/sdc1\t-\t-\t-\t-\t-\t-\t-\t-\tONLINE\n\
                   logs\t-\t-\t-\t-\t-\t-\t-\t-\t-\n\
                   \t/dev/sdd1\t-\t-\t-\t-\t-\t-\t-\t-\tONLINE\n";
        let p = parse_zpool_list(out);
        assert_eq!(p["rpool"], ["/dev/vda2"]);
        assert_eq!(p["tank"], ["/dev/sdb1", "/dev/sdc1", "/dev/sdd1"]);
        assert_eq!(p.len(), 2);
        let g = parse_guids("rpool\t9874510984736574123\ntank\t77\n");
        assert_eq!(
            (g["rpool"].as_str(), g["tank"].as_str()),
            ("9874510984736574123", "77")
        );
    }

    #[test]
    fn fstabs() {
        let t = bko_holt::testutil::TempDir::new("bkob-fstab");
        let p = t.path().join("fstab");
        assert!(fstab(&p).unwrap().is_empty());
        // A comment and a mount point in Latin-1.
        std::fs::write(
            &p,
            b"# Datentr\xe4ger\nUUID=a /data ext4 defaults 0 2\nUUID=b /mnt/caf\xe9 ext4 nofail 0 2\n",
        )
        .unwrap();
        let files: Vec<String> = fstab(&p).unwrap().into_iter().map(|e| e.file).collect();
        assert_eq!(files, ["/data", "/mnt/caf\u{fffd}"]);
        // There, and not to be read.
        let e = fstab(t.path()).unwrap_err();
        assert!(e.starts_with(&t.path().display().to_string()), "{e}");
    }

    #[test]
    fn members_in_sysfs() {
        let t = bko_holt::testutil::TempDir::new("bkob-members");
        let dir = |p: &str| std::fs::create_dir_all(t.path().join(p)).unwrap();
        dir("btrfs/features");
        for d in ["sdc1", "sdb1", "dm-3"] {
            dir(&format!("btrfs/f1/devices/{d}"));
        }
        dir("btrfs/f2/devices/sda2");
        dir("bcachefs/b1/internal");
        for (n, d) in [("dev-0", "sde1"), ("dev-1", "sdd1")] {
            dir(&format!("bcachefs/b1/{n}"));
            std::os::unix::fs::symlink(
                format!("../../../../block/{}/{d}", &d[..3]),
                t.path().join(format!("bcachefs/b1/{n}/block")),
            )
            .unwrap();
        }
        assert_eq!(
            members(t.path()),
            [vec!["dm-3", "sdb1", "sdc1"], vec!["sdd1", "sde1"]]
        );
        assert_eq!(members(&t.path().join("none")), Vec::<Vec<String>>::new());
    }

    /// QA 43: a file system on a device sysfs has no disk under is judged
    /// too: on a ZFS volume as one on its pool's disk, on a network block
    /// device said.  One in a file or in memory isn't.
    #[test]
    #[allow(clippy::too_many_lines, reason = "each kind of device in turn")]
    fn on_no_disk_of_sysfs() {
        let t = bko_holt::testutil::TempDir::new("bkob-disks");
        let dir = |p: &str| std::fs::create_dir_all(t.path().join(p)).unwrap();
        let link = |to: &str, p: &str| std::os::unix::fs::symlink(to, t.path().join(p)).unwrap();
        dir("sys/class/block");
        dir("sys/block");
        for d in [
            "pci/vda/vda1",
            "pci/vdb/vdb1",
            "virtual/zd0",
            "virtual/zd16/zd16p1",
            "virtual/nbd0",
            "virtual/loop0",
            "virtual/zram0",
            "virtual/dm-0",
            "virtual/dm-1",
        ] {
            dir(&format!("sys/devices/{d}"));
            let mut at = String::new();
            for (n, k) in d.split('/').enumerate() {
                at = format!("{at}/{k}");
                if n > 0 {
                    let class = format!("sys/class/block/{k}");
                    link(&format!("../../devices{at}"), &class);
                }
                if n == 1 {
                    link(&format!("../devices{at}"), &format!("sys/block/{k}"));
                }
                if n == 2 {
                    dir(&format!("sys/devices{at}/partition"));
                }
            }
        }
        for d in [
            "pci/vda/device",
            "pci/vdb/device",
            "virtual/dm-0/slaves/zd0",
            "virtual/dm-1/slaves/loop0",
        ] {
            dir(&format!("sys/devices/{d}"));
        }
        let info = "30 1 254:1 / / rw - ext4 /dev/vda1 rw\n\
                    31 30 230:0 / /srv rw - ext4 /dev/zvol/my+tank/vol rw\n\
                    32 30 230:17 / /vm rw - ext4 /dev/zd16p1 rw\n\
                    33 30 253:0 / /private rw - ext4 /dev/mapper/private rw\n\
                    34 30 43:0 / /far rw - xfs /dev/nbd0 rw\n\
                    35 30 7:0 / /img rw - ext4 /dev/loop0 rw\n\
                    36 30 253:1 / /img2 rw - ext4 /dev/mapper/img2 rw\n\
                    37 30 252:0 / /fast rw - ext4 /dev/zram0 rw\n";
        let mut f = Facts {
            mounts: bko_holt::mounts::parse_mountinfo(info),
            ..Facts::default()
        };
        for (devno, k) in [
            ("254:1", "vda1"),
            ("230:0", "zd0"),
            ("230:17", "zd16p1"),
            ("253:0", "dm-0"),
            ("43:0", "nbd0"),
            ("7:0", "loop0"),
            ("253:1", "dm-1"),
            ("252:0", "zram0"),
        ] {
            f.resolve.insert(devno.into(), k.into());
        }
        f.pools.insert("my tank".into(), vec!["vdb1".into()]);
        dir("dev/zvol/my+tank/a");
        for d in ["zd0", "zd16", "zd16p1"] {
            std::fs::write(t.path().join("dev").join(d), "").unwrap();
        }
        link("../../zd0", "dev/zvol/my+tank/vol");
        link("../../../zd16", "dev/zvol/my+tank/a/vm");
        link("../../../zd16p1", "dev/zvol/my+tank/a/vm-part1");
        let sys = Sys::new(t.path(), Box::new(FakeRunner::default()), true);
        place(&mut f, &sys, &volumes(&t.path().join("dev/zvol")));
        let setup = crate::tree::Setup {
            left_out: &[],
            target_uuid: None,
        };
        let on = |d: &[&str]| d.iter().map(|d| (*d).to_string()).collect();
        let (said, refused) = crate::tree::others::check(&on(&["vda"]), &setup, &f);
        let why = "is on vdb, an internal disk setup didn't record: run setup again, to record the disk or leave this file system out";
        assert_eq!(
            refused,
            [
                format!("/srv (ext4 /dev/zvol/my+tank/vol) {why}"),
                format!("/vm (ext4 /dev/zd16p1) {why}"),
                format!("/private (ext4 /dev/mapper/private) {why}"),
            ]
        );
        assert_eq!(
            said,
            ["/far (xfs /dev/nbd0) is on no disk of this machine: not in the backup"]
        );
        // What is on the volumes of a pool that setup left out (one from
        // before it knew of volumes too) is left out with it.
        f.pool_guids.insert("my tank".into(), "77".into());
        for id in [
            LeftOutId::Dataset("my tank".into()),
            LeftOutId::Pool {
                name: "my tank".into(),
                guid: "77".into(),
            },
        ] {
            let left_out = [LeftOut { id, path: None }];
            let setup = crate::tree::Setup {
                left_out: &left_out,
                target_uuid: None,
            };
            let (said, refused) = crate::tree::others::check(&on(&["vda"]), &setup, &f);
            assert_eq!(refused, Vec::<String>::new());
            for at in ["/srv", "/vm", "/private"] {
                assert!(
                    said.iter()
                        .any(|l| l.starts_with(at) && l.contains(" on vdb: left out by setup")),
                    "{at}: {said:?}"
                );
            }
        }
        // With the pool's disk recorded, what is on its volumes is the
        // coverage check's.
        let (_, refused) = crate::tree::others::check(&on(&["vda", "vdb"]), &setup, &f);
        assert_eq!(refused, Vec::<String>::new());
    }

    #[test]
    fn first_of_several() {
        for (source, first) in [
            ("/dev/sda2:/dev/sdb2:/dev/sdc", "/dev/sda2"),
            (
                "/dev/disk/by-path/pci-0000:00:1f.2-ata-1",
                "/dev/disk/by-path/pci-0000:00:1f.2-ata-1",
            ),
        ] {
            assert_eq!(first_device(source), first);
        }
    }

    #[test]
    fn unescaped() {
        assert_eq!(udev_unescape("my\\x20disk"), "my disk");
        assert_eq!(udev_unescape("a\\x2"), "a\\x2");
        assert_eq!(udev_unescape("a\\x2é"), "a\\x2é");
        assert_eq!(udev_unescape("plain"), "plain");
    }

    /// Each serial bko-holt reads: a virtio disk's own, udev's for a SATA
    /// or SCSI disk whose driver gives none (Linux before 7.1), and udev's
    /// after the driver's when it gives one.
    #[test]
    fn serials_as_only_disk_takes_them() {
        let t = Tree::new("bkob-serials");
        let udev = |n: &str| format!("/run/udev/data/b{n}");
        for (d, devno) in [
            ("vda", "254:0"),
            ("sda", "8:0"),
            ("sdb", "8:16"),
            ("sdc", "8:32"),
        ] {
            t.disk(d, devno, &[0u8; 4096], 512)
                .dir(&format!("/sys/block/{d}/device"));
        }
        t.file("/sys/block/vda/serial", "BKO-SYS\n")
            .file(&udev("254:0"), "E:ID_SERIAL=BKO-SYS\n")
            .file(
                &udev("8:0"),
                "E:ID_SERIAL=WDC_WD10_WD-1234\nE:ID_SERIAL_SHORT=WD-1234\n",
            )
            .file("/sys/block/sdb/device/serial", " Z1Z0ABCD \n")
            .file(
                &udev("8:16"),
                "E:ID_SERIAL=35000c500a1b2c3d4\nE:ID_SERIAL_SHORT=5000c500a1b2c3d4\n",
            );
        let sys = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
        let used = ["vda", "sda", "sdb", "sdc"].map(str::to_string).into();
        let d = disks(&sys, used);
        let of = |n: &str| (d[n].serial.clone().unwrap_or_default(), d[n].serials());
        assert_eq!(of("vda"), ("BKO-SYS".into(), v(&["BKO-SYS"])));
        assert_eq!(
            of("sda"),
            ("WD-1234".into(), v(&["WD-1234", "WDC_WD10_WD-1234"]))
        );
        assert_eq!(
            of("sdb"),
            (
                "Z1Z0ABCD".into(),
                v(&["Z1Z0ABCD", "5000c500a1b2c3d4", "35000c500a1b2c3d4"])
            )
        );
        assert_eq!(of("sdc"), (String::new(), v(&[])));
        for (name, x) in &d {
            for s in x.serials().chunks(1) {
                let taken = bko_holt::report::choose_disks(&sys, s, &[]);
                assert_eq!(taken.unwrap().0, [name.as_str()], "{s:?}");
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
        let t = Tree::new("bkob-twins");
        for (i, (d, serial)) in [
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
            t.disk(d, &format!("259:{i}"), &[0u8; 4096], 512).file(
                &format!("/sys/block/{d}/device/serial"),
                format!("{serial}\n"),
            );
        }
        t.file("/sys/block/nvme1c1n1/hidden", "1\n");
        let sys = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
        let f = Facts {
            disks: disks(&sys, BTreeSet::new()),
            ..Facts::default()
        };
        let needed: Vec<(String, String)> =
            ["mmcblk0", "nvme0n1", "nvme0n2", "nvme1n1", "sda", "sdb"]
                .map(|d| (d.to_string(), "/ is on it".to_string()))
                .into();
        let ids: Vec<String> = survey(&f, &needed, None)
            .iter()
            .map(|d| record_id(d).0)
            .collect();
        let taken = bko_holt::report::choose_disks(&sys, &ids, &[]).map(|c| c.0);
        assert_eq!(
            taken,
            Ok(v(&[
                "mmcblk0",
                "nvme0n1",
                "nvme0n2",
                "nvme1n1",
                "sda",
                "sdb",
                "mmcblk0boot0"
            ]))
        );
        assert_eq!(ids, ["0x1234", "nvme0n1", "nvme0n2", "NV1", "sda", "sdb"]);
    }

    /// An `NVMe` drive's namespaces share its serial, but udev 257 gives
    /// each an `ID_SERIAL` of its own: setup records that one, and bko-holt
    /// finds each namespace by it when the drives have changed names.
    #[test]
    fn namespaces_by_a_serial_of_their_own() {
        let machine = |first: &str, second: &str| {
            let t = Tree::new("bkob-namespaces");
            for (i, (d, drive, ns)) in [
                (format!("{first}n1"), "NV0", 1),
                (format!("{first}n2"), "NV0", 2),
                (format!("{second}n1"), "NV1", 1),
            ]
            .into_iter()
            .enumerate()
            {
                t.disk(&d, &format!("259:{i}"), &[0u8; 4096], 512)
                    .file(
                        &format!("/sys/block/{d}/device/serial"),
                        format!("{drive}\n"),
                    )
                    .file(
                        &format!("/run/udev/data/b259:{i}"),
                        format!("E:ID_SERIAL_SHORT={drive}\nE:ID_SERIAL=Disk_{drive}_{ns}\n"),
                    );
            }
            let sys = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
            (t, sys)
        };
        let (_before, sys) = machine("nvme0", "nvme1");
        let f = Facts {
            disks: disks(&sys, BTreeSet::new()),
            ..Facts::default()
        };
        let needed: Vec<(String, String)> = ["nvme0n1", "nvme0n2"]
            .map(|d| (d.to_string(), "/ is on it".to_string()))
            .into();
        let ids: Vec<String> = survey(&f, &needed, None)
            .iter()
            .map(|d| record_id(d).0)
            .collect();
        assert_eq!(ids, ["Disk_NV0_1", "Disk_NV0_2"]);
        let (_after, sys) = machine("nvme1", "nvme0");
        let taken = bko_holt::report::choose_disks(&sys, &ids, &[]).map(|c| c.0);
        assert_eq!(taken, Ok(v(&["nvme1n1", "nvme1n2"])));
    }

    /// A serial with a space in it (a virtual disk's, given by hand), a ','
    /// or a '/' is recorded too: `--only-disk` takes it.
    #[test]
    fn serials_with_a_space() {
        let t = Tree::new("bkob-space");
        for (d, devno, serial) in [("vda", "254:0", "MY DISK 1"), ("vdb", "254:16", "A/1,2")] {
            t.disk(d, devno, &[0u8; 4096], 512)
                .dir(&format!("/sys/block/{d}/device"))
                .file(&format!("/sys/block/{d}/serial"), format!("{serial}\n"));
        }
        let sys = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
        let f = Facts {
            disks: disks(&sys, BTreeSet::new()),
            ..Facts::default()
        };
        let needed: Vec<(String, String)> = ["vda", "vdb"]
            .map(|d| (d.to_string(), "/ is on it".to_string()))
            .into();
        let ids: Vec<String> = survey(&f, &needed, None)
            .iter()
            .map(|d| record_id(d).0)
            .collect();
        assert_eq!(ids, ["MY DISK 1", "A/1,2"]);
        let taken = bko_holt::report::choose_disks(&sys, &ids, &[]).map(|c| c.0);
        assert_eq!(taken, Ok(v(&["vda", "vdb"])));
    }

    /// A whole disk that is a PV of volume group vg0: its label, and the
    /// group's metadata in one area at 4096.
    fn pv() -> Vec<u8> {
        let vg = b"vg0 {\nid = \"Yb3kFa-0Pz1-AbCd-EfGh-IjKl-MnOp-QrStUv\"\nseqno = 2\n}\n";
        let mut b = vec![0u8; 1 << 20];
        let mut put = |at: usize, d: &[u8]| b[at..at + d.len()].copy_from_slice(d);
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
        b
    }

    /// A whole disk just added to the system's volume group (`vgextend vg0
    /// /dev/sdb`): no udev link names it and no mount leads to it, but the
    /// system needs it, and bko-holt refuses a dump without it.  So setup
    /// records it; a plain empty disk (sdc) it doesn't.
    #[test]
    fn a_disk_nothing_leads_to() {
        let t = Tree::new("bkob-vgextend");
        for (d, devno, image) in [
            ("sda", "8:0", pv()),
            ("sdb", "8:16", pv()),
            ("sdc", "8:32", vec![0u8; 4096]),
        ] {
            t.disk(d, devno, &image, 512).file(
                &format!("/sys/block/{d}/device/serial"),
                format!("SN-{d}\n"),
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
        let sys = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
        // The mount leads to sda alone.
        let f = Facts {
            disks: disks(&sys, ["sda".to_string()].into()),
            ..Facts::default()
        };
        let all: Vec<String> = f.disks.keys().cloned().collect();
        let needed = bko_holt::report::needed_by_system(&sys, &all, true);
        let ids: Vec<String> = survey(&f, &needed, None)
            .iter()
            .map(|d| record_id(d).0)
            .collect();
        assert_eq!(ids, ["SN-sda", "SN-sdb"]);
        let taken = bko_holt::report::choose_disks(&sys, &ids, &[]);
        assert_eq!(taken.unwrap().0, ["sda", "sdb"]);
        let short = bko_holt::report::choose_disks(&sys, &ids[..1], &[]);
        assert!(short.unwrap_err().contains("--only-disk leaves out sdb"));
    }

    /// On this machine: every disk under its root device is a whole disk.
    #[test]
    fn this_machine() {
        let Ok(f) = gather() else {
            return;
        };
        for (k, ds) in &f.disks_of {
            for d in ds {
                assert!(Path::new("/sys/block").join(d).exists(), "{k}: {d}");
            }
        }
    }
}
