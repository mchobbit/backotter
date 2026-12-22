//! Haiku's report: disks under /dev/disk (each a directory with "raw", and
//! a node per partition, numbered from 0), the MBR read off the raw disk,
//! BFS, and the volume Haiku boots from, which it mounts at /boot: the
//! restored system's root.  Haiku has no fstab: the report makes up one
//! line, the boot volume's, for load to mount it.

use super::{Family, RawDisk, found_json, read_disk};
use crate::bytes::FileSource;
use crate::json::{Obj, Value};

use crate::sys::Sys;
use std::os::unix::fs::FileExt;

/// A raw device's size, where it reports none (Haiku's raw disks stat as
/// empty): the end of what reads, found by halving.
pub fn probe_size(path: &std::path::Path) -> Option<u64> {
    let f = std::fs::File::open(path).ok()?;
    probe_size_by(|sector| {
        let mut b = [0u8; 512];
        let at = sector
            .checked_mul(512)
            .ok_or_else(|| std::io::Error::from(std::io::ErrorKind::InvalidInput))?;
        f.read_at(&mut b, at).map(|n| n == 512)
    })
}

/// `probe_size`'s halving over `reads(sector)`: Ok(true) a whole sector read,
/// Ok(false) a short one (the end), Err an error.  An error is past the end
/// too (a raw device may fail there rather than read short), unless a
/// sector further on reads: then it was a bad sector below the end, and the
/// halving goes on from the one that read (`RustAudit1` H9-10).
fn probe_size_by(reads: impl Fn(u64) -> std::io::Result<bool>) -> Option<u64> {
    if !reads(0).unwrap_or(false) {
        return None;
    }
    let (mut lo, mut hi) = (0u64, 1u64 << 40);
    while lo + 1 < hi {
        let mid = lo + (hi - lo) / 2;
        let next = match reads(mid) {
            Ok(true) => Some(mid),
            Ok(false) => None,
            // Bad sectors come in runs: look 1, 2, 4, ... sectors on.
            Err(_) => (0..32)
                .map(|k| mid + (1u64 << k))
                .take_while(|s| *s < hi)
                .find(|s| reads(*s).unwrap_or(false)),
        };
        match next {
            Some(s) => lo = s,
            None => hi = mid,
        }
    }
    Some((lo + 1) * 512)
}

/// Where Haiku publishes disks that are no disk of this machine's: RAM
/// disks (`ram_disk.h`'s `RAM_DISK_RAW_DEVICE_BASE_NAME`, "disk/virtual/ram")
/// and disk images registered as devices (KFileDiskDevice.cpp's
/// kFileDevicesDir, "/dev/disk/virtual/files").  The rest of
/// /dev/disk/virtual is disks: virtio-blk's, at
/// /`dev/disk/virtual/virtio_block/N/raw` (`virtio_block.cpp`), and the
/// network disks' (nbd, `remote_disk`), as Linux lists its nbd devices.
const NOT_DISKS: [&str; 2] = ["/dev/disk/virtual/ram", "/dev/disk/virtual/files"];

/// The components of /dev/disk paths with an underscore in them, which
/// `name_of`'s underscores don't take apart again: virtio-blk's and
/// `remote_disk`'s directories.
const UNDERSCORED: [&str; 2] = ["virtio_block", "remote_disk"];

/// Every whole disk: /dev/disk/BUS/.../raw, but RAM disks and disk images
/// (`NOT_DISKS`).
pub fn disks(sys: &Sys) -> Vec<RawDisk> {
    fn walk(sys: &Sys, dir: &str, depth: usize, out: &mut Vec<String>) {
        if depth > 6 {
            return;
        }
        for e in sys.list(dir) {
            let p = format!("{dir}/{e}");
            if e == "raw" {
                out.push(dir.to_string());
            } else if sys.is_dir(&p) && !NOT_DISKS.contains(&p.as_str()) {
                walk(sys, &p, depth + 1, out);
            }
        }
    }
    let mut dirs = Vec::new();
    walk(sys, "/dev/disk", 0, &mut dirs);
    dirs.sort_by(|a, b| crate::sys::natural_cmp(a, b));
    dirs.into_iter()
        .filter_map(|dir| {
            let path = format!("{dir}/raw");
            let Some(size) = probe_size(&sys.p(&path)) else {
                sys.warn(format!("{path}: nothing can be read: {}", super::NO_DISK));
                return None;
            };
            Some(RawDisk {
                name: name_of(&dir),
                path,
                size,
                sector: 512,
                model: None,
                serial: None,
            })
        })
        .collect()
}

