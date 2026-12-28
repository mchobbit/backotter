//! Haiku's report: disks under /dev/disk (each a directory with "raw", and
//! a node per partition, numbered from 0), the MBR read off the raw disk,
//! BFS, and the volume Haiku boots from, which it mounts at /boot: the
//! restored system's root.  Haiku has no fstab: the report makes up one
//! line, the boot volume's, for load to mount it.

use super::{Family, RawDisk, found_json, read_disk};
use crate::bytes::FileSource;
use crate::json::{Obj, Value};
use crate::load::codes::{Problem, ProblemCode};
use crate::load::layout::{Disk, Layout, Part, TableKind, device_in};
use crate::parttable::Table;
use crate::sys::Sys;
use std::os::unix::fs::FileExt;

/// A raw device's size, where it reports none (Haiku's raw disks stat as
/// empty): the end of what reads, found by halving.
pub fn probe_size(path: &std::path::Path) -> Option<u64> {
    let disk = std::fs::File::open(path).ok()?;
    probe_size_by(|sector| {
        let mut buf = [0; 512];
        Ok(disk.read_at(&mut buf, sector * 512)? == buf.len())
    })
}

/// `probe_size`'s halving over `reads(sector)`: Ok(true) a whole sector read,
/// Ok(false) a short one (the end), Err an error.  An error is past the end
/// too (a raw device may fail there rather than read short), unless a
/// sector further on reads: then it was a bad sector below the end, and the
/// halving goes on from the one that read (`RustAudit1` H9-10).
fn probe_size_by(reads: impl Fn(u64) -> std::io::Result<bool>) -> Option<u64> {
    // autorewritten
    let is_sound = |sector: u64| reads(sector).unwrap_or(false);
    if !is_sound(0) {
        return None;
    }
    // `last` reads; `end` doesn't, or is past any disk (512 TiB).
    let (mut last, mut end) = (0u64, 1u64 << 40);
    while last + 1 < end {
        let mid = last.midpoint(end);
        let sound = match reads(mid) {
            Ok(whole) => whole.then_some(mid),
            // Bad sectors come in runs: look 1, 2, 4, ... sectors on.
            Err(_) => (0..32)
                .map(|k| mid + (1 << k))
                .take_while(|&sector| sector < end)
                .find(|&sector| is_sound(sector)),
        };
        match sound {
            Some(sector) => last = sector,
            None => end = mid,
        }
    }
    Some((last + 1) * 512)
}

/// Where Haiku publishes disks that are no disk of this machine's: RAM
/// disks (`ram_disk.h`'s `RAM_DISK_RAW_DEVICE_BASE_NAME`, "disk/virtual/ram")
/// and disk images registered as devices (KFileDiskDevice.cpp's
/// kFileDevicesDir, "/dev/disk/virtual/files").  The rest of
/// /dev/disk/virtual is disks: virtio-blk's, at
/// `/dev/disk/virtual/virtio_block/N/raw` (`virtio_block.cpp`), and the
/// network disks' (nbd, `remote_disk`), as Linux lists its nbd devices.
const NOT_DISKS: [&str; 2] = ["/dev/disk/virtual/ram", "/dev/disk/virtual/files"];

/// The components of /dev/disk paths with an underscore in them, which
/// `dir_of` must not take apart: virtio-blk's and `remote_disk`'s directories.
const UNDERSCORED: [&str; 2] = ["virtio_block", "remote_disk"];

