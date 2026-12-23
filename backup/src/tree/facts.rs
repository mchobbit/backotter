//! The machine's facts `others.rs` judges (Linux): the mount table of the
//! tool's namespace, fstab, each block device's whole disks (sysfs: a
//! partition's parent, a stacked device's `slaves`, to devices with a
//! `device` of their own; a ZFS volume's are its pool's; loop devices and
//! memory rest on none, nor does a network block device, which is marked),
//! the disks' removable, USB and SD marks, model, serial and size, the
//! file system UUIDs udev links, the devices of each mounted btrfs and
//! bcachefs (sysfs), and each imported pool's vdevs (`zpool list -vHP`)
//! and GUID, only when a file system of ZFS or on a ZFS volume is mounted.
//! Read-only.

use super::others::{Disk, Facts};
use crate::tool;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::time::Duration;

/// The udev link folders an fstab spec is resolved through, with the
/// spec's tag.
const BY: &[(&str, &str)] = &[
    ("UUID", "/dev/disk/by-uuid"),
    ("LABEL", "/dev/disk/by-label"),
    ("PARTUUID", "/dev/disk/by-partuuid"),
    ("PARTLABEL", "/dev/disk/by-partlabel"),
];

/// The kernel name of the block device node P leads to.
fn kname(p: &Path) -> Option<String> {
    let t = std::fs::canonicalize(p).ok()?;
    let name = t.file_name()?.to_str()?.to_string();
    Path::new("/sys/class/block")
        .join(&name)
        .exists()
        .then_some(name)
}