/// "`scsi_2_0_0`" for /dev/disk/scsi/2/0/0.
pub fn name_of(dir: &str) -> String {
    dir.trim_start_matches("/dev/disk/").replace('/', "_")
}

/// /dev/disk/scsi/2/0/0 for "`scsi_2_0_0`", and
/// /`dev/disk/virtual/virtio_block/0` for "`virtual_virtio_block_0`" (the
/// UNDERSCORED components kept whole).
pub fn dir_of(name: &str) -> String {
    let mut path = name.replace('_', "/");
    for c in UNDERSCORED {
        path = path.replace(&c.replace('_', "/"), c);
    }
    format!("/dev/disk/{path}")
}

/// A name for a /dev/disk node, as the report and load's scan name disks:
/// a whole disk's raw device (/dev/disk/scsi/2/3/0/raw) or its directory
/// is the disk's name (`name_of`: `scsi_2_3_0`); any other node its path's
/// components joined (/dev/disk/scsi/2/3/0/0, as df names a mount's
/// device: `scsi_2_3_0_0`; under /dev/disk/virtual the same,
/// `virtual_virtio_block_0_0`).  For a partition that is the scan's name
/// (`part_name`: the table's number less one) only where Haiku's index of
/// it is that, as for primary partitions with no empty slot before them;
/// a logical one's node (0_1, 1_0) or one after a gap names no partition
/// the scan has, so load tells the disk a mount is on by its directory
/// (`load::target`'s `haiku_node_of`), not by this name.  None for a path
/// outside /dev/disk, for /dev/disk itself, and for one with an empty, `.`
/// or `..` component.
pub fn dev_name(spec: &str) -> Option<String> {
    let rest = spec.strip_prefix("/dev/disk/")?.trim_end_matches('/');
    let rest = rest.strip_suffix("/raw").unwrap_or(rest);
    if rest.is_empty()
        || rest == "raw"
        || rest.split('/').any(|c| c.is_empty() || c == "." || c == "..")
    {
        return None;
    }
    Some(name_of(&format!("/dev/disk/{rest}")))
}

/// Partition `n` (from 1, the table's) of disk `disk` (`name_of`'s name), as
/// the report names it: Haiku numbers a disk's partitions from 0.
pub fn part_name(disk: &str, n: u32) -> String {
    format!("{disk}_{}", n.saturating_sub(1))
}

/// Partition `n` (1-based, as the table numbers it) of a disk: Haiku numbers
/// them from 0.
pub fn part_path(disk: &str, n: u32) -> String {
    format!("{}/{}", dir_of(disk), n.saturating_sub(1))
}

/// df's volumes: (mount point, file system type, device).
pub fn parse_df(text: &str) -> Vec<(String, String, String)> {
    parse_df_lines(text.lines().map(strip_escapes).collect())
}

/// `parse_df`, a mount point longer than df's column (17 characters) read
/// too: df follows it with a line of the column's padding before its
/// type's line (haiku6's /boot/system/cache/tmp/bko-repo, RT14 rt17a), so
/// blank lines are skipped.  load's scan reads mounts so, for every
/// stage: every mount point past 17 characters, which it missed before, is
/// seen now, the backup's (its disk is refused) and load's own under
/// --target past /mnt/bko-target itself (/mnt/bko-target/boot/efi), so
/// the targets' `mounted`, the scan's `in_use` (never for what's under
/// --target) and status's, close's and the refusals' reading of mounts
/// take them in; nothing it writes changes.  The report keeps
/// `parse_df`'s reading for now, as a change there would change the
/// layout a backup records (restore fidelity: the user's call).
pub fn parse_df_wrapped(text: &str) -> Vec<(String, String, String)> {
    parse_df_lines(
        text.lines()
            .map(strip_escapes)
            .filter(|l| !l.trim().is_empty())
            .collect(),
    )
}

fn strip_escapes(s: &str) -> String {
    let mut o = String::new();
    let mut esc = false;
    for c in s.chars() {
        if c == '\u{1b}' {
            esc = true;
        } else if esc {
            if c.is_ascii_alphabetic() {
                esc = false;
            }
        } else {
            o.push(c);
        }
    }
    o
}

