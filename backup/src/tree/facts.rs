//! The machine's facts `others.rs` judges (Linux): the mount table of the
//! tool's namespace, fstab, each block device's whole disks (sysfs: a
//! partition's parent, a stacked device's `slaves`, to devices with a
//! `device` of their own; loop and other virtual devices rest on none),
//! the disks' removable, USB and SD marks, model, serial and size, the
//! file system UUIDs udev links, and each imported pool's vdevs
//! (`zpool list -vHP`, only when a ZFS file system is mounted).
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
            if let Some(Ok(v)) = s.get(i + 2..i + 4).map(|h| u8::from_str_radix(h, 16)) {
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

/// The whole disks under block device K, through partitions and stacks.
pub fn disks_under(k: &str) -> Vec<String> {
    let mut out = BTreeSet::new();
    walk(k, 0, &mut out);
    out.into_iter().collect()
}

fn walk(k: &str, depth: u32, out: &mut BTreeSet<String>) {
    if depth > 16 || k.contains('/') {
        return;
    }
    let base = Path::new("/sys/class/block").join(k);
    if base.join("partition").exists() {
        if let Some(parent) = std::fs::canonicalize(&base).ok().and_then(|p| {
            p.parent()
                .and_then(Path::file_name)
                .map(|n| n.to_string_lossy().into_owned())
        }) {
            walk(&parent, depth + 1, out);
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
        if Path::new("/sys/block").join(k).join("device").exists() {
            out.insert(k.to_string());
        }
        return;
    }
    for s in slaves {
        walk(&s, depth + 1, out);
    }
}

fn disk(name: &str) -> Disk {
    let b = Path::new("/sys/block").join(name);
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

/// The entries of fstab P; none when it isn't there.
///
/// # Errors
///
/// It is there and can't be read.
pub fn fstab(p: &Path) -> Result<Vec<bko_holt::mounts::FstabEntry>, String> {
    match crate::ns::read_lossy(p) {
        Ok(t) => Ok(bko_holt::mounts::parse_fstab(&t)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(e) => Err(format!("{}: {e}", p.display())),
    }
}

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
        if let Some(k) = kname(Path::new(&s)) {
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
    if f.mounts.iter().any(|m| m.fstype == "zfs") {
        let out = tool::system("zpool", &["list", "-vHP"], Duration::from_secs(60))?;
        if !out.ok() {
            return Err(out.why("zpool list -vHP"));
        }
        for (pool, vdevs) in parse_zpool_list(&out.stdout) {
            let ks: Vec<String> = vdevs.iter().filter_map(|v| kname(Path::new(v))).collect();
            f.pools.insert(pool, ks);
        }
    }
    let devs: BTreeSet<String> = f
        .resolve
        .values()
        .cloned()
        .chain(f.pools.values().flatten().cloned())
        .collect();
    for k in devs {
        let ds = disks_under(&k);
        for d in &ds {
            if !f.disks.contains_key(d) {
                f.disks.insert(d.clone(), disk(d));
            }
        }
        f.disks_of.insert(k, ds);
    }
    Ok(f)
}

#[cfg(test)]
mod tests {
    use super::*;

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
    fn unescaped() {
        assert_eq!(udev_unescape("my\\x20disk"), "my disk");
        assert_eq!(udev_unescape("a\\x2"), "a\\x2");
        assert_eq!(udev_unescape("a\\x2é"), "a\\x2é");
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