/// Every whole disk: /dev/disk/BUS/.../raw, but RAM disks and disk images
/// (`NOT_DISKS`).
pub fn disks(sys: &Sys) -> Vec<RawDisk> {
    // autorewritten
    fn walk(sys: &Sys, dir: &str, depth: usize, found: &mut Vec<String>) {
        // autorewritten
        if depth > 6 {
            return;
        }
        for entry in sys.list(dir) {
            let path = format!("{dir}/{entry}");
            if entry == "raw" {
                found.push(dir.to_string());
            } else if sys.is_dir(&path) && !NOT_DISKS.contains(&path.as_str()) {
                walk(sys, &path, depth + 1, found);
            }
        }
    }
    let mut dirs = Vec::new();
    walk(sys, "/dev/disk", 0, &mut dirs);
    dirs.sort_by(|a, b| crate::sys::natural_cmp(a, b));
    dirs.iter()
        .filter_map(|dir| {
            let path = format!("{dir}/raw");
            let Some(size) = probe_size(&sys.p(&path)) else {
                sys.warn(format!("{path}: nothing can be read: {}", super::NO_DISK));
                return None;
            };
            Some(RawDisk {
                name: name_of(dir),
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
/// `/dev/disk/virtual/virtio_block/0` for "`virtual_virtio_block_0`" (the
/// UNDERSCORED components kept whole).
pub fn dir_of(name: &str) -> String {
    let mut path = name.replace('_', "/");
    for whole in UNDERSCORED {
        path = path.replace(&whole.replace('_', "/"), whole);
    }
    format!("/dev/disk/{path}")
}

/// A name for a /dev/disk node, as the report and load's scan name disks:
/// a whole disk's raw device (/dev/disk/scsi/2/3/0/raw) or its directory
/// is the disk's name (`name_of`: `scsi_2_3_0`); any other node its path's
/// components joined (/dev/disk/scsi/2/3/0/0, as df names a mount's
/// device: `scsi_2_3_0_0`; under /dev/disk/virtual the same,
/// `virtual_virtio_block_0_0`).  For a partition that is the scan's name
/// (`part_name`), a logical one's (`1_0`) too.  None for a path outside
/// /dev/disk, for /dev/disk itself, and for one with an empty, `.` or `..`
/// component.
pub fn dev_name(spec: &str) -> Option<String> {
    let node = spec.strip_prefix("/dev/disk/")?.trim_end_matches('/');
    let node = node.strip_suffix("/raw").unwrap_or(node);
    let odd = node == "raw" || node.split('/').any(|c| matches!(c, "" | "." | ".."));
    (!odd).then(|| name_of(node))
}

/// An entry of a partition table, as `leaf` numbers it.
struct Entry {
    number: u32,
    start: u64,
    extended: bool,
    logical: bool,
    /// Haiku makes a partition of it (`shown`); of a logical one, if it does
    /// of the extended one it is in.
    shown: bool,
}

/// Whether Haiku makes a partition of an entry of a disk of END sectors: of a
/// GPT's unless it starts at sector 0 or goes past the disk's end (gpt.cpp's
/// `efi_gpt_scan_partition`), of an MBR's primary one if it starts on the
/// disk and its boot flag is one, 0 or 0x80 (FLAG; PartitionMapParser.cpp's
/// `_ParsePrimary`).
fn shown(gpt: bool, start: u64, sectors: u64, flag: bool, end: u64) -> bool {
    if gpt {
        start != 0 && start.saturating_add(sectors) <= end
    } else {
        flag && start < end
    }
}

/// The name of partition `n`'s node (the table's number) in its disk's
/// directory.  Haiku numbers from 0 the partitions it makes of a table, so
/// an empty entry takes no number, nor one it skips (gpt.cpp's
/// `efi_gpt_scan_partition`, intel.cpp's `pm_scan_partition`); a logical
/// one's, from 0 in its extended partition, goes after that one's: `1_0`
/// (`ep_scan_partition`, KPartition.cpp's `GetFileName`).  None when Haiku
/// makes none of it.
fn leaf(entries: &[Entry], n: u32) -> Option<String> {
    // autorewritten
    let entry = entries.iter().find(|e| e.number == n && e.shown)?;
    let before = entries.iter().filter(|e| e.number < n && e.shown);
    if !entry.logical {
        return Some(before.filter(|e| !e.logical).count().to_string());
    }
    let parent = extended_around(entries, entry)?;
    let index = before
        .filter(|e| e.logical && extended_around(entries, e) == Some(parent))
        .count();
    Some(format!("{}_{index}", leaf(entries, parent)?))
}

/// The number of the extended partition that LOGICAL is in: the last to start
/// before it.
fn extended_around(entries: &[Entry], logical: &Entry) -> Option<u32> {
    entries
        .iter()
        .filter(|e| e.extended && !e.logical && e.start < logical.start)
        .max_by_key(|e| e.start)
        .map(|e| e.number)
}

/// `leaf`, or `part1` for an entry Haiku makes no partition of, which no node
/// is called.
fn leaf_or_part(entries: &[Entry], n: u32) -> String {
    leaf(entries, n).unwrap_or_else(|| format!("part{n}"))
}

/// T's entries, of disk `d`.
fn table_entries(d: &RawDisk, t: &Table) -> Vec<Entry> {
    // autorewritten
    let end = d.size / d.sector.max(1);
    match t {
        Table::Gpt { .. } => t
            .extents()
            .into_iter()
            .map(|(number, start, sectors)| Entry {
                number,
                start,
                extended: false,
                logical: false,
                shown: shown(true, start, sectors, true, end),
            })
            .collect(),
        Table::Mbr(mbr) => mbr
            .parts
            .iter()
            .map(|p| {
                let flag = matches!(p.boot_flag, 0 | 0x80);
                Entry {
                    number: p.number,
                    start: p.start,
                    extended: p.is_extended(),
                    logical: p.logical,
                    shown: p.logical || shown(false, p.start, p.sectors, flag, end),
                }
            })
            .collect(),
    }
}

/// A dump's entries, of its disk `d`, each primary one SHOWN or not.
fn layout_entries(d: &Disk, shown: impl Fn(&Part) -> bool) -> Vec<Entry> {
    // autorewritten
    d.parts
        .iter()
        .map(|p| Entry {
            number: p.number,
            start: p.start_lba,
            extended: p.extended,
            logical: p.logical,
            shown: p.logical || shown(p),
        })
        .collect()
}

/// Partition `n` (the table's number) of disk `d`, as the report and load's
/// scan name it: as df's device for it is (`dev_name`), or, when Haiku makes
/// no partition of it, `scsi_2_0_0_part1`, which no device is.
pub fn part_name(d: &RawDisk, n: u32, t: &Table) -> String {
    format!("{}_{}", d.name, leaf_or_part(&table_entries(d, t), n))
}

/// Partition `n`'s node (the table's number) on disk `d`, if it has one.
pub fn part_path(d: &RawDisk, n: u32, t: &Table) -> Option<String> {
    let leaf = leaf(&table_entries(d, t), n)?;
    Some(format!("{}/{leaf}", dir_of(&d.name)))
}

/// The node of partition `n` of the dump's disk `d` on its target `t`, by the
/// table load writes: write-table refuses an entry Haiku would skip, or
/// writes it with a boot flag it takes.  A table that a run leaves as it is
/// is the same (load/target.rs `kept_table_problems`).
pub fn target_path(d: &Disk, t: &str, n: u32) -> String {
    let entries = layout_entries(d, |_| true);
    format!("{}/{}", dir_of(t), leaf_or_part(&entries, n))
}

/// Whether an older bko-holt misnumbered the partitions of disk `d` of the
/// Haiku dump `v` (QA 28): it named them by the table's numbers less one, and
/// Haiku has other names for them, on a disk with an entry it doesn't count
/// before a used one, or with logical partitions.
fn misnumbered(v: &Value, d: &Disk) -> bool {
    // autorewritten
    let Some(table) = &d.table else {
        return false;
    };
    // The dump keeps an odd boot flag only in its table's problems, in
    // parttable.rs's words.
    let problems =
        device_in(v, &d.name).map_or(&[][..], |x| x.arr_at(&["partition_table", "problems"]));
    let sound_flag = |n: u32| {
        let odd = format!("entry {n} has boot flag ");
        !problems
            .iter()
            .filter_map(Value::as_str)
            .any(|p| p.starts_with(&odd))
    };
    let (gpt, end) = (table.kind == TableKind::Gpt, d.size_bytes / d.sector_size);
    let entries = layout_entries(d, |p| {
        shown(gpt, p.start_lba, p.sectors, sound_flag(p.number), end)
    });
    let older = |p: &Part| p.number.saturating_sub(1).to_string();
    let named_so = |p: &Part| p.name == format!("{}_{}", d.name, older(p));
    let wrong = |p: &Part| leaf(&entries, p.number) != Some(older(p));
    d.parts.iter().all(named_so) && d.parts.iter().any(wrong)
}

/// The plan's problems with a Haiku dump's partitions: an older bko-holt's
/// wrong names (`misnumbered`); and / on a logical partition: write-table
/// writes none, and would stop with the disk wiped.
pub fn layout_problems(l: &Layout) -> Vec<Problem> {
    // autorewritten
    if Family::of_layout(&l.v) != Some(Family::Haiku) {
        return Vec::new();
    }
    let root = l
        .arr(&["storage", "fstab"])
        .iter()
        .find(|e| e.get_str("file") == Some("/"))
        .and_then(|e| e.get_str("resolves_to"));
    let problem = |d: &Disk| {
        if misnumbered(&l.v, d) {
            let text = format!(
                "{}: an older bko-holt made this dump and misnumbered this disk's partitions: dump and back up again with this bko-holt; if the machine is gone, the files are still in the backup and can be restored by hand",
                d.name
            );
            return Some(Problem::new(ProblemCode::LayoutInconsistent, text).with("dev", &d.name));
        }
        let p = d
            .parts
            .iter()
            .find(|p| p.logical && root == Some(&p.name))?;
        let text = format!(
            "{}: Haiku is on a logical partition ({}), and load can't make an extended one on Haiku, so the restore would stop there with the disk wiped: move Haiku to a primary partition, then dump and back up again",
            d.name, p.name
        );
        Some(Problem::new(ProblemCode::Unsupported, text).with("disk", &d.name))
    };
    l.disks.iter().filter_map(problem).collect()
}

/// df's volumes: (mount point, file system type, device).
pub fn parse_df(text: &str) -> Vec<(String, String, String)> {
    let lines: Vec<String> = text.lines().map(strip_escapes).collect();
    parse_df_lines(&lines)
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
    let mut lines: Vec<String> = text.lines().map(strip_escapes).collect();
    lines.retain(|l| !l.trim().is_empty());
    parse_df_lines(&lines)
}

/// LINE without its terminal escapes (df prints a mount point in bold), each
/// of which ends with a letter.
fn strip_escapes(line: &str) -> String {
    // autorewritten
    let mut plain = String::new();
    let mut in_escape = false;
    for c in line.chars() {
        match c {
            '\u{1b}' => in_escape = true,
            _ if in_escape => in_escape = !c.is_ascii_alphabetic(),
            _ => plain.push(c),
        }
    }
    plain
}

/// The volumes in df's table, two lines each: the mount point, then, set in
/// by blanks, the type, the figures and the device.  One with no device
/// (packagefs) is left out.
fn parse_df_lines(lines: &[String]) -> Vec<(String, String, String)> {
    // autorewritten
    let mut volumes = Vec::new();
    for (first, second) in lines.iter().zip(lines.iter().skip(1)) {
        let target = first.trim();
        if first.starts_with(' ') || !target.starts_with('/') {
            continue;
        }
        let mut words = second.split_whitespace();
        let Some(fstype) = words.next() else {
            continue;
        };
        let device = words.next_back().unwrap_or(fstype);
        if device.starts_with("/dev/") {
            volumes.push((target.into(), fstype.into(), device.into()));
        }
    }
    volumes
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
    // autorewritten
    let field = |name: &str| {
        text.lines()
            .find_map(|l| l.trim_start().strip_prefix(name)?.strip_prefix(':'))
            .map(str::trim)
    };
    // The figure in brackets: "(2048 byte)", "(8388096 blocks)".
    let exact = |name: &str| -> Option<u64> {
        let (_, inner) = field(name)?.rsplit_once('(')?;
        inner.split_whitespace().next()?.parse().ok()
    };
    if field("Mounted at")? != target {
        return None;
    }
    let block = exact("Block Size")?;
    let (total, free) = (exact("Total Blocks")?, exact("Free Blocks")?);
    if block == 0 || free > total {
        return None;
    }
    let free = free.checked_mul(block)?;
    Some((total.checked_mul(block)?, free, free))
}

/// `bko-holt dump` on Haiku.
pub fn report(
    sys: &Sys,
    fam: Family,
    os: Option<&crate::osrel::OsRelease>,
    generated: &str,
) -> Value {
    // autorewritten
    let hostname = sys.run("hostname", &[]).map(|s| s.trim().to_string());
    let df = parse_df(&super::listed(sys, "df", &[], super::NO_MOUNTS));
    let disks: Vec<Value> = disks(sys)
        .iter()
        .filter_map(|d| disk_json(sys, d, &df))
        .collect();
    let mut mounts: Vec<Value> = df
        .iter()
        .map(|(mount_point, fstype, device)| {
            Obj::new()
                .set("target", mount_point.as_str())
                .set("source", device.as_str())
                .set("fstype", fstype.as_str())
                .set("device", mounted_name(device))
                .build()
        })
        .collect();
    // Each mount's size and space used (RT10m).
    super::add_usage(&mut mounts, |target| usage(sys, target));
    // The boot volume, mounted at /boot, is the restored system's /.
    let fstab: Vec<Value> = df
        .iter()
        .filter(|(mount_point, fstype, _)| mount_point == "/boot" && fstype == "bfs")
        .map(|(_, _, device)| {
            Obj::new()
                .set("spec", device.as_str())
                .set("file", "/")
                .set("type", "bfs")
                .set("options", "")
                .set("freq", 0)
                .set("passno", 0)
                .set("resolves_to", mounted_name(device))
                .set("made_up", true)
                .build()
        })
        .collect();
    let storage = Obj::new()
        .set("disks", disks)
        .set("mounts", mounts)
        .set("swaps", Vec::<Value>::new())
        .set("fstab", fstab);
    let evidence = vec!["Haiku's MBR and BFS boot block (makebootable)".to_string()];
    let loader = Obj::new()
        .set("name", "haiku")
        .set("firmware", "bios")
        .set("evidence", evidence);
    let boot = Obj::new().set("loader", loader);
    super::frame(sys, fam, os, generated, hostname, "bios", storage, boot)
}

/// Disk `d`'s part of the report, with where DF (`parse_df`) has it and its
/// partitions mounted.  None, with a warning, when it can't be opened.
fn disk_json(sys: &Sys, d: &RawDisk, df: &[(String, String, String)]) -> Option<Value> {
    // autorewritten
    let Ok(src) = FileSource::open_sized(&sys.p(&d.path), d.size) else {
        sys.warn(format!("{}: can't read the disk", d.path));
        return None;
    };
    let (table, found) = read_disk(&src, d, &|n, t| part_name(d, n, t));
    sys.warn_unread(&d.path, &src);
    let mounted_at = |name: &str| -> Vec<String> {
        df.iter()
            .filter(|(_, _, device)| mounted_name(device).as_deref() == Some(name))
            .map(|(mount_point, _, _)| mount_point.clone())
            .collect()
    };
    let partitions: Vec<Value> = found
        .iter()
        .map(|f| {
            let mounted_at = mounted_at(&f.name);
            // An ESP not mounted (so not in the backup) is kept as its bytes,
            // as the other systems' dumps keep theirs (super::esp_image): load
            // writes it back with the table instead of formatting it empty.
            let mut esp = Obj::new();
            super::esp_image(&src, f, &mounted_at, &mut esp);
            found_json(f, mounted_at, esp)
        })
        .collect();
    let json = super::disk_obj(d, "disk", Obj::new())
        .set("partition_table", super::table_json(table.as_ref(), d))
        .set("partitions", partitions)
        .set_some("boot_code", table.as_ref().map(super::boot_code_json))
        .set("mounted_at", mounted_at(&d.name));
    Some(json.build())
}

/// The name of a mount's device in df, a partition's as `part_name` gives
/// it.  Unlike `dev_name` it has one for a device outside /dev/disk too:
/// `_dev_x` for /dev/x.
fn mounted_name(device: &str) -> Option<String> {
    let (disk, node) = device.rsplit_once('/')?;
    Some(format!("{}_{node}", name_of(disk)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::load::target::Mapping;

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
            got.iter()
                .map(|m| (m.0.as_str(), m.2.as_str()))
                .collect::<Vec<_>>(),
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
        assert_eq!(
            parse_df_volume(&t.replace("(7038887 blocks)", "(9388096 blocks)"), "/boot"),
            None
        );
        assert_eq!(
            parse_df_volume(&t.replace(" Total Blocks", " Blocks"), "/boot"),
            None
        );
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

    /// A disk for the numbering tests, and what Haiku makes of its table.
    struct Numbered {
        what: &'static str,
        img: Vec<u8>,
        /// Each partition in the table's order, as Haiku's node names it.
        nodes: &'static [&'static str],
        /// The volumes mounted, /boot first: (mount point, node).
        mounts: &'static [(&'static str, &'static str)],
        /// The volumes load makes on its target: (node, volume name).
        made: &'static [(&'static str, &'static str)],
    }

    /// A 16 MiB disk with 1 MiB BFS volumes: Haiku at sector 2048, Data at
    /// 4096, and in an extended partition at 6144 Old and More.
    fn bfs_disk() -> Vec<u8> {
        let mut img = vec![0u8; 32768 * 512];
        for (start, name) in [
            (2048, "Haiku"),
            (4096, "Data"),
            (6152, "Old"),
            (10248, "More"),
        ] {
            let mut bfs = crate::probe::bfs::sample::image(name);
            bfs[560..568].copy_from_slice(&512u64.to_le_bytes());
            img[start * 512..][..bfs.len()].copy_from_slice(&bfs);
        }
        img
    }

    /// Where a disk of the numbering tests has its ESP, a FAT of 2 MiB.
    const ESP_AT: usize = 16384;

    fn with_esp(img: &mut [u8]) {
        let fat = crate::probe::fat::sample::fat16(4096, 0x1a2b_3c4d, "EFI");
        img[ESP_AT * 512..][..fat.len()].copy_from_slice(&fat);
    }

    /// `bfs_disk` with an MBR of 1 MiB partitions (slot from 0, boot flag,
    /// type, first sector), an extended one (5) with two logical ones, and
    /// an ESP (0xef) at `ESP_AT`.
    fn mbr(entries: &[(usize, u8, u8, u32)]) -> Vec<u8> {
        use crate::parttable::build::mbr_entry;
        let mut img = bfs_disk();
        img[440..444].copy_from_slice(&0x5eed_0028_u32.to_le_bytes());
        for &(slot, flag, ty, start) in entries {
            let n = match ty {
                5 => 8192,
                0xef => 4096,
                _ => 2048,
            };
            mbr_entry(&mut img[..512], slot, flag, ty, start, n);
            if ty == 0xef {
                with_esp(&mut img);
            }
            if ty == 5 {
                let (one, two) = (start as usize * 512, (start as usize + 4096) * 512);
                mbr_entry(&mut img[one..one + 512], 0, 0, 0xeb, 8, 2048);
                mbr_entry(&mut img[one..one + 512], 1, 0, 5, 4096, 4096);
                mbr_entry(&mut img[two..two + 512], 0, 0, 0xeb, 8, 2048);
            }
        }
        img
    }

    /// `bfs_disk` with a GPT of 1 MiB partitions, by each entry's first
    /// sector; 0: an empty entry, `ESP_AT`: the ESP.
    fn gpt(entries: &[u64]) -> Vec<u8> {
        use crate::parttable::build::{GptSpec, write_gpt};
        const EMPTY: &str = "00000000-0000-0000-0000-000000000000";
        const BFS: &str = "42465331-3ba3-10f1-802a-4861696b7521";
        let mut img = bfs_disk();
        with_esp(&mut img);
        let part = |&at: &u64| match at {
            0 => (EMPTY, BFS, at, at + 2047, 0, ""),
            16384 => (crate::parttable::ESP, BFS, at, at + 4095, 0, ""),
            _ => (BFS, BFS, at, at + 2047, 0, ""),
        };
        let parts = entries.iter().map(part).collect();
        let disk_guid = "11111111-2222-3333-4444-555555555555";
        write_gpt(&mut img, 512, &GptSpec { disk_guid, parts });
        img
    }

    fn numbered() -> Vec<Numbered> {
        let case = |what, img, nodes, mounts, made| Numbered {
            what,
            img,
            nodes,
            mounts,
            made,
        };
        vec![
            case(
                "MBR, no empty entry before a used one",
                mbr(&[(0, 0x80, 0xeb, 2048), (1, 0, 0xeb, 4096)]),
                &["0", "1"],
                &[("/boot", "0"), ("/Data", "1")],
                &[("0", "Haiku"), ("1", "Data")],
            ),
            case(
                "MBR, entry 1 empty",
                mbr(&[(1, 0x80, 0xeb, 2048)]),
                &["0"],
                &[("/boot", "0")],
                &[("0", "Haiku")],
            ),
            case(
                "MBR, entry 1 empty, another volume before Haiku",
                mbr(&[(1, 0, 0xeb, 4096), (2, 0x80, 0xeb, 2048)]),
                &["0", "1"],
                &[("/boot", "1")],
                &[("0", "Data"), ("1", "Haiku")],
            ),
            case(
                "MBR, entries 2 and 3 empty",
                mbr(&[(0, 0x80, 0xeb, 2048), (3, 0, 0xeb, 4096)]),
                &["0", "1"],
                &[("/boot", "0"), ("/Data", "1")],
                &[("0", "Haiku"), ("1", "Data")],
            ),
            // Haiku skips an entry with a boot flag that is none and one
            // past the disk's end; load writes the first with a sound one.
            case(
                "MBR, entry 1 with boot flag 0x81",
                mbr(&[(0, 0x81, 0xeb, 4096), (1, 0x80, 0xeb, 2048)]),
                &["part1", "0"],
                &[("/boot", "0")],
                &[("0", "Data"), ("1", "Haiku")],
            ),
            case(
                "MBR, an ESP before Haiku with boot flag 0x81",
                mbr(&[(0, 0x81, 0xef, 16384), (1, 0x80, 0xeb, 2048)]),
                &["part1", "0"],
                &[("/boot", "0")],
                &[("1", "Haiku")],
            ),
            case(
                "MBR, entry 1 past the disk's end",
                mbr(&[(0, 0, 0xeb, 40000), (1, 0x80, 0xeb, 2048)]),
                &["part1", "0"],
                &[("/boot", "0")],
                &[("1", "Haiku")],
            ),
            case(
                "MBR with logical partitions",
                mbr(&[(0, 0x80, 0xeb, 2048), (1, 0, 5, 6144)]),
                &["0", "1", "1_0", "1_1"],
                &[("/boot", "0"), ("/More", "1_1")],
                &[("0", "Haiku"), ("1_0", "Old"), ("1_1", "More")],
            ),
            case(
                "MBR with two extended partitions, entry 1 empty",
                mbr(&[(1, 0x80, 0xeb, 2048), (2, 0, 5, 6144), (3, 0, 5, 16384)]),
                &["0", "1", "2", "1_0", "1_1", "2_0", "2_1"],
                &[("/boot", "0"), ("/Old", "1_0")],
                &[("0", "Haiku"), ("1_0", "Old"), ("1_1", "More")],
            ),
            case(
                "GPT, no empty entry before a used one",
                gpt(&[4096, 2048]),
                &["0", "1"],
                &[("/boot", "1")],
                &[("0", "Data"), ("1", "Haiku")],
            ),
            case(
                "GPT, entries 1 and 3 empty",
                gpt(&[0, 4096, 0, 2048]),
                &["0", "1"],
                &[("/boot", "1")],
                &[("0", "Data"), ("1", "Haiku")],
            ),
            case(
                "GPT, entry 1 past the disk's end",
                gpt(&[40000, 2048]),
                &["part1", "0"],
                &[("/boot", "0")],
                &[("1", "Haiku")],
            ),
            case(
                "MBR, entry 2 empty, an ESP after it",
                mbr(&[(0, 0x80, 0xeb, 2048), (2, 0, 0xef, 16384)]),
                &["0", "1"],
                &[("/boot", "0")],
                &[("0", "Haiku")],
            ),
            case(
                "MBR, entry 1 empty, an ESP before Haiku",
                mbr(&[(1, 0, 0xef, 16384), (2, 0x80, 0xeb, 2048)]),
                &["0", "1"],
                &[("/boot", "1")],
                &[("1", "Haiku")],
            ),
            case(
                "MBR, entry 1 empty, a mounted ESP before Haiku",
                mbr(&[(1, 0, 0xef, 16384), (2, 0x80, 0xeb, 2048)]),
                &["0", "1"],
                &[("/boot", "1"), ("/EFI", "0")],
                &[("1", "Haiku")],
            ),
            case(
                "MBR, entry 2 empty, nothing recognised after it",
                mbr(&[(0, 0x80, 0xeb, 2048), (2, 0, 0x83, 24576)]),
                &["0", "1"],
                &[("/boot", "0")],
                &[("0", "Haiku")],
            ),
            case(
                "GPT, entry 2 empty, an ESP after it",
                gpt(&[2048, 0, 16384]),
                &["0", "1"],
                &[("/boot", "0")],
                &[("0", "Haiku")],
            ),
        ]
    }

    /// The Haiku whose disk /dev/disk/scsi/2/0/0 is IMG, with MOUNTS (mount
    /// point, node of that disk).
    fn haiku_on(img: &[u8], mounts: &[(&str, &str)]) -> (crate::testutil::Tree, Sys) {
        let t = crate::testutil::Tree::new("haiku-numbers");
        t.file("/dev/disk/scsi/2/0/0/raw", img);
        let df: String = mounts
            .iter()
            .flat_map(|(at, node)| {
                let ty = if *at == "/EFI" { "fat" } else { "bfs" };
                let on = " 1.0 MiB 0.5 MiB QAM-P-W 50% /dev/disk/scsi/2/0/0/";
                [*at, "\n ", ty, on, *node, "\n"]
            })
            .collect();
        let sys = Sys::new(
            t.root(),
            Box::new(crate::sys::FakeRunner::default().with("df", &df)),
            true,
        );
        (t, sys)
    }

    fn load_opts() -> crate::load::Options {
        let Ok(crate::load::Parsed::Run(o)) = crate::load::parse_args(&["l.json".to_string()])
        else {
            unreachable!()
        };
        o
    }

    /// What load finds in the layout V, on a machine with no disk.
    fn mapped(v: &Value) -> Mapping {
        let t = crate::testutil::Tree::new("haiku-layout");
        let sys = Sys::new(t.root(), Box::new(crate::sys::FakeRunner::default()), true);
        let l = Layout::from_json(v.clone()).unwrap();
        crate::load::target::prepare(&l, &load_opts(), &sys).mapping
    }

    /// The plan's problems of CODE for the layout V, each after its FIELD.
    fn layout_refusals(v: &Value, code: ProblemCode, field: &str) -> Vec<String> {
        mapped(v)
            .problems
            .iter()
            .filter(|p| p.code == code)
            .map(|p| format!("{}: {p}", p.str_field(field).unwrap_or("?")))
            .collect()
    }

    fn dumped(sys: &Sys) -> Value {
        let os = crate::osrel::parse("ID=haiku\n");
        report(sys, Family::Haiku, Some(&os), "2026-12-23T00:00:00Z")
    }

    /// Haiku numbers the partitions it makes of a table, not its entries
    /// (QA 28): the dump and load's scan name them as df does, and load
    /// makes each volume on the node Haiku gives its partition on the target.
    #[test]
    fn partitions_are_numbered_as_haiku_numbers_them() {
        use crate::load::{Stage, commands, target::Mapping};
        for c in numbered() {
            let what = c.what;
            let (_t, sys) = haiku_on(&c.img, c.mounts);
            let v = dumped(&sys);
            let l = Layout::from_json(v.clone()).unwrap();
            let want: Vec<String> = c.nodes.iter().map(|n| format!("scsi_2_0_0_{n}")).collect();
            let names: Vec<&str> = l.disks[0].parts.iter().map(|p| p.name.as_str()).collect();
            assert_eq!(names, want, "{what}");
            let here = crate::other::load::scan(&sys, Family::Haiku, &load_opts(), &[]);
            let names: Vec<&str> = here.disks[0]
                .parts
                .iter()
                .map(|p| p.name.as_str())
                .collect();
            assert_eq!(names, want, "{what}: load's scan");
            // Each volume is mounted where df says, by its own name.
            for (at, _) in c.mounts {
                let on: Vec<&str> = l.disks[0]
                    .parts
                    .iter()
                    .map(|p| l.device(&p.name).unwrap())
                    .filter(|p| {
                        p.get("mounted_at")
                            .and_then(Value::as_array)
                            .is_some_and(|a| a.iter().any(|m| m.as_str() == Some(at)))
                    })
                    .filter_map(|p| p.at(&["content", "label"]).and_then(Value::as_str))
                    .collect();
                assert_eq!(
                    on,
                    [if *at == "/boot" { "Haiku" } else { &at[1..] }],
                    "{what}: {at}"
                );
            }
            let b = commands::build(
                &l,
                &load_opts(),
                &Mapping {
                    pairs: vec![("scsi_2_0_0".into(), "scsi_3_0_0".into())],
                    ..Mapping::default()
                },
            );
            assert_eq!(b.problems, Vec::<String>::new(), "{what}");
            let node = |w: &str| w.strip_prefix("/dev/disk/scsi/3/0/0/").unwrap().to_string();
            let made: Vec<(String, String)> = b
                .stage(Stage::Format)
                .iter()
                .map(|s| &s.argv)
                .filter(|a| a.starts_with(&["mkfs", "-t", "bfs"].map(String::from)))
                .map(|a| (node(&a[a.len() - 2]), a[a.len() - 1].clone()))
                .collect();
            let want: Vec<(String, String)> = c
                .made
                .iter()
                .map(|(n, v)| ((*n).into(), (*v).into()))
                .collect();
            assert_eq!(made, want, "{what}");
            let root: Vec<String> = b
                .stage(Stage::Mount)
                .iter()
                .map(|s| &s.argv)
                .filter(|a| a.starts_with(&["mount", "-t", "bfs"].map(String::from)))
                .map(|a| node(&a[3]))
                .collect();
            let haiku = want.iter().find(|(_, v)| v == "Haiku").unwrap();
            assert_eq!(root, [haiku.0.as_str()], "{what}");
        }
    }

    /// `load ARGS` of the dump V in place, on the disk IMG, of which NOW is a
    /// dump: its exit status, the volumes it makes and mounts ("mkfs 0, mkfs
    /// 2", by their nodes) or status's word on the format stage, and what it
    /// says.
    fn in_place(v: &Value, img: &[u8], now: &Value, args: &str) -> (u8, String, String) {
        use crate::load::{Parsed, parse_args, run};
        let t = target(16, img, Some(now));
        for p in now.arr_at(&["storage", "disks", "0", "partitions"]) {
            let name = p.get_str("name").unwrap();
            let node = name.strip_prefix("scsi_2_0_0_").unwrap();
            let [at, len] = ["start_lba", "sectors"].map(|k| p.get_u64(k).unwrap() as usize * 512);
            if !node.starts_with("part") {
                t.file(&format!("/dev/disk/sdq/{node}"), &img[at..at + len]);
            }
        }
        let tools = "sh mkdir mkfs mount unmount makebootable rustic-bko";
        for tool in tools.split(' ') {
            t.file(&format!("/usr/sbin/{tool}"), "");
        }
        t.bko_holt();
        let version = "/usr/sbin/rustic-bko --version";
        let runner = crate::sys::FakeRunner::default().with(version, "rustic 0.11.4+backotter.4\n");
        let sys = Sys::new(t.root(), Box::new(runner), true);
        let all = format!("l.json --map scsi_2_0_0=sdq --repo /srv/repo {args}");
        let all: Vec<String> = all.split(' ').map(String::from).collect();
        let Ok(Parsed::Run(o)) = parse_args(&all) else {
            panic!("{args}")
        };
        let (code, out, err) = run(&o, &v.pretty(), &sys);
        let on = |l: &str| {
            let tool = l.split(' ').next()?;
            if tool == "format" {
                let words: Vec<&str> = l.split_whitespace().collect();
                return Some(words.join(" "));
            }
            let node = l
                .split(' ')
                .find_map(|w| w.strip_prefix("/dev/disk/sdq/"))?;
            matches!(tool, "mkfs" | "mount").then(|| format!("{tool} {node}"))
        };
        let steps: Vec<String> = out.lines().filter_map(on).collect();
        (code, steps.join(", "), err)
    }

    /// The dump of the disk IMG, /boot on its node BOOT.
    fn dump_of(img: &[u8], boot: &str) -> Value {
        let (_t, sys) = haiku_on(img, &[("/boot", boot)]);
        dumped(&sys)
    }

    const STAGES: [&str; 5] = [
        "--only format --erase sdq",
        "--only mount",
        "--only restore",
        "--only boot",
        "--through boot",
    ];

    /// On the table load wrote, or the source's own, each stage by itself
    /// makes and mounts the volumes on the nodes df has there.
    #[test]
    fn stages_on_the_dumps_table_go_on() {
        let whole = |c: &Numbered| c.nodes.iter().all(|n| !n.starts_with("part"));
        for c in numbered().iter().filter(|c| whole(c)) {
            let boot = c.mounts.iter().find(|m| m.0 == "/boot").unwrap().1;
            let (_t, sys) = haiku_on(&c.img, c.mounts);
            let v = dumped(&sys);
            for args in STAGES {
                let (code, on, err) = in_place(&v, &c.img, &v, args);
                assert_ne!(code, 4, "{} {args}: {err}", c.what);
                if args.starts_with("--only mount") {
                    assert_eq!(on, format!("mount {boot}"), "{} {args}", c.what);
                }
                if args.starts_with("--only format") {
                    let made: Vec<_> = on.split(", ").map(|m| &m[5..]).collect();
                    let bfs = |n: &&&str| {
                        let name = format!("scsi_2_0_0_{n}");
                        let l = Layout::from_json(v.clone()).unwrap();
                        let p = l.disks[0].parts.iter().find(|p| p.name == name);
                        p.unwrap().content.get_str("type") == Some("befs")
                            || c.mounts.iter().any(|m| m.1 == **n)
                    };
                    let mut want: Vec<_> = c.nodes.iter().filter(bfs).copied().collect();
                    want.sort_by_key(|n| made.iter().position(|m| m == n));
                    assert_eq!(made, want, "{} {args}", c.what);
                }
            }
        }
        // Load writes an odd boot flag as a sound one: Haiku then shows that
        // entry too, and the ones after it have load's numbers.
        let table = |flag| mbr(&[(0, flag, 0xeb, 4096), (1, 0x80, 0xeb, 2048)]);
        let (v, now) = (dump_of(&table(0x81), "0"), table(0));
        let (code, on, err) = in_place(&v, &now, &dump_of(&now, "1"), "--only mount");
        assert_eq!((code, on.as_str()), (0, "mount 1"), "{err}");
    }

    /// Haiku numbers a partition made since the dump too, and so those after
    /// it anew, and skips some entries (QA 28).  A run that leaves such a
    /// table as it is would take a wrong partition: refused with nothing
    /// written, and with the way on.  Status and close aren't.
    #[test]
    fn a_table_that_stays_has_to_be_the_dumps() {
        const HAIKU: (usize, u8, u8, u32) = (1, 0x80, 0xeb, 2048);
        let two = gpt(&[2048, 4096]);
        let mut cut = gpt(&[2048, 31744]);
        cut.copy_within(4096 * 512..5120 * 512, 31744 * 512);
        let odd = mbr(&[(0, 0x80, 0xeb, 2048), (1, 0x81, 0xeb, 4096)]);
        const CHANGED: &str = "its partition table isn't the dump's";
        const SKIPPED: &str = "Haiku makes no partition of an entry of its partition table";
        for (what, was, now, boot, why) in [
            (
                "a new one between two",
                gpt(&[2048, 0, 4096]),
                gpt(&[2048, 6152, 4096]),
                "0",
                CHANGED,
            ),
            (
                "a new one before Haiku",
                gpt(&[0, 2048]),
                gpt(&[4096, 2048]),
                "1",
                CHANGED,
            ),
            (
                "a new one before Haiku, on an MBR",
                mbr(&[HAIKU, (2, 0, 5, 6144)]),
                mbr(&[(0, 0, 0xeb, 4096), HAIKU, (2, 0, 5, 6144)]),
                "1",
                CHANGED,
            ),
            (
                "a new one after all",
                gpt(&[2048]),
                two.clone(),
                "0",
                CHANGED,
            ),
            (
                "the two change entries",
                two.clone(),
                gpt(&[4096, 2048]),
                "1",
                CHANGED,
            ),
            ("one moved", two.clone(), gpt(&[2048, 6152]), "0", CHANGED),
            ("one deleted", two.clone(), gpt(&[2048]), "0", CHANGED),
            (
                "one of another size",
                mbr(&[(0, 0x80, 0xeb, 2048), (1, 0, 0xeb, 4096)]),
                mbr(&[(0, 0x80, 0xeb, 2048), (1, 0, 0xef, 4096)]),
                "0",
                CHANGED,
            ),
            ("one past the disk's end", cut.clone(), cut, "0", SKIPPED),
            ("one with boot flag 0x81", odd.clone(), odd, "0", SKIPPED),
        ] {
            let there = dump_of(&now, boot);
            let v = dump_of(&was, "0");
            for args in STAGES {
                let (code, _, err) = in_place(&v, &now, &there, args);
                assert_eq!(code, 4, "{what}, {args}: {err}");
                // (With one of the dump's gone, --through writes the table,
                // for which it needs --erase.)
                if args.starts_with("--only") {
                    let said = err.lines().find(|l| l.contains(why)).unwrap_or("");
                    let erase = "with --only partition --erase /dev/sdq ";
                    let way = match what {
                        "a new one before Haiku, on an MBR" => {
                            "undo the change to the table there, or dump and back up again"
                        }
                        "one past the disk's end" => "to this disk: use a disk of at least ",
                        _ => erase,
                    };
                    assert!(said.contains(way), "{what}, {args}: {err}");
                    assert_eq!(said.contains(erase), way == erase, "{what}: {said}");
                }
            }
            for args in ["--only status", "--only close"] {
                let (code, _, err) = in_place(&v, &now, &there, args);
                assert!(
                    code != 4 && !err.contains(why),
                    "{what}, {args}: {code} {err}"
                );
            }
            let (_, _, err) = in_place(&v, &now, &there, "--through partition");
            assert!(!err.contains(why), "{what}, --through partition: {err}");
        }
    }

    /// Onto a target whose table load has yet to write, the plan and status,
    /// asked for by name too, have the nodes of that table; so does a dry run
    /// of one stage onto a blank disk.
    #[test]
    fn a_table_load_will_write_is_numbered_as_it_writes_it() {
        const STATUS: &str =
            "format not done (not made yet: /dev/disk/sdq/0 (befs), /dev/disk/sdq/1 (befs))";
        let v = dump_of(&gpt(&[0, 2048, 0, 4096]), "0");
        let blank = vec![0; 32768 * 512];
        let other = gpt(&[24576]);
        for (img, args, on) in [
            (&blank, "--through plan", "mkfs 0, mkfs 1, mount 0"),
            (&blank, "--only plan", "mkfs 0, mkfs 1, mount 0"),
            (&blank, "--only status", STATUS),
            (&blank, "--only format", "mkfs 0, mkfs 1"),
            (&blank, "--only mount", "mount 0"),
            (
                &other,
                "--through plan --erase sdq",
                "mkfs 0, mkfs 1, mount 0",
            ),
            (&other, "--only plan --erase sdq", "mkfs 0, mkfs 1, mount 0"),
            (&other, "--only status", STATUS),
        ] {
            let (code, got, err) = in_place(&v, img, &dump_of(img, "0"), args);
            assert_eq!((code, got.as_str()), (0, on), "{args}: {err}");
        }
    }

    /// V, a dump by this bko-holt, with the partitions as an older one named
    /// them: by the table's numbers less one.
    fn older(v: &Value) -> Value {
        let mut v = v.clone();
        let parts = v.at_mut(&["storage", "disks", "0", "partitions"]);
        for p in parts.and_then(Value::as_array_mut).unwrap() {
            let n = p.get_u64("number").unwrap() - 1;
            p.put("name", format!("scsi_2_0_0_{n}"));
        }
        v
    }

    /// An older bko-holt named a dump's partitions by the table's entries
    /// (QA 28).  Where Haiku has the same names the dump loads as ever; else
    /// it is refused.  This bko-holt's dump of the same disk isn't.
    #[test]
    fn an_older_dump_with_wrong_names_is_refused() {
        let refusals = |v: &Value| layout_refusals(v, ProblemCode::LayoutInconsistent, "dev");
        let mut same = 0;
        for c in numbered() {
            let (_t, sys) = haiku_on(&c.img, c.mounts);
            let now = dumped(&sys);
            let was = older(&now);
            assert_eq!(refusals(&now), [""; 0], "{}", c.what);
            let got = refusals(&was);
            if was == now {
                same += 1;
                assert_eq!(got, [""; 0], "{}", c.what);
                continue;
            }
            assert!(
                got.len() == 1
                    && got[0].starts_with("scsi_2_0_0: scsi_2_0_0: an older bko-holt ")
                    && got[0].contains("dump and back up again"),
                "{}: {got:?}",
                c.what
            );
        }
        assert!(same > 0 && same < numbered().len());
    }

    /// A target disk sdq of MIB: blank, or IMG, its partitions named as in the
    /// dump THERE of it.
    fn target(mib: u64, img: &[u8], there: Option<&Value>) -> crate::testutil::Tree {
        let t = crate::testutil::Tree::new("haiku-onto");
        t.file("/proc/self/mountinfo", "")
            .file("/proc/swaps", "Filename\tType\tSize\tUsed\tPriority\n")
            .disk("sdq", "8:0", img, 512)
            .file("/sys/block/sdq/size", format!("{}\n", mib << 11));
        let parts = there.map_or(&[][..], |d| {
            d.arr_at(&["storage", "disks", "0", "partitions"])
        });
        for p in parts {
            let name = p.get_str("name").unwrap().replace("scsi_2_0_0", "sdq");
            let [n, at, len] = ["number", "start_lba", "sectors"].map(|k| p.get_u64(k).unwrap());
            t.partition("sdq", &name, &format!("8:{n}"), n as u32, at, len, img);
        }
        t
    }

    /// The plan for the layout V's disk onto such a one.
    fn planned_onto(
        v: &Value,
        mib: u64,
        img: &[u8],
        there: Option<&Value>,
    ) -> crate::load::plan::Planned {
        let t = target(mib, img, there);
        let sys = Sys::new(t.root(), Box::new(crate::sys::FakeRunner::default()), true);
        let mut o = load_opts();
        o.maps = vec![("scsi_2_0_0".into(), "sdq".into())];
        let l = Layout::from_json(v.clone()).unwrap();
        crate::load::plan::check(&l, &o, &sys)
    }

    /// The plan's refusals of a disk as it is.
    fn refused(p: &crate::load::plan::Planned) -> Vec<String> {
        p.problems
            .iter()
            .filter(|p| p.code == ProblemCode::Unsupported)
            .map(|p| format!("{}: {p}", p.str_field("disk").unwrap_or("?")))
            .collect()
    }

    /// An entry past the disk's end (a disk copied to a smaller one), of
    /// which Haiku makes nothing, or one that ends there: write-table refuses
    /// it on a disk of that size, once that is wiped, so the plan does, and
    /// the dump warns.  A disk it fits on takes it.
    #[test]
    fn an_entry_past_the_disks_end_is_refused_before_the_wipe() {
        for (what, img, part, least) in [
            (
                "MBR, before Haiku's",
                mbr(&[(0, 0, 0xeb, 40000), (1, 0x80, 0xeb, 2048)]),
                "part1",
                "20.5 MiB (21528576 bytes)",
            ),
            (
                "MBR, after Haiku's",
                mbr(&[(0, 0x80, 0xeb, 2048), (1, 0, 0xeb, 40000)]),
                "part2",
                "20.5 MiB (21528576 bytes)",
            ),
            (
                "MBR, across the end",
                mbr(&[(0, 0x80, 0xeb, 2048), (1, 0, 0xeb, 31744)]),
                "1",
                "16.5 MiB (17301504 bytes)",
            ),
            (
                "GPT",
                gpt(&[40000, 2048]),
                "part1",
                "21.5 MiB (22577152 bytes)",
            ),
        ] {
            let (_t, sys) = haiku_on(&img, &[("/boot", "0")]);
            let now = dumped(&sys);
            let warned: Vec<&str> = now
                .arr_at(&["warnings"])
                .iter()
                .filter_map(Value::as_str)
                .collect();
            let why =
                format!("its partitions go past the end of a disk of 16 MiB (scsi_2_0_0_{part}): ");
            let way = format!("; use a disk of at least {least}, or ");
            assert!(
                warned.len() == 1
                    && warned[0].starts_with(&format!("scsi_2_0_0: {why}"))
                    && warned[0].contains(&way),
                "{what}: {warned:?}"
            );
            let got = refused(&planned_onto(&now, 16, &[], None));
            assert!(
                got.len() == 1
                    && got[0].starts_with(&format!("scsi_2_0_0: scsi_2_0_0 -> /dev/sdq: {why}"))
                    && got[0].contains(&way),
                "{what}: {got:?}"
            );
            let p = planned_onto(&now, 21, &[], None);
            assert_eq!(refused(&p), [""; 0], "{what}");
            let root = format!("mount -t bfs /dev/disk/sdq/{} ", u8::from(part == "part1"));
            let mut steps = p.built.stage(crate::load::Stage::Mount).iter();
            assert!(
                steps.any(|c| c.shell().starts_with(&root)),
                "{what}: no {root}"
            );
        }
    }

    /// With / on a logical partition the plan is refused, as it was when no
    /// partition of the dump had that name: write-table writes none, and
    /// stops with the disk wiped.  With another volume there it is for the
    /// extended partition (load/unmakeable.rs); either is said once.
    #[test]
    fn haiku_on_a_logical_partition_is_refused() {
        for c in numbered() {
            let Some((_, node)) = c.mounts.iter().find(|m| m.1.contains('_')) else {
                continue;
            };
            for (mounts, why) in [
                (c.mounts, " is an extended one, ".to_string()),
                (
                    &[("/boot", *node)],
                    format!(": Haiku is on a logical partition (scsi_2_0_0_{node}), "),
                ),
            ] {
                let (_t, sys) = haiku_on(&c.img, mounts);
                let got = refused(&planned_onto(&dumped(&sys), 16, &[], None));
                assert!(
                    got.len() == 1
                        && got[0].starts_with("scsi_2_0_0: scsi_2_0_0: ")
                        && got[0].contains(&why),
                    "{}: {got:?}",
                    c.what
                );
            }
        }
    }

    /// Audit other-6: an unmounted ESP too big to keep (over `ESP_IMAGE_MAX`
    /// of files, or over 4 GiB) is said, by the dump or by load's plan,
    /// which otherwise formats it empty and reports success.
    #[test]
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