fn parse_df_lines(lines: Vec<String>) -> Vec<(String, String, String)> {
    let mut out = Vec::new();
    for w in lines.windows(2) {
        let mp = w[0].trim();
        if !mp.starts_with('/') || w[0].starts_with(' ') {
            continue;
        }
        let f: Vec<&str> = w[1].split_whitespace().collect();
        if let (Some(ty), Some(dev)) = (f.first(), f.last().filter(|d| d.starts_with("/dev/"))) {
            out.push((mp.to_string(), ty.to_string(), dev.to_string()));
        }
    }
    out
}

/// The size, free and available bytes of the volume mounted at TARGET
/// (RT10m): `df TARGET`'s detailed form, which gives the exact block size
/// and counts (the table's are rounded, "16.0 GiB").  Its `Mounted at` must
/// be TARGET: df names the volume a path is on, so a volume not mounted
/// there any more would give another's.  BFS keeps no blocks back for
/// root, so what's available is what's free.  Checked on haiku6
/// (hrev59866): "   Block Size:    2.0 KiB (2048 byte)", " Total Blocks:
/// 16.0 GiB (8388096 blocks)", "  Free Blocks:   13.4 GiB (7038887
/// blocks)".
pub fn usage(sys: &Sys, target: &str) -> Option<(u64, u64, u64)> {
    parse_df_volume(&sys.run("df", &[target])?, target)
}

/// `usage`'s parse of `df PATH`'s detailed form, for the volume at TARGET.
pub fn parse_df_volume(text: &str, target: &str) -> Option<(u64, u64, u64)> {
    let field = |name: &str| -> Option<&str> {
        text.lines()
            .find_map(|l| l.trim_start().strip_prefix(name)?.strip_prefix(':'))
            .map(str::trim)
    };
    // The figure in brackets: "(2048 byte)", "(8388096 blocks)".
    let exact = |name: &str| -> Option<u64> {
        let v = field(name)?;
        let inner = &v[v.rfind('(')? + 1..];
        inner.split_whitespace().next()?.parse().ok()
    };
    if field("Mounted at")? != target {
        return None;
    }
    let bs = exact("Block Size")?;
    let (blocks, free) = (exact("Total Blocks")?, exact("Free Blocks")?);
    if bs == 0 || free > blocks {
        return None;
    }
    let (total, free) = (blocks.checked_mul(bs)?, free.checked_mul(bs)?);
    Some((total, free, free))
}