fn read_trim(p: &Path) -> Option<String> {
    std::fs::read_to_string(p)
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

/// udev's escape (`\x20`) undone, as fstab names a label.
fn udev_unescape(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'\\' && i + 3 < b.len() && b[i + 1] == b'x' {
            if let Ok(v) = u8::from_str_radix(&s[i + 2..i + 4], 16) {
                out.push(v);
                i += 4;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// The device a mount's source names: the first of a bcachefs on several,
/// which names each (`/dev/sda2:/dev/sdb2`).
fn first_device(source: &str) -> &str {
    source.split(":/dev/").next().unwrap_or(source)
}

/// Each ZFS volume's pool, by the volume's kernel name: udev's links under
/// DIR (`/dev/zvol/POOL/...`), which have a `+` for a space.
fn volumes(dir: &Path) -> BTreeMap<String, String> {
    fn add(dir: &Path, pool: &str, out: &mut BTreeMap<String, String>) {
        for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let p = e.path();
            if !p.is_symlink() {
                add(&p, pool, out);
            } else if let Ok(t) = std::fs::canonicalize(&p) {
                if let Some(k) = t.file_name() {
                    out.insert(k.to_string_lossy().into_owned(), pool.to_string());
                }
            }
        }
    }
    let mut out = BTreeMap::new();
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let pool = e.file_name().to_string_lossy().replace('+', " ");
        add(&e.path(), &pool, &mut out);
    }
    out
}

/// What is under block device K, through partitions and stacks, as sysfs
/// (at SYS) has them: whole disks, and what rests on none there (a ZFS
/// volume, a network block device).  Not a loop device (its file is in a
/// file system judged by itself) nor memory.
fn under(sys: &Path, k: &str) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    walk(sys, k, 0, &mut out);
    out
}

fn walk(sys: &Path, k: &str, depth: u32, out: &mut BTreeSet<String>) {
    if depth > 16 || k.contains('/') {
        return;
    }
    let base = sys.join("class/block").join(k);
    if base.join("partition").exists() {
        if let Some(parent) = std::fs::canonicalize(&base).ok().and_then(|p| {
            p.parent()
                .and_then(Path::file_name)
                .map(|n| n.to_string_lossy().into_owned())
        }) {
            walk(sys, &parent, depth + 1, out);
        }
        return;
    }
    let slaves: Vec<String> = std::fs::read_dir(base.join("slaves"))
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    if slaves.is_empty() {
        let none = ["loop", "zram", "ram"].iter().any(|p| k.starts_with(p));
        if base.exists() && !none {
            out.insert(k.to_string());
        }
        return;
    }
    for s in slaves {
        walk(sys, &s, depth + 1, out);
    }
}

fn disk(sys: &Path, name: &str) -> Disk {
    let b = sys.join("class/block").join(name);
    let dev = b.join("device");
    Disk {
        removable: read_trim(&b.join("removable")).as_deref() == Some("1"),
        usb: std::fs::canonicalize(&b).is_ok_and(|p| p.to_string_lossy().contains("/usb")),
        sd: name.starts_with("mmcblk") && read_trim(&dev.join("type")).as_deref() == Some("SD"),
        model: read_trim(&dev.join("model")),
        serial: read_trim(&dev.join("serial")),
        size_bytes: read_trim(&b.join("size"))
            .and_then(|s| s.parse::<u64>().ok())
            .map_or(0, |s| s.saturating_mul(512)),
    }
}

/// The devices (kernel names) of each mounted btrfs and bcachefs on
/// several, as sysfs (its `fs` folder FS) lists them:
/// `btrfs/FSID/devices/NAME`, `bcachefs/UUID/dev-N/block` (a link to the
/// device).
fn members(fs: &Path) -> Vec<Vec<String>> {
    let names = |d: &Path| -> Vec<String> {
        let mut v: Vec<String> = std::fs::read_dir(d)
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        v.sort();
        v
    };
    let (btrfs, bcachefs) = (fs.join("btrfs"), fs.join("bcachefs"));
    let mut out: Vec<Vec<String>> = names(&btrfs)
        .iter()
        .map(|id| names(&btrfs.join(id).join("devices")))
        .collect();
    for id in names(&bcachefs) {
        let d = bcachefs.join(id);
        let mut devs: Vec<String> = names(&d)
            .iter()
            .filter(|n| n.starts_with("dev-"))
            .filter_map(|n| std::fs::read_link(d.join(n).join("block")).ok())
            .filter_map(|l| Some(l.file_name()?.to_string_lossy().into_owned()))
            .collect();
        devs.sort();
        out.push(devs);
    }
    out.retain(|v| v.len() > 1);
    out
}

/// `zpool list -vHP`'s vdev paths by pool.
pub fn parse_zpool_list(out: &str) -> BTreeMap<String, Vec<String>> {
    let mut pools: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut cur: Option<String> = None;
    for line in out.lines() {
        let Some(first) = line.split('\t').find(|w| !w.is_empty()) else {
            continue;
        };
        // The classes of a pool's vdevs are said at the line's start too.
        let class = matches!(first, "logs" | "cache" | "spares" | "special" | "dedup");
        if !line.starts_with('\t') && !line.starts_with(' ') && (!class || cur.is_none()) {
            cur = Some(first.to_string());
            pools.entry(first.to_string()).or_default();
        } else if first.starts_with("/dev/") {
            if let Some(p) = &cur {
                pools.entry(p.clone()).or_default().push(first.to_string());
            }
        }
    }
    pools
}

/// `zpool list -H -o name,guid`'s GUIDs by pool.
pub fn parse_guids(out: &str) -> BTreeMap<String, String> {
    out.lines()
        .filter_map(|l| l.split_once('\t'))
        .map(|(name, guid)| (name.to_string(), guid.trim().to_string()))
        .collect()
}

/// The facts, gathered now.
///
/// # Errors
///
/// The mount table can't be read, or ZFS is mounted and `zpool list`
/// fails.
pub fn gather() -> Result<Facts, String> {
    let info = std::fs::read_to_string("/proc/thread-self/mountinfo")
        .map_err(|e| format!("/proc/thread-self/mountinfo: {e}"))?;
    let mounts = bko_holt::mounts::parse_mountinfo(&info);
    let fstab = std::fs::read_to_string("/etc/fstab")
        .map(|t| bko_holt::mounts::parse_fstab(&t))
        .unwrap_or_default();
    let mut f = Facts {
        mounts,
        fstab,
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
    let sys = Path::new("/sys");
    let volumes = volumes(Path::new("/dev/zvol"));
    let zfs = |ty: &str, source: &str, devno: Option<&str>| {
        let on = f.devices(ty, source, devno);
        ty == "zfs"
            || on
                .iter()
                .flat_map(|d| under(sys, d))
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
    place(&mut f, sys, &volumes);
    Ok(f)
}

/// The disks under each device F names, and what each is, from sysfs (at
/// SYS); those of a ZFS volume (VOLUMES) are its pool's.
fn place(f: &mut Facts, sys: &Path, volumes: &BTreeMap<String, String>) {
    let devs: BTreeSet<String> = f
        .resolve
        .values()
        .cloned()
        .chain(f.pools.values().flatten().cloned())
        .chain(f.members.keys().cloned())
        .collect();
    for k in devs {
        let mut on = BTreeSet::new();
        for d in under(sys, &k) {
            match volumes.get(&d).and_then(|p| f.pools.get_key_value(p)) {
                Some((pool, vdevs)) if !vdevs.is_empty() => {
                    on.extend(vdevs.iter().flat_map(|v| under(sys, v)));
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
            .partition(|d| sys.join("class/block").join(d).join("device").exists());
        if ds.is_empty() && !other.is_empty() {
            f.elsewhere.insert(k.clone());
        }
        for d in &ds {
            if !f.disks.contains_key(d) {
                f.disks.insert(d.clone(), disk(sys, d));
            }
        }
        f.disks_of.insert(k, ds);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{LeftOut, LeftOutId};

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
        dir("class/block");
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
            dir(&format!("devices/{d}"));
            let mut at = String::new();
            for (n, k) in d.split('/').enumerate() {
                at = format!("{at}/{k}");
                if n > 0 {
                    link(&format!("../../devices{at}"), &format!("class/block/{k}"));
                }
                if n == 2 {
                    dir(&format!("devices{at}/partition"));
                }
            }
        }
        for d in [
            "pci/vda/device",
            "pci/vdb/device",
            "virtual/dm-0/slaves/zd0",
            "virtual/dm-1/slaves/loop0",
        ] {
            dir(&format!("devices/{d}"));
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
        place(&mut f, t.path(), &volumes(&t.path().join("dev/zvol")));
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
        assert_eq!(udev_unescape("plain"), "plain");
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