pub fn report(
    sys: &Sys,
    fam: Family,
    os: Option<&crate::osrel::OsRelease>,
    generated: &str,
) -> Value {
    let hostname = sys.run("hostname", &[]).map(|s| s.trim().to_string());
    let df = parse_df(&super::listed(sys, "df", &[], super::NO_MOUNTS));
    let dev_name = |dev: &str| -> Option<String> {
        let (dir, idx) = dev.rsplit_once('/')?;
        Some(format!("{}_{idx}", name_of(dir)))
    };
    let mounted_at = |name: &str| -> Vec<String> {
        df.iter()
            .filter(|m| dev_name(&m.2).as_deref() == Some(name))
            .map(|m| m.0.clone())
            .collect()
    };
    let mut all: Vec<(RawDisk, Option<crate::parttable::Table>, Vec<Value>)> = Vec::new();
    for d in disks(sys) {
        let Ok(src) = FileSource::open_sized(&sys.p(&d.path), d.size) else {
            sys.warn(format!("{}: can't read the disk", d.path));
            continue;
        };
        let name = d.name.clone();
        let (t, found) = read_disk(&src, &d, &|n, _| part_name(&name, n));
        sys.warn_unread(&d.path, &src);
        // An ESP not mounted (so not in the backup) is kept as its bytes,
        // as the other systems' dumps keep theirs (super::esp_image): load
        // writes it back with the table instead of formatting it empty.
        let parts: Vec<Value> = found
            .iter()
            .map(|f| {
                let mut extra = Obj::new();
                super::esp_image(&src, f, &mounted_at(&f.name), &mut extra);
                found_json(f, mounted_at(&f.name), extra)
            })
            .collect();
        all.push((d, t, parts));
    }
    let mut disks_json = Vec::new();
    for (d, t, parts) in all {
        let mut o = super::disk_obj(&d, "disk", Obj::new())
            .set("partition_table", super::table_json(t.as_ref(), &d))
            .set("partitions", parts);
        if let Some(t) = &t {
            o.put("boot_code", super::boot_code_json(t));
        }
        o.put("mounted_at", mounted_at(&d.name));
        disks_json.push(o.build());
    }
    let mut mounts_json: Vec<Value> = df
        .iter()
        .map(|m| {
            Obj::new()
                .set("target", m.0.as_str())
                .set("source", m.2.as_str())
                .set("fstype", m.1.as_str())
                .set("device", dev_name(&m.2))
                .build()
        })
        .collect();
    // Each mount's size and space used (RT10m).
    super::add_usage(&mut mounts_json, |t| usage(sys, t));
    // The boot volume, mounted at /boot, is the restored system's /.
    let fstab: Vec<Value> = df
        .iter()
        .filter(|m| m.0 == "/boot" && m.1 == "bfs")
        .map(|m| {
            Obj::new()
                .set("spec", m.2.as_str())
                .set("file", "/")
                .set("type", "bfs")
                .set("options", "")
                .set("freq", 0)
                .set("passno", 0)
                .set("resolves_to", dev_name(&m.2))
                .set("made_up", true)
                .build()
        })
        .collect();
    let storage = Obj::new()
        .set("disks", disks_json)
        .set("mounts", mounts_json)
        .set("swaps", Vec::<Value>::new())
        .set("fstab", fstab);
    let boot = Obj::new().set(
        "loader",
        Obj::new().set("name", "haiku").set("firmware", "bios").set(
            "evidence",
            vec!["Haiku's MBR and BFS boot block (makebootable)".to_string()],
        ),
    );
    super::frame(sys, fam, os, generated, hostname, "bios", storage, boot)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A disk of `n` sectors whose `bad` ones fail to read.
    fn disk(n: u64, bad: &[u64]) -> impl Fn(u64) -> std::io::Result<bool> + '_ {
        move |s| {
            if bad.contains(&s) {
                Err(std::io::Error::from_raw_os_error(5))
            } else {
                Ok(s < n)
            }
        }
    }

    #[test]
    fn probe_size_past_bad_sectors() {
        let n = 1_000_003;
        assert_eq!(probe_size_by(disk(n, &[])), Some(n * 512));
        // The sectors the halving reads on a sound disk, below its end.
        let seen = std::cell::RefCell::new(Vec::new());
        probe_size_by(|s| {
            seen.borrow_mut().push(s);
            disk(n, &[])(s)
        });
        let probed: Vec<u64> = seen
            .into_inner()
            .into_iter()
            .filter(|s| *s > 0 && *s < n)
            .collect();
        assert!(probed.len() > 5);
        for s in probed {
            // One bad sector, or a run of five, at a sector it reads, with
            // sound ones after it (a bad last sector reads as the end).
            if s + 1 < n {
                assert_eq!(
                    probe_size_by(disk(n, &[s])),
                    Some(n * 512),
                    "bad sector {s}"
                );
            }
            if s + 16 < n {
                let run: Vec<u64> = (s..s + 5).collect();
                assert_eq!(
                    probe_size_by(disk(n, &run)),
                    Some(n * 512),
                    "bad run at {s}"
                );
            }
        }
        // A device that fails past its end, rather than reading short.
        let fails_past = |s: u64| {
            if s < n {
                Ok(true)
            } else {
                Err(std::io::Error::from_raw_os_error(6))
            }
        };
        assert_eq!(probe_size_by(fails_past), Some(n * 512));
        assert_eq!(probe_size_by(disk(n, &[0])), None);
        assert_eq!(probe_size_by(disk(0, &[])), None);
    }

    #[test]
    fn names_and_df() {
        assert_eq!(name_of("/dev/disk/scsi/2/0/0"), "scsi_2_0_0");
        assert_eq!(dir_of("scsi_2_0_0"), "/dev/disk/scsi/2/0/0");
        assert_eq!(part_path("scsi_3_0_0", 1), "/dev/disk/scsi/3/0/0/0");
        let t = "\u{1b}[1mVolume\u{1b}[0m\n Type        Total      Free      Flags   Used%  Device\n----------- ---------- --------- ------- ------ -------------------\n\u{1b}[1m/boot             \u{1b}[0m\n        bfs   16.0 GiB  13.4 GiB QAM-P-W    16% /dev/disk/scsi/2/0/0/0  \n\u{1b}[1m/boot/system      \u{1b}[0m\n  packagefs          0         0 QAM-P--   100%                         \n";
        assert_eq!(
            parse_df(t),
            vec![(
                "/boot".into(),
                "bfs".into(),
                "/dev/disk/scsi/2/0/0/0".into()
            )]
        );
        // haiku6's df with the repository mounted at /tmp/bko-repo (/tmp is
        // /boot/system/cache/tmp): the long mount point wraps (RT14 rt17a).
        let t = "\u{1b}[1mVolume\u{1b}[0m\n Type        Total      Free      Flags   Used%  Device\n----------- ---------- --------- ------- ------ -------------------\n\u{1b}[1m/boot             \u{1b}[0m\n        bfs  875.0 MiB 226.0 MiB QAM-P-W    74% /dev/disk/scsi/2/0/0/0  \n\u{1b}[1m/boot/system      \u{1b}[0m\n  packagefs          0         0 QAM-P--   100%                         \n\u{1b}[1m/boot/home/config \u{1b}[0m\n  packagefs          0         0 QAM-P--   100%                         \n\u{1b}[1m/boot/system/cache/tmp/bko-repo \n                  \u{1b}[0m\n        bfs   16.0 GiB  11.8 GiB QAM-P--    26% /dev/disk/scsi/2/3/0/0  \n";
        // (The report's reading, as before: the wrapped one isn't read.)
        assert_eq!(parse_df(t).len(), 1);
        let got = parse_df_wrapped(t);
        assert_eq!(
            got.iter().map(|m| (m.0.as_str(), m.2.as_str())).collect::<Vec<_>>(),
            [
                ("/boot", "/dev/disk/scsi/2/0/0/0"),
                ("/boot/system/cache/tmp/bko-repo", "/dev/disk/scsi/2/3/0/0"),
            ]
        );
        assert_eq!(dev_name(&got[1].2).as_deref(), Some("scsi_2_3_0_0"));
    }

    /// RT10m: `df /boot`'s detailed form on haiku6 (hrev59866), exact to
    /// the block; another volume's answer, or a broken one, gives none.
    #[test]
    fn df_volume() {
        let t = "   Device No.: 3\n   Mounted at: /boot\n  Volume Name: \"Haiku\"\n  File System: bfs\n       Device: /dev/disk/scsi/2/0/0/0\n        Flags: QAM-P-W\n     I/O Size:   64.0 KiB (65536 byte)\n   Block Size:    2.0 KiB (2048 byte)\n Total Blocks:   16.0 GiB (8388096 blocks)\n  Used Blocks:    2.6 GiB (1349209 blocks)\n  Free Blocks:   13.4 GiB (7038887 blocks)\n      Usage %:   16.1 %\n  Total Nodes: 0\n   Used Nodes: 0\n   Free Nodes: 0\n   Root Inode: 524288\n";
        assert_eq!(
            parse_df_volume(t, "/boot"),
            Some((8_388_096 * 2048, 7_038_887 * 2048, 7_038_887 * 2048))
        );
        assert_eq!(parse_df_volume(t, "/Data"), None);
        assert_eq!(parse_df_volume(&t.replace("(7038887 blocks)", "(9388096 blocks)"), "/boot"), None);
        assert_eq!(parse_df_volume(&t.replace(" Total Blocks", " Blocks"), "/boot"), None);
        assert_eq!(parse_df_volume("", "/boot"), None);
    }

    /// `RustAudit1` H9-01: a virtio-blk disk (/`dev/disk/virtual/virtio_block`/
    /// N/raw) is a disk, its name goes back to its directory, and its
    /// partitions are its own; RAM disks and registered disk images under
    /// /dev/disk/virtual still aren't disks.
    #[test]
    fn virtio_disks_are_disks() {
        let t = crate::testutil::Tree::new("haiku-virtio");
        let disk = vec![0u8; 8192];
        for d in [
            "ata/0/master",
            "virtual/virtio_block/0",
            "virtual/virtio_block/1",
            "virtual/ram/0",
            "virtual/files/0",
        ] {
            t.file(&format!("/dev/disk/{d}/raw"), disk.clone());
        }
        t.file("/dev/disk/virtual/ram/control", "");
        let sys = Sys::new(t.root(), Box::new(crate::sys::FakeRunner::default()), true);
        let names: Vec<String> = disks(&sys).into_iter().map(|d| d.name).collect();
        assert_eq!(
            names,
            [
                "ata_0_master",
                "virtual_virtio_block_0",
                "virtual_virtio_block_1"
            ]
        );
        assert_eq!(
            dir_of("virtual_virtio_block_0"),
            "/dev/disk/virtual/virtio_block/0"
        );
        assert_eq!(
            dir_of(&name_of("/dev/disk/virtual/remote_disk/0")),
            "/dev/disk/virtual/remote_disk/0"
        );
        assert_eq!(
            part_path("virtual_virtio_block_1", 2),
            "/dev/disk/virtual/virtio_block/1/1"
        );
        assert_eq!(dir_of("ata_0_master"), "/dev/disk/ata/0/master");
    }

    /// An ESP that isn't mounted is kept as its bytes (`esp_image`), as the
    /// other systems' dumps keep theirs, so load writes it back with the
    /// table rather than formatting it empty; a mounted one isn't.
    #[test]
    fn an_unmounted_esp_is_imaged() {
        use crate::parttable::build::mbr_entry;
        let mut img = vec![0u8; 8192 * 512];
        mbr_entry(&mut img[..512], 0, 0x80, 0xeb, 2048, 2048);
        mbr_entry(&mut img[..512], 1, 0, 0xef, 4096, 4096);
        img[510] = 0x55;
        img[511] = 0xaa;
        img[4096 * 512..8192 * 512].copy_from_slice(&crate::probe::fat::sample::fat16(
            4096,
            0x1a2b_3c4d,
            "EFI",
        ));
        let df = |esp: bool| {
            // df's layout: a volume's mount point, then its type ... device.
            let mut t = "Volume\n Type Total Free Flags Used% Device\n/boot\n bfs 1.0 MiB 0.5 MiB QAM-P-W 50% /dev/disk/scsi/2/0/0/0\n".to_string();
            if esp {
                t += "/EFI\n fat 2.0 MiB 1.0 MiB QAM-P-W 50% /dev/disk/scsi/2/0/0/1\n";
            }
            t
        };
        for mounted in [false, true] {
            let t = crate::testutil::Tree::new("haiku-esp");
            t.file("/dev/disk/scsi/2/0/0/raw", img.clone());
            let boot = "   Mounted at: /boot\n   Block Size:    2.0 KiB (2048 byte)\n Total Blocks:    1.0 MiB (512 blocks)\n  Free Blocks:    0.5 MiB (256 blocks)\n";
            let sys = Sys::new(
                t.root(),
                Box::new(
                    crate::sys::FakeRunner::default()
                        .with("df", &df(mounted))
                        .with("df /boot", boot),
                ),
                true,
            );
            let v = report(&sys, Family::Haiku, None, "x");
            let p = |i: &str, k: &str| {
                v.at(&["storage", "disks", "0", "partitions", i, k])
                    .cloned()
            };
            assert_eq!(
                p("1", "content")
                    .and_then(|c| c.get("type").and_then(Value::as_str).map(str::to_string))
                    .as_deref(),
                Some("vfat")
            );
            assert_eq!(
                p("1", "esp_image").is_some(),
                !mounted,
                "mounted: {mounted}"
            );
            assert!(p("0", "esp_image").is_none());
            // The mounts' figures (RT10m): /boot's from `df /boot`; the
            // ESP's df gave none.
            let m = |i: &str, k: &str| v.at(&["storage", "mounts", i, k]).and_then(Value::as_u64);
            assert_eq!(m("0", "size_bytes"), Some(512 * 2048));
            assert_eq!(m("0", "used_bytes"), Some(256 * 2048));
            assert_eq!(m("0", "available_bytes"), Some(256 * 2048));
            assert_eq!(m("1", "size_bytes"), None);
        }
    }

    /// Audit other-6: an unmounted ESP too big to keep (over `ESP_IMAGE_MAX`
    /// of files, or over 4 GiB) is said, by the dump or by load's plan,
    /// which otherwise formats it empty and reports success.
    #[test]
    #[ignore = "other-6: an Haiku ESP too big to image is formatted empty unsaid"]
    fn an_esp_too_big_to_image_is_said() {
        use crate::load::{Parsed, Stage, commands, layout::Layout, target::Mapping};
        use crate::parttable::build::mbr_entry;
        let os = crate::osrel::parse("ID=haiku\n");
        let mut silent = Vec::new();
        // 70 MiB, every sector in use; and 5 GiB, sparse but for its FAT.
        for (sectors, filled) in [(143_360u32, true), (10_485_760, false)] {
            let fat = crate::probe::fat::sample::fat32(sectors, 0x1a2b_3c4d, "EFI");
            let end = 4096 * 512 + fat.len();
            let mut img = vec![
                0u8;
                if filled {
                    (4096 + sectors) as usize * 512
                } else {
                    end
                }
            ];
            mbr_entry(&mut img[..512], 0, 0x80, 0xeb, 2048, 2048);
            mbr_entry(&mut img[..512], 1, 0, 0xef, 4096, sectors);
            img[510] = 0x55;
            img[511] = 0xaa;
            let bfs = crate::probe::bfs::sample::image("Haiku");
            img[2048 * 512..2048 * 512 + bfs.len()].copy_from_slice(&bfs);
            img[4096 * 512..end].copy_from_slice(&fat);
            img[end..].fill(0xa5);
            let t = crate::testutil::Tree::new("haiku-big-esp");
            t.file("/dev/disk/scsi/2/0/0/raw", img);
            std::fs::OpenOptions::new()
                .write(true)
                .open(t.p("/dev/disk/scsi/2/0/0/raw"))
                .unwrap()
                .set_len(u64::from(4096 + sectors) * 512)
                .unwrap();
            let df = "Volume\n Type Total Free Flags Used% Device\n/boot\n bfs 1.0 MiB 0.5 MiB QAM-P-W 50% /dev/disk/scsi/2/0/0/0\n";
            let boot = "   Mounted at: /boot\n   Block Size:    2.0 KiB (2048 byte)\n Total Blocks:    1.0 MiB (512 blocks)\n  Free Blocks:    0.5 MiB (256 blocks)\n";
            let sys = Sys::new(
                t.root(),
                Box::new(
                    crate::sys::FakeRunner::default()
                        .with("df", df)
                        .with("df /boot", boot),
                ),
                true,
            );
            let v = report(&sys, Family::Haiku, Some(&os), "2026-12-14T00:00:00Z");
            let esp = v.at(&["storage", "disks", "0", "partitions", "1"]).unwrap();
            // The fixture: a FAT ESP, mounted nowhere.
            assert_eq!(
                esp.at(&["content", "type"]).and_then(Value::as_str),
                Some("vfat")
            );
            assert_eq!(
                esp.get("mounted_at"),
                Some(&Value::from(Vec::<String>::new()))
            );
            let l = Layout::from_json(v.clone()).unwrap();
            let Ok(Parsed::Run(o)) = crate::load::parse_args(&["l.json".to_string()]) else {
                unreachable!()
            };
            let b = commands::build(
                &l,
                &o,
                &Mapping {
                    pairs: vec![(l.disks[0].name.clone(), "sdq".into())],
                    ..Mapping::default()
                },
            );
            let warnings: Vec<String> = v
                .get("warnings")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(|w| w.as_str().map(str::to_string))
                .collect();
            let said = warnings.iter().chain(&b.problems).any(|w| {
                w.contains("ESP") || w.contains("scsi_2_0_0_1") || w.contains("/scsi/2/0/0/1")
            });
            if esp.get("esp_image").is_none() && !said {
                let format: Vec<String> = b
                    .stage(Stage::Format)
                    .iter()
                    .filter(|c| !c.is_note() && c.argv.join(" ").contains("/sdq/1"))
                    .map(|c| c.argv.join(" "))
                    .collect();
                silent.push(format!(
                    "{} MiB ESP: esp_image_too_big {:?}, dump warnings {warnings:?}, plan problems {:?}, notes {:?}, format {format:?}",
                    sectors / 2048,
                    esp.get("esp_image_too_big"),
                    b.problems,
                    b.notes
                ));
            }
        }
        assert!(silent.is_empty(), "{silent:#?}");
    }

    /// Haiku's lsindex for a boot volume with BFS's own indices and, after
    /// them, `ADDED`: (mkindex's type word, lsindex's, the name).  Any other
    /// program is `0`'s.
    struct Indices(crate::sys::FakeRunner);

    const ADDED: [(&str, &str, &str); 3] = [
        ("string", "Text", "MAIL:from"),
        ("string", "Text", "META:name"),
        ("int", "Int-32", "PROJECT:number"),
    ];

    impl crate::sys::Runner for Indices {
        fn run(&self, prog: &str, args: &[&str]) -> Option<String> {
            if prog.rsplit('/').next() != Some("lsindex") {
                return self.0.run(prog, args);
            }
            let has = |a: &str, b: &str| args.contains(&a) || args.contains(&b);
            // src/bin/lsindex.cpp's listings: --mkindex, -l, or the names.
            Some(
                [
                    ("string", "Text", "BEOS:APP_SIG"),
                    ("llong", "Int-64", "last_modified"),
                    ("string", "Text", "name"),
                    ("llong", "Int-64", "size"),
                ]
                .iter()
                .chain(&ADDED)
                .map(|(word, ty, name)| {
                    if args.contains(&"--mkindex") {
                        format!("mkindex -t {word} '{name}'\n")
                    } else if has("-l", "--long") {
                        format!("{ty:>16}  11/08/2026 02:00 PM  {:>8} {name}\n", 2048)
                    } else {
                        format!("{name}\n")
                    }
                })
                .collect(),
            )
        }
    }

    /// Audit r2bsd-6: the indices added to a BFS volume (mail's, People's,
    /// the user's own `mkindex`) are on the restored one: without them a
    /// query on those attributes finds nothing.
    #[test]
    #[ignore = "r2bsd-6: Haiku BFS indices are not made again"]
    fn audit_r2bsd_6_bfs_indices_are_made_again() {
        use crate::load::{Parsed, Stage, commands, layout::Layout, target::Mapping};
        use crate::parttable::build::mbr_entry;
        let mut img = vec![0u8; 8192 * 512];
        mbr_entry(&mut img[..512], 0, 0x80, 0xeb, 2048, 4096);
        let bfs = crate::probe::bfs::sample::image("Haiku");
        img[2048 * 512..2048 * 512 + bfs.len()].copy_from_slice(&bfs);
        let t = crate::testutil::Tree::new("haiku-indices");
        t.file("/dev/disk/scsi/2/0/0/raw", img);
        let df = "Volume\n Type Total Free Flags Used% Device\n/boot\n bfs 1.0 MiB 0.5 MiB QAM-P-W 50% /dev/disk/scsi/2/0/0/0\n";
        let boot = "   Mounted at: /boot\n   Block Size:    2.0 KiB (2048 byte)\n Total Blocks:    1.0 MiB (512 blocks)\n  Free Blocks:    0.5 MiB (256 blocks)\n";
        let sys = Sys::new(
            t.root(),
            Box::new(Indices(
                crate::sys::FakeRunner::default()
                    .with("df", df)
                    .with("df /boot", boot),
            )),
            true,
        );
        let os = crate::osrel::parse("ID=haiku\n");
        let v = report(&sys, Family::Haiku, Some(&os), "2026-12-14T00:00:00Z");
        let l = Layout::from_json(v.clone()).unwrap();
        let Ok(Parsed::Run(o)) = crate::load::parse_args(&["l.json".to_string()]) else {
            unreachable!()
        };
        let b = commands::build(
            &l,
            &o,
            &Mapping {
                pairs: vec![("scsi_2_0_0".into(), "scsi_3_0_0".into())],
                ..Mapping::default()
            },
        );
        let steps: Vec<String> = [
            Stage::Partition,
            Stage::Assemble,
            Stage::Format,
            Stage::Mount,
            Stage::Restore,
            Stage::Boot,
        ]
        .iter()
        .flat_map(|&s| b.stage(s))
        .filter(|c| !c.is_note())
        .map(|c| match &c.stdin {
            Some(text) => format!("{} {text}", c.argv.join(" ")),
            None => c.argv.join(" "),
        })
        .collect();
        // The fixture: the boot volume is made and mounted, with no problem.
        assert_eq!(b.problems, Vec::<String>::new());
        assert!(
            steps.iter().any(|s| s.starts_with("mkfs -t bfs ")),
            "{steps:#?}"
        );
        let lost: Vec<&str> = ADDED
            .iter()
            .map(|a| a.2)
            .filter(|name| {
                !steps
                    .iter()
                    .any(|s| s.contains("mkindex") && s.contains(name))
            })
            .collect();
        assert!(
            lost.is_empty(),
            "the source's indices {lost:?} are not made on the restored volume: in the dump: {}, warnings {:?}, notes {:?}, {steps:#?}",
            lost.iter().any(|n| v.compact().contains(n)),
            v.get("warnings"),
            b.notes
        );
    }
}
