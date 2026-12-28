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
    use super::{
        dev_name, dir_of, disks, layout_problems, name_of, parse_df, parse_df_volume,
        parse_df_wrapped, part_name, part_path, probe_size, probe_size_by, report, target_path,
        usage,
    };
    use crate::json::Value;
    use crate::load::codes::{Problem, ProblemCode, Problems};
    use crate::load::layout::Layout;
    use crate::load::target::Mapping;
    use crate::load::{Options, Parsed, Stage, commands, parse_args, plan};
    use crate::other::{Family, RawDisk};
    use crate::parttable::build::{GptSpec, mbr_entry, write_gpt};
    use crate::parttable::{Mbr, MbrPart, Table, read_table};
    use crate::sys::{FakeRunner, Runner, Sys};
    use crate::testutil::Tree;
    use std::cell::RefCell;

    // ---- the size

    /// What a read of a bad sector gives (EIO), and one past the end of a
    /// device that fails there (ENXIO).
    const BAD_SECTOR: i32 = 5;
    const NO_SUCH_ADDRESS: i32 = 6;

    fn fails<T>(errno: i32) -> std::io::Result<T> {
        Err(std::io::Error::from_raw_os_error(errno))
    }

    /// A disk of `n` sectors whose `bad` ones fail to read.
    fn disk(n: u64, bad: &[u64]) -> impl Fn(u64) -> std::io::Result<bool> {
        move |sector| {
            if bad.contains(&sector) {
                fails(BAD_SECTOR)
            } else {
                Ok(sector < n)
            }
        }
    }

    /// A disk of `n` sectors that fails past its end, rather than read short.
    fn failing_past(n: u64) -> impl Fn(u64) -> std::io::Result<bool> {
        move |sector| {
            if sector < n {
                Ok(true)
            } else {
                fails(NO_SUCH_ADDRESS)
            }
        }
    }

    /// The sectors that finding the size of a disk reads, in order.
    fn probed(reads: impl Fn(u64) -> std::io::Result<bool>) -> Vec<u64> {
        let seen = RefCell::new(Vec::new());
        probe_size_by(|sector| {
            seen.borrow_mut().push(sector);
            reads(sector)
        });
        seen.into_inner()
    }

    #[test]
    fn probe_size_finds_the_end() {
        // autorewritten
        const HALF: u64 = 1 << 39;
        for n in [1, 2, 3, 1_000_003, HALF - 1, HALF, HALF + 1, 2 * HALF] {
            assert_eq!(probe_size_by(disk(n, &[])), Some(n * 512), "{n}");
            assert_eq!(probe_size_by(failing_past(n)), Some(n * 512), "{n}");
        }
        assert_eq!(probe_size_by(disk(0, &[])), None);
        assert_eq!(probe_size_by(disk(9, &[0])), None);

        let t = Tree::new("haiku-size");
        for (bytes, size) in [
            (0, None),
            (511, None),
            (512, Some(512)),
            (2660, Some(5 * 512)),
        ] {
            t.file("/raw", vec![1; bytes]);
            assert_eq!(probe_size(&t.p("/raw")), size, "{bytes}");
        }
        assert_eq!(probe_size(&t.p("/none")), None);
    }

    #[test]
    fn probe_size_past_bad_sectors() {
        // autorewritten
        let n = 1_000_003;
        let size = |bad: &[u64]| probe_size_by(disk(n, bad)).unwrap() / 512;
        let mut below = probed(disk(n, &[]));
        below.retain(|&sector| sector > 0 && sector < n);
        assert!(below.len() > 5);
        // One bad sector, or a run of five, at each sector the halving reads,
        // with sound ones after it.
        for sector in below {
            if sector + 1 < n {
                assert_eq!(size(&[sector]), n, "bad sector {sector}");
            }
            if sector + 16 < n {
                let run: Vec<u64> = (sector..sector + 5).collect();
                assert_eq!(size(&run), n, "bad run at {sector}");
            }
        }
        // A bad last sector reads as the end.
        assert_eq!(size(&[n - 1]), n - 1);
    }

    /// Each read may take a failing disk long: after an error it looks on up
    /// to 2^31 sectors, never past what it has as the end; after a short read
    /// not at all.
    #[test]
    fn probe_size_reads_no_more_than_it_has_to() {
        // autorewritten
        let mids = (0..40).rev().map(|k| 1u64 << k);
        let mut short = vec![0];
        short.extend(mids.clone());
        assert_eq!(probed(disk(1, &[])), short);

        let mut failing = vec![0];
        for (mid, k) in mids.zip((0..40).rev()) {
            failing.push(mid);
            failing.extend((0..k.min(32)).map(|on| mid + (1 << on)));
        }
        assert_eq!(probed(failing_past(1)), failing);

        // From a sector that reads, past a bad one, it goes on.
        assert!(probed(disk(4, &[2])).ends_with(&[4, 2, 3]));
    }

    // ---- disks and their names

    fn sys_of(t: &Tree, runner: impl Runner + 'static) -> Sys {
        Sys::new(t.root(), Box::new(runner), true)
    }

    /// `RustAudit1` H9-01: a virtio-blk disk (/`dev/disk/virtual/virtio_block`/
    /// N/raw) is a disk; RAM disks and registered disk images under
    /// /dev/disk/virtual aren't.
    #[test]
    fn virtio_disks_are_disks() {
        // autorewritten
        let t = Tree::new("haiku-disks");
        for dir in [
            "ata/0/master",
            "scsi/10/0/0",
            "scsi/2/0/0",
            // A disk's directory is searched on both sides of its "raw".
            "scsi/2/0/0/deeper",
            "scsi/2/0/0/under",
            "virtual/virtio_block/0",
            "virtual/virtio_block/1",
            "virtual/ram/0",
            "virtual/files/0",
            "usb/virtual/ram/0",
            "1/2/3/4/5/6",
            "1/2/3/4/5/6/7",
        ] {
            t.file(&format!("/dev/disk/{dir}/raw"), [0; 8192]);
        }
        t.file("/dev/disk/virtual/ram/control", "")
            .file("/dev/disk/usb/10/raw", [0; 511])
            .file("/dev/disk/usb/9/raw", "")
            .dir("/dev/disk/usb/11/raw");
        let sys = sys_of(&t, FakeRunner::default());

        let found = disks(&sys);
        let names: Vec<&str> = found.iter().map(|d| d.name.as_str()).collect();
        assert_eq!(
            names,
            [
                "1_2_3_4_5_6",
                "ata_0_master",
                "scsi_2_0_0",
                "scsi_2_0_0_deeper",
                "scsi_2_0_0_under",
                "scsi_10_0_0",
                "usb_virtual_ram_0",
                "virtual_virtio_block_0",
                "virtual_virtio_block_1"
            ]
        );
        assert_eq!(
            found[1],
            RawDisk {
                name: "ata_0_master".into(),
                path: "/dev/disk/ata/0/master/raw".into(),
                size: 8192,
                sector: 512,
                model: None,
                serial: None,
            }
        );
        // Those of which not one sector reads are said, in the same order.
        let left_out = ["9", "10", "11"].map(|n| {
            let why = crate::other::NO_DISK;
            format!("/dev/disk/usb/{n}/raw: nothing can be read: {why}")
        });
        assert_eq!(sys.warnings(), left_out);
    }

    #[test]
    fn names_go_back_to_their_directories() {
        // autorewritten
        for (name, dir) in [
            ("scsi_2_0_0", "/dev/disk/scsi/2/0/0"),
            ("ata_0_master", "/dev/disk/ata/0/master"),
            ("virtual_virtio_block_0", "/dev/disk/virtual/virtio_block/0"),
            ("virtual_remote_disk_0", "/dev/disk/virtual/remote_disk/0"),
        ] {
            assert_eq!(name_of(dir), name);
            assert_eq!(dir_of(name), dir);
            // A node as someone may give it: the disk's own, or a partition's.
            for spec in ["", "/", "//", "/raw", "/raw/"] {
                assert_eq!(dev_name(&format!("{dir}{spec}")).unwrap(), name, "{spec}");
            }
            for (node, leaf) in [("0", "0"), ("1_0", "1_0"), ("raw/raw", "raw")] {
                let name = format!("{name}_{leaf}");
                assert_eq!(dev_name(&format!("{dir}/{node}")).unwrap(), name);
            }
        }
        for spec in [
            "",
            "sda",
            "/dev/sda",
            "dev/disk/scsi/2",
            "/dev/disk",
            "/dev/disk/",
            "/dev/disk//",
            "/dev/disk/raw",
            "/dev/disk//raw",
            "/dev/disk//scsi/2",
            "/dev/disk/scsi//2",
            "/dev/disk/scsi//raw",
            "/dev/disk/scsi/./2",
            "/dev/disk/scsi/../2",
            "/dev/disk/..",
        ] {
            assert_eq!(dev_name(spec), None, "{spec}");
        }
    }

    // ---- partition numbers

    /// The disk of the tests below: its directory, and its name.
    const DIR: &str = "/dev/disk/scsi/2/0/0";
    const DISK: &str = "scsi_2_0_0";

    // What an MBR entry has: its boot flag, one that is none, and its type.
    const ACTIVE: u8 = 0x80;
    const ODD: u8 = 0x81;
    const BFS: u8 = 0xeb;
    const EXTENDED: u8 = 5;
    const ESP: u8 = 0xef;

    fn raw_disk(size: u64, sector: u64) -> RawDisk {
        RawDisk {
            name: DISK.into(),
            path: format!("{DIR}/raw"),
            size,
            sector,
            model: None,
            serial: None,
        }
    }

    /// Haiku's nodes for the partitions of T, a table of a disk of `sectors`,
    /// in the table's order: "" for one it doesn't make.
    fn nodes(t: &Table, sectors: u64) -> Vec<String> {
        // autorewritten
        let d = raw_disk(sectors * 512 + 511, 512);
        let node = |(n, _, _)| {
            let Some(path) = part_path(&d, n, t) else {
                assert_eq!(part_name(&d, n, t), format!("{DISK}_part{n}"));
                return String::new();
            };
            let node = path.strip_prefix(DIR).unwrap().strip_prefix('/').unwrap();
            assert_eq!(part_name(&d, n, t), format!("{DISK}_{node}"));
            node.to_string()
        };
        t.extents().into_iter().map(node).collect()
    }

    /// An MBR of partitions of 100 sectors: (number, boot flag, type, start),
    /// the logical ones from number 5.
    fn mbr_of(parts: &[(u32, u8, u8, u64)]) -> Table {
        // autorewritten
        let part = |&(number, boot_flag, ptype, start)| MbrPart {
            number,
            boot_flag,
            ptype,
            start,
            sectors: 100,
            logical: number >= 5,
            chs: [0; 6],
        };
        Table::Mbr(Mbr {
            disk_signature: 0,
            boot_code: Vec::new(),
            parts: parts.iter().map(part).collect(),
            problems: Vec::new(),
        })
    }

    #[test]
    fn an_mbr_entry_haiku_skips_has_no_number() {
        // autorewritten
        // One that starts on the disk's last sector counts, whatever its end.
        let t = mbr_of(&[
            (1, ACTIVE, BFS, 9999),
            (2, 0, BFS, 10_000),
            (3, 1, BFS, 1000),
            (4, 0, BFS, 0),
        ]);
        assert_eq!(nodes(&t, 10_000), ["0", "", "", "1"]);
        assert_eq!(nodes(&t, 10_001), ["0", "1", "", "2"]);
        // A disk with no sector size isn't divided by it, but counted in bytes.
        let d = raw_disk(10_000, 0);
        assert_eq!(part_name(&d, 1, &t), "scsi_2_0_0_0");
        assert_eq!(part_name(&d, 2, &t), "scsi_2_0_0_part2");
    }

    /// A logical partition is in the last extended one to start before it,
    /// whatever the order of the numbers, and counts there with any flag.
    #[test]
    fn logical_partitions_are_numbered_in_their_extended_one() {
        // autorewritten
        let t = mbr_of(&[
            (1, 0, EXTENDED, 5000),
            (2, ACTIVE, BFS, 100),
            (3, 0, EXTENDED, 2000),
            (5, ODD, BFS, 2010),
            (6, 0, BFS, 5010),
            (7, 0, EXTENDED, 2500),
            (8, 0, BFS, 2600),
            (9, 0, BFS, 5000),
            (10, 0, BFS, 20_000),
            (11, 0, BFS, 2000),
        ]);
        assert_eq!(
            nodes(&t, 10_000),
            ["0", "1", "2", "2_0", "0_0", "2_1", "2_2", "2_3", "0_1", ""]
        );
        // Haiku makes nothing of what is in an extended one that it skips.
        let t = mbr_of(&[
            (1, 0, EXTENDED, 1000),
            (2, ODD, EXTENDED, 2000),
            (5, 0, BFS, 1010),
            (6, 0, BFS, 2010),
        ]);
        assert_eq!(nodes(&t, 10_000), ["0", "", "0_0", ""]);
    }

    #[test]
    fn a_gpt_entry_haiku_skips_has_no_number() {
        // autorewritten
        let img = gpt(&[HAIKU, DATA, ESP_AT]);
        let read = read_table(&crate::bytes::MemSource(img), 512);
        let Some(Table::Gpt { pmbr, mut gpt }) = read else {
            panic!("no GPT")
        };
        let mut nodes_with = |first, last| {
            (gpt.parts[0].first_lba, gpt.parts[0].last_lba) = (first, last);
            let (pmbr, gpt) = (pmbr.clone(), gpt.clone());
            nodes(&Table::Gpt { pmbr, gpt }, u64::from(SECTORS))
        };
        let end = u64::from(SECTORS);
        for (first, last) in [(1, 1), (HAIKU.into(), end - 1), (end - 1, end - 1)] {
            assert_eq!(nodes_with(first, last), ["0", "1", "2"], "{first}-{last}");
        }
        for (first, last) in [(0, 9), (1, end), (end, end), (1, u64::MAX), (u64::MAX, 1)] {
            assert_eq!(nodes_with(first, last), ["", "0", "1"], "{first}-{last}");
        }
    }

    /// Load writes a table that Haiku skips no entry of.
    #[test]
    fn a_target_has_a_node_for_every_entry() {
        // autorewritten
        let was = mbr(&[
            (1, ODD, BFS, PAST_END),
            (2, ACTIVE, BFS, HAIKU),
            (4, 0, EXTENDED, LOGICALS),
        ]);
        let l = Layout::from_json(dump_of(&was, "0")).unwrap();
        for (n, node) in [
            (1, "0"),
            (2, "1"),
            (3, "part3"),
            (4, "2"),
            (5, "2_0"),
            (6, "2_1"),
        ] {
            let path = target_path(&l.disks[0], "virtual_virtio_block_0", n);
            assert_eq!(path, format!("/dev/disk/virtual/virtio_block/0/{node}"));
        }
    }

    // ---- disk images, and a Haiku that has one

    /// `volumes`' disk, 16 MiB, in sectors, and where on it a volume is, or the
    /// extended partition with two (`mbr`), or one that goes past its end.
    const SECTORS: u32 = 32768;
    const HAIKU: u32 = 2048;
    const DATA: u32 = 4096;
    const LOGICALS: u32 = 6144;
    const ESP_AT: u32 = 16384;
    const ACROSS: u32 = SECTORS - 1024;
    const PAST_END: u32 = 40000;

    /// Writes BYTES at a sector of IMG.
    fn put(img: &mut [u8], sector: u32, bytes: &[u8]) {
        img[sector as usize * 512..][..bytes.len()].copy_from_slice(bytes);
    }

    /// A disk with 1 MiB BFS volumes: Haiku, Data, and as logical ones Old and
    /// More.
    fn volumes() -> Vec<u8> {
        // autorewritten
        let mut img = vec![0; SECTORS as usize * 512];
        for (start, name) in [
            (HAIKU, "Haiku"),
            (DATA, "Data"),
            (LOGICALS + 8, "Old"),
            (LOGICALS + 4096 + 8, "More"),
        ] {
            let mut bfs = crate::probe::bfs::sample::image(name);
            // Its size: 512 blocks of 2 KiB.
            bfs[560..568].copy_from_slice(&512u64.to_le_bytes());
            put(&mut img, start, &bfs);
        }
        img
    }

    const FAT_SERIAL: u32 = 0x1a2b_3c4d;

    /// A FAT of 2 MiB at `ESP_AT`.
    fn put_esp(img: &mut [u8]) {
        let fat = crate::probe::fat::sample::fat16(4096, FAT_SERIAL, "EFI");
        put(img, ESP_AT, &fat);
    }

    /// `volumes` with an MBR: (number, boot flag, type, first sector) of each
    /// entry, 1 MiB each but an ESP's (2 MiB) and an extended one's (4 MiB,
    /// with two logical ones).
    fn mbr(entries: &[(usize, u8, u8, u32)]) -> Vec<u8> {
        // autorewritten
        let mut img = volumes();
        img[440..444].copy_from_slice(&0x5eed_0028_u32.to_le_bytes());
        for &(number, flag, ty, start) in entries {
            let sectors = match ty {
                EXTENDED => 8192,
                ESP => 4096,
                _ => 2048,
            };
            mbr_entry(&mut img, number - 1, flag, ty, start, sectors);
            if ty == ESP {
                put_esp(&mut img);
            }
            if ty == EXTENDED {
                // A table in each half: its volume, and where the next one is.
                let (first, second) = (start as usize * 512, (start as usize + 4096) * 512);
                mbr_entry(&mut img[first..], 0, 0, BFS, 8, 2048);
                mbr_entry(&mut img[first..], 1, 0, EXTENDED, 4096, 4096);
                mbr_entry(&mut img[second..], 0, 0, BFS, 8, 2048);
            }
        }
        img
    }

    /// `volumes` with a GPT of 1 MiB partitions, by each entry's first
    /// sector: 0 for an empty entry, `ESP_AT` for the ESP (2 MiB).
    fn gpt(entries: &[u32]) -> Vec<u8> {
        // autorewritten
        const EMPTY: &str = "00000000-0000-0000-0000-000000000000";
        /// A BFS partition's type, and as good as any for an entry's own GUID.
        const BFS_GUID: &str = "42465331-3ba3-10f1-802a-4861696b7521";
        let mut img = volumes();
        put_esp(&mut img);
        let part = |&start: &u32| {
            let (ty, sectors) = match start {
                0 => (EMPTY, 2048),
                ESP_AT => (crate::parttable::ESP, 4096),
                _ => (BFS_GUID, 2048),
            };
            let first = u64::from(start);
            (ty, BFS_GUID, first, first + sectors - 1, 0, "")
        };
        let spec = GptSpec {
            disk_guid: "11111111-2222-3333-4444-555555555555",
            parts: entries.iter().map(part).collect(),
        };
        write_gpt(&mut img, 512, &spec);
        img
    }

    /// Where a volume is mounted, and its node in `DIR`.
    type Mounts<'a> = &'a [(&'a str, &'a str)];

    /// df's answers for `mounts`, each a BFS but /EFI.
    fn df_says(mounts: Mounts<'_>) -> FakeRunner {
        let mut table = "Volume\n Type Total Free Flags Used% Device\n".to_string();
        for (at, node) in mounts {
            let ty = if *at == "/EFI" { "fat" } else { "bfs" };
            table += &format!("{at}\n {ty} 1.0 MiB 0.5 MiB QAM-P-W 50% {DIR}/{node}\n");
        }
        FakeRunner::default().with("df", &table)
    }

    /// `df /boot`'s answer for Haiku's volume, half full.
    const DF_BOOT: &str = "   Mounted at: /boot\n   Block Size:    2.0 KiB (2048 byte)\n Total Blocks:    1.0 MiB (512 blocks)\n  Free Blocks:    0.5 MiB (256 blocks)\n";

    /// The Haiku whose one disk is IMG, and whose tools are RUNNER's.
    fn haiku(img: &[u8], runner: impl Runner + 'static) -> (Tree, Sys) {
        let t = Tree::new("haiku");
        t.file(&format!("{DIR}/raw"), img);
        let sys = sys_of(&t, runner);
        (t, sys)
    }

    fn dumped(sys: &Sys) -> Value {
        let os = crate::osrel::parse("ID=haiku\n");
        report(sys, Family::Haiku, Some(&os), "2026-12-23T00:00:00Z")
    }

    /// The dump of the disk IMG, with /boot on its node BOOT.
    fn dump_of(img: &[u8], boot: &str) -> Value {
        let (_t, sys) = haiku(img, df_says(&[("/boot", boot)]));
        dumped(&sys)
    }

    fn partitions(dump: &Value) -> &[Value] {
        dump.arr_at(&["storage", "disks", "0", "partitions"])
    }

    fn warnings(dump: &Value) -> Vec<&str> {
        let warnings = dump.arr_at(&["warnings"]).iter();
        warnings.filter_map(Value::as_str).collect()
    }

    fn options() -> Options {
        let Ok(Parsed::Run(options)) = parse_args(&["l.json".to_string()]) else {
            unreachable!()
        };
        options
    }

    /// What load runs to put the dump L's disk on the disk TO.
    fn built_onto(l: &Layout, to: &str) -> commands::Built {
        let mapping = Mapping {
            pairs: vec![(DISK.into(), to.into())],
            ..Mapping::default()
        };
        commands::build(l, &options(), &mapping)
    }

    // ---- the numbers in a dump, and in what load makes of it

    /// A disk for the numbering tests, and what Haiku makes of its table.
    struct Numbered {
        what: &'static str,
        img: Vec<u8>,
        /// Each partition in the table's order, as Haiku's node names it.
        nodes: &'static [&'static str],
        /// The volumes mounted, /boot first.
        mounts: Mounts<'static>,
        /// The volumes load makes on its target: (node, volume name).
        made: &'static [(&'static str, &'static str)],
    }

    #[rustfmt::skip]
    fn numbered() -> Vec<Numbered> {
        // autorewritten
        let case = |what, img, nodes, mounts, made| Numbered { what, img, nodes, mounts, made };
        vec![
            case("MBR, no empty entry before a used one",
                mbr(&[(1, ACTIVE, BFS, HAIKU), (2, 0, BFS, DATA)]),
                &["0", "1"], &[("/boot", "0"), ("/Data", "1")], &[("0", "Haiku"), ("1", "Data")]),
            case("MBR, entry 1 empty",
                mbr(&[(2, ACTIVE, BFS, HAIKU)]),
                &["0"], &[("/boot", "0")], &[("0", "Haiku")]),
            case("MBR, entry 1 empty, another volume before Haiku",
                mbr(&[(2, 0, BFS, DATA), (3, ACTIVE, BFS, HAIKU)]),
                &["0", "1"], &[("/boot", "1")], &[("0", "Data"), ("1", "Haiku")]),
            case("MBR, entries 2 and 3 empty",
                mbr(&[(1, ACTIVE, BFS, HAIKU), (4, 0, BFS, DATA)]),
                &["0", "1"], &[("/boot", "0"), ("/Data", "1")], &[("0", "Haiku"), ("1", "Data")]),
            // Haiku skips an entry with a boot flag that is none and one
            // past the disk's end; load writes the first with a sound one.
            case("MBR, entry 1 with an odd boot flag",
                mbr(&[(1, ODD, BFS, DATA), (2, ACTIVE, BFS, HAIKU)]),
                &["part1", "0"], &[("/boot", "0")], &[("0", "Data"), ("1", "Haiku")]),
            case("MBR, an ESP before Haiku with an odd boot flag",
                mbr(&[(1, ODD, ESP, ESP_AT), (2, ACTIVE, BFS, HAIKU)]),
                &["part1", "0"], &[("/boot", "0")], &[("1", "Haiku")]),
            case("MBR, entry 1 past the disk's end",
                mbr(&[(1, 0, BFS, PAST_END), (2, ACTIVE, BFS, HAIKU)]),
                &["part1", "0"], &[("/boot", "0")], &[("1", "Haiku")]),
            case("MBR with logical partitions",
                mbr(&[(1, ACTIVE, BFS, HAIKU), (2, 0, EXTENDED, LOGICALS)]),
                &["0", "1", "1_0", "1_1"], &[("/boot", "0"), ("/More", "1_1")],
                &[("0", "Haiku"), ("1_0", "Old"), ("1_1", "More")]),
            case("MBR with two extended partitions, entry 1 empty",
                mbr(&[(2, ACTIVE, BFS, HAIKU), (3, 0, EXTENDED, LOGICALS), (4, 0, EXTENDED, 16384)]),
                &["0", "1", "2", "1_0", "1_1", "2_0", "2_1"], &[("/boot", "0"), ("/Old", "1_0")],
                &[("0", "Haiku"), ("1_0", "Old"), ("1_1", "More")]),
            case("GPT, no empty entry before a used one",
                gpt(&[DATA, HAIKU]),
                &["0", "1"], &[("/boot", "1")], &[("0", "Data"), ("1", "Haiku")]),
            case("GPT, entries 1 and 3 empty",
                gpt(&[0, DATA, 0, HAIKU]),
                &["0", "1"], &[("/boot", "1")], &[("0", "Data"), ("1", "Haiku")]),
            case("GPT, entry 1 past the disk's end",
                gpt(&[PAST_END, HAIKU]),
                &["part1", "0"], &[("/boot", "0")], &[("1", "Haiku")]),
            case("MBR, entry 2 empty, an ESP after it",
                mbr(&[(1, ACTIVE, BFS, HAIKU), (3, 0, ESP, ESP_AT)]),
                &["0", "1"], &[("/boot", "0")], &[("0", "Haiku")]),
            case("MBR, entry 1 empty, an ESP before Haiku",
                mbr(&[(2, 0, ESP, ESP_AT), (3, ACTIVE, BFS, HAIKU)]),
                &["0", "1"], &[("/boot", "1")], &[("1", "Haiku")]),
            case("MBR, entry 1 empty, a mounted ESP before Haiku",
                mbr(&[(2, 0, ESP, ESP_AT), (3, ACTIVE, BFS, HAIKU)]),
                &["0", "1"], &[("/boot", "1"), ("/EFI", "0")], &[("1", "Haiku")]),
            case("MBR, entry 2 empty, nothing recognised after it",
                mbr(&[(1, ACTIVE, BFS, HAIKU), (3, 0, 0x83, 24576)]),
                &["0", "1"], &[("/boot", "0")], &[("0", "Haiku")]),
            case("GPT, entry 2 empty, an ESP after it",
                gpt(&[HAIKU, 0, ESP_AT]),
                &["0", "1"], &[("/boot", "0")], &[("0", "Haiku")]),
        ]
    }

    /// Haiku numbers the partitions it makes of a table, not its entries
    /// (QA 28): the dump and load's scan name them as df does, and load
    /// makes each volume on the node Haiku gives its partition on the target.
    #[test]
    fn partitions_are_numbered_as_haiku_numbers_them() {
        // autorewritten
        for c in numbered() {
            let what = c.what;
            let (_t, sys) = haiku(&c.img, df_says(c.mounts));
            let l = Layout::from_json(dumped(&sys)).unwrap();
            let parts = &l.disks[0].parts;
            let want: Vec<String> = c.nodes.iter().map(|n| format!("{DISK}_{n}")).collect();
            let names: Vec<&str> = parts.iter().map(|p| p.name.as_str()).collect();
            assert_eq!(names, want, "{what}");
            let here = crate::other::load::scan(&sys, Family::Haiku, &options(), &[]);
            let scanned = here.disks[0].parts.iter();
            let names: Vec<&str> = scanned.map(|p| p.name.as_str()).collect();
            assert_eq!(names, want, "{what}: load's scan");

            // Each volume is mounted where df says, by its own name.
            for (at, _) in c.mounts {
                let name = if *at == "/boot" { "Haiku" } else { &at[1..] };
                let labels: Vec<&str> = parts
                    .iter()
                    .map(|p| l.device(&p.name).unwrap())
                    .filter(|p| p.arr_at(&["mounted_at"]).contains(&Value::from(*at)))
                    .filter_map(|p| p.str_at(&["content", "label"]))
                    .collect();
                assert_eq!(labels, [name], "{what}: {at}");
            }

            let b = built_onto(&l, "scsi_3_0_0");
            assert_eq!(b.problems, [""; 0], "{what}");
            let on_bfs = |stage: Stage, tool: &str| -> Vec<&[String]> {
                let commands = b.stage(stage).iter().map(|c| c.argv.as_slice());
                commands
                    .filter(|argv| argv.starts_with(&[tool, "-t", "bfs"].map(String::from)))
                    .collect()
            };
            let node = |path: &str| -> String {
                let node = path.strip_prefix("/dev/disk/scsi/3/0/0/");
                node.unwrap_or_else(|| panic!("{what}: {path}")).into()
            };
            let made: Vec<(String, &str)> = on_bfs(Stage::Format, "mkfs")
                .into_iter()
                .map(|argv| {
                    let [.., path, name] = argv else { panic!() };
                    (node(path), name.as_str())
                })
                .collect();
            let want: Vec<(String, &str)> =
                c.made.iter().map(|&(n, name)| (n.into(), name)).collect();
            assert_eq!(made, want, "{what}");
            let mounted: Vec<String> = on_bfs(Stage::Mount, "mount")
                .iter()
                .map(|argv| node(&argv[3]))
                .collect();
            let (root, _) = c.made.iter().find(|(_, name)| *name == "Haiku").unwrap();
            assert_eq!(mounted, [*root], "{what}");
        }
    }

    /// A target disk sdq of MIB: blank, or IMG, its partitions named as in the
    /// dump THERE of it.
    fn target(mib: u64, img: &[u8], there: Option<&Value>) -> Tree {
        // autorewritten
        let t = Tree::new("haiku-onto");
        t.file("/proc/self/mountinfo", "")
            .file("/proc/swaps", "Filename\tType\tSize\tUsed\tPriority\n")
            .disk("sdq", "8:0", img, 512)
            .file("/sys/block/sdq/size", format!("{}\n", mib << 11));
        for p in there.map_or(&[][..], partitions) {
            let name = p.get_str("name").unwrap().replace(DISK, "sdq");
            let [n, at, len] = ["number", "start_lba", "sectors"].map(|k| p.get_u64(k).unwrap());
            let number = u32::try_from(n).unwrap();
            t.partition("sdq", &name, &format!("8:{n}"), number, at, len, img);
        }
        t
    }

    /// `load ARGS` of the dump V in place, on the disk IMG, of which NOW is a
    /// dump: its exit status, the volumes it makes and mounts ("mkfs 0, mkfs
    /// 2", by their nodes) or status's word on the format stage, and what it
    /// says.
    fn in_place(v: &Value, img: &[u8], now: &Value, args: &str) -> (u8, String, String) {
        // autorewritten
        const VERSION: &str = "/usr/sbin/rustic-bko --version";
        let t = target(16, img, Some(now));
        for p in partitions(now) {
            let name = p.get_str("name").unwrap();
            let node = name.strip_prefix("scsi_2_0_0_").unwrap();
            if !node.starts_with("part") {
                let [at, len] =
                    ["start_lba", "sectors"].map(|k| p.get_u64(k).unwrap() as usize * 512);
                t.file(&format!("/dev/disk/sdq/{node}"), &img[at..][..len]);
            }
        }
        for tool in "sh mkdir mkfs mount unmount makebootable rustic-bko".split(' ') {
            t.file(&format!("/usr/sbin/{tool}"), "");
        }
        t.bko_holt();
        let runner = FakeRunner::default().with(VERSION, "rustic 0.11.4+backotter.4\n");
        let sys = sys_of(&t, runner);

        let all = format!("l.json --map {DISK}=sdq --repo /srv/repo {args}");
        let all: Vec<String> = all.split(' ').map(String::from).collect();
        let Ok(Parsed::Run(options)) = parse_args(&all) else {
            panic!("{args}")
        };
        let (code, out, err) = crate::load::run(&options, &v.pretty(), &sys);
        let step = |line: &str| match line.split(' ').next()? {
            "format" => Some(line.split_whitespace().collect::<Vec<_>>().join(" ")),
            tool @ ("mkfs" | "mount") => {
                let mut words = line.split(' ');
                let node = words.find_map(|w| w.strip_prefix("/dev/disk/sdq/"))?;
                Some(format!("{tool} {node}"))
            }
            _ => None,
        };
        let steps: Vec<String> = out.lines().filter_map(step).collect();
        (code, steps.join(", "), err)
    }

    const FORMAT: &str = "--only format --erase sdq";
    const MOUNT: &str = "--only mount";
    const STAGES: [&str; 5] = [
        FORMAT,
        MOUNT,
        "--only restore",
        "--only boot",
        "--through boot",
    ];

    /// On the table load wrote, or the source's own, each stage by itself
    /// makes and mounts the volumes on the nodes df has there.
    #[test]
    fn stages_on_the_dumps_table_go_on() {
        // autorewritten
        for c in numbered() {
            if c.nodes.iter().any(|n| n.starts_with("part")) {
                continue;
            }
            let (_t, sys) = haiku(&c.img, df_says(c.mounts));
            let v = dumped(&sys);
            let run = |args| {
                let (code, steps, err) = in_place(&v, &c.img, &v, args);
                assert_ne!(code, 4, "{} {args}: {err}", c.what);
                steps
            };
            let [format, mount, ..] = STAGES.map(run);
            let (_, boot) = c.mounts[0];
            assert_eq!(mount, format!("mount {boot}"), "{}", c.what);
            // It makes every BFS, and what was mounted.
            let mut want: Vec<String> = c
                .nodes
                .iter()
                .zip(partitions(&v))
                .filter(|(node, p)| {
                    p.str_at(&["content", "type"]) == Some("befs")
                        || c.mounts.iter().any(|(_, mounted)| mounted == *node)
                })
                .map(|(node, _)| format!("mkfs {node}"))
                .collect();
            let mut made: Vec<&str> = format.split(", ").collect();
            want.sort();
            made.sort_unstable();
            assert_eq!(made, want, "{}", c.what);
        }
        // Load writes an odd boot flag as a sound one: Haiku then shows that
        // entry too, and the ones after it have load's numbers.
        let table = |flag| mbr(&[(1, flag, BFS, DATA), (2, ACTIVE, BFS, HAIKU)]);
        let (v, now) = (dump_of(&table(ODD), "0"), table(0));
        let (code, steps, err) = in_place(&v, &now, &dump_of(&now, "1"), MOUNT);
        assert_eq!((code, steps.as_str()), (0, "mount 1"), "{err}");
    }

    /// Haiku numbers a partition made since the dump too, and so those after
    /// it anew, and skips some entries (QA 28).  A run that leaves such a
    /// table as it is would take a wrong partition: refused with nothing
    /// written, and with the way on.  Status and close aren't.
    #[test]
    fn a_table_that_stays_has_to_be_the_dumps() {
        // autorewritten
        const CHANGED: &str = "its partition table isn't the dump's";
        const SKIPPED: &str = "Haiku makes no partition of an entry of its partition table";
        // The ways on.
        const ERASE: &str = "with --only partition --erase /dev/sdq ";
        const UNDO: &str = "undo the change to the table there, or dump and back up again";
        const BIGGER: &str = "to this disk: use a disk of at least ";
        /// Where nothing is yet but the volume Old.
        const NEW: u32 = LOGICALS + 8;
        // One across the end, with Data's volume on it.
        let mut cut = gpt(&[HAIKU, ACROSS]);
        let data = DATA as usize * 512;
        cut.copy_within(data..data + 1024 * 512, ACROSS as usize * 512);
        let two = gpt(&[HAIKU, DATA]);
        let odd = mbr(&[(1, ACTIVE, BFS, HAIKU), (2, ODD, BFS, DATA)]);
        let (root, logicals) = ((2, ACTIVE, BFS, HAIKU), (3, 0, EXTENDED, LOGICALS));
        #[rustfmt::skip]
        let cases = [
            ("a new one between two", gpt(&[HAIKU, 0, DATA]), gpt(&[HAIKU, NEW, DATA]), "0", CHANGED, ERASE),
            ("a new one before Haiku", gpt(&[0, HAIKU]), gpt(&[DATA, HAIKU]), "1", CHANGED, ERASE),
            ("a new one before Haiku, on an MBR",
                mbr(&[root, logicals]), mbr(&[(1, 0, BFS, DATA), root, logicals]), "1", CHANGED, UNDO),
            ("a new one after all", gpt(&[HAIKU]), two.clone(), "0", CHANGED, ERASE),
            ("the two change entries", two.clone(), gpt(&[DATA, HAIKU]), "1", CHANGED, ERASE),
            ("one moved", two.clone(), gpt(&[HAIKU, NEW]), "0", CHANGED, ERASE),
            ("one deleted", two, gpt(&[HAIKU]), "0", CHANGED, ERASE),
            ("one of another size",
                mbr(&[root, (3, 0, BFS, DATA)]), mbr(&[root, (3, 0, ESP, DATA)]), "0", CHANGED, ERASE),
            ("one past the disk's end", cut.clone(), cut, "0", SKIPPED, BIGGER),
            ("one with an odd boot flag", odd.clone(), odd, "0", SKIPPED, ERASE),
        ];
        for (what, was, now, boot, why, way) in cases {
            let (v, there) = (dump_of(&was, "0"), dump_of(&now, boot));
            for args in STAGES {
                let (code, _, err) = in_place(&v, &now, &there, args);
                assert_eq!(code, 4, "{what}, {args}: {err}");
                // (With one of the dump's gone, --through writes the table,
                // for which it needs --erase.)
                if args.starts_with("--only") {
                    let said = err.lines().find(|l| l.contains(why)).unwrap_or("");
                    assert!(said.contains(way), "{what}, {args}: {err}");
                    assert_eq!(said.contains(ERASE), way == ERASE, "{what}: {said}");
                }
            }
            for args in ["--only status", "--only close"] {
                let (code, _, err) = in_place(&v, &now, &there, args);
                assert_ne!(code, 4, "{what}, {args}: {err}");
                assert!(!err.contains(why), "{what}, {args}: {err}");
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
        // autorewritten
        const ALL: &str = "mkfs 0, mkfs 1, mount 0";
        const STATUS: &str =
            "format not done (not made yet: /dev/disk/sdq/0 (befs), /dev/disk/sdq/1 (befs))";
        let v = dump_of(&gpt(&[0, HAIKU, 0, DATA]), "0");
        let blank = vec![0; SECTORS as usize * 512];
        let other = gpt(&[24576]);
        for (img, args, want) in [
            (&blank, "--through plan", ALL),
            (&blank, "--only plan", ALL),
            (&blank, "--only status", STATUS),
            (&blank, "--only format", "mkfs 0, mkfs 1"),
            (&blank, "--only mount", "mount 0"),
            (&other, "--through plan --erase sdq", ALL),
            (&other, "--only plan --erase sdq", ALL),
            (&other, "--only status", STATUS),
        ] {
            let (code, steps, err) = in_place(&v, img, &dump_of(img, "0"), args);
            assert_eq!((code, steps.as_str()), (0, want), "{args}: {err}");
        }
    }

    // ---- a dump's problems

    /// V, a dump by this bko-holt, with the partitions as an older one named
    /// them: by the table's numbers less one.
    fn older(v: &Value) -> Value {
        let mut v = v.clone();
        let parts = v.at_mut(&["storage", "disks", "0", "partitions"]);
        for p in parts.and_then(Value::as_array_mut).unwrap() {
            let n = p.get_u64("number").unwrap() - 1;
            p.put("name", format!("{DISK}_{n}"));
        }
        v
    }

    /// The problems of CODE, each after its FIELD.
    fn coded(problems: &Problems, code: ProblemCode, field: &str) -> Vec<String> {
        problems
            .iter()
            .filter(|p| p.code == code)
            .map(|p| format!("{}: {p}", p.str_field(field).unwrap_or("?")))
            .collect()
    }

    /// An older bko-holt named a dump's partitions by the table's entries
    /// (QA 28).  Where Haiku has the same names the dump loads as ever; else
    /// it is refused.  This bko-holt's dump of the same disk isn't.
    #[test]
    fn an_older_dump_with_wrong_names_is_refused() {
        // autorewritten
        // What load says of it on a machine with no disk.
        let refusals = |v: &Value| {
            let t = Tree::new("haiku-layout");
            let sys = sys_of(&t, FakeRunner::default());
            let l = Layout::from_json(v.clone()).unwrap();
            let mapping = crate::load::target::prepare(&l, &options(), &sys).mapping;
            coded(&mapping.problems, ProblemCode::LayoutInconsistent, "dev")
        };
        let cases = numbered();
        let mut same = 0;
        for c in &cases {
            let (_t, sys) = haiku(&c.img, df_says(c.mounts));
            let now = dumped(&sys);
            let was = older(&now);
            assert_eq!(refusals(&now), [""; 0], "{}", c.what);
            if was == now {
                same += 1;
                continue;
            }
            let got = refusals(&was);
            assert!(
                got.len() == 1
                    && got[0].starts_with("scsi_2_0_0: scsi_2_0_0: an older bko-holt ")
                    && got[0].contains("dump and back up again"),
                "{}: {got:?}",
                c.what
            );
        }
        assert!(same > 0 && same < cases.len());
    }

    fn problems_of(v: &Value) -> Vec<Problem> {
        layout_problems(&Layout::from_json(v.clone()).unwrap())
    }

    /// A dump is an older bko-holt's where every partition has the name that
    /// one gave it, and Haiku has another for one of them.
    #[test]
    fn a_misnumbered_disk_is_told_by_all_its_names() {
        // autorewritten
        let misnumbered = Problem::new(
            ProblemCode::LayoutInconsistent,
            "scsi_2_0_0: an older bko-holt made this dump and misnumbered this disk's partitions: dump and back up again with this bko-holt; if the machine is gone, the files are still in the backup and can be restored by hand",
        )
        .with("dev", DISK);
        let entries_2_and_3 = mbr(&[(2, ACTIVE, BFS, HAIKU), (3, 0, BFS, DATA)]);
        let was = older(&dump_of(&entries_2_and_3, "0"));
        assert_eq!(problems_of(&was), [misnumbered.clone()]);

        let mut renamed = was.clone();
        let part = renamed.at_mut(&["storage", "disks", "0", "partitions", "1"]);
        part.unwrap().put("name", "scsi_2_0_0_7");
        assert_eq!(problems_of(&renamed), [""; 0]);
        let mut tableless = was.clone();
        let disk = tableless.at_mut(&["storage", "disks", "0"]);
        disk.unwrap().put("partition_table", Value::Null);
        assert_eq!(problems_of(&tableless), [""; 0]);
        let mut anothers = Layout::from_json(was).unwrap();
        anothers.v.get_mut("os").unwrap().put("family", "freebsd");
        assert_eq!(layout_problems(&anothers), [""; 0]);

        // Haiku skips an entry that goes past the disk's end: a GPT's, not an
        // MBR's.
        let v = older(&dump_of(&gpt(&[ACROSS, HAIKU]), "0"));
        assert_eq!(problems_of(&v), [misnumbered.clone()]);
        let v = older(&dump_of(
            &mbr(&[(1, 0, BFS, ACROSS), (2, ACTIVE, BFS, HAIKU)]),
            "1",
        ));
        assert_eq!(problems_of(&v), [""; 0]);

        // Haiku skips an entry whose odd boot flag the table's problems tell.
        let entries_1_and_2 = mbr(&[(1, 0, BFS, DATA), (2, ACTIVE, BFS, HAIKU)]);
        let mut v = dump_of(&entries_1_and_2, "1");
        for (said, is_misnumbered) in [
            ("entry 1 has boot flag 0x81", true),
            ("entry 11 has boot flag 0x81", false),
            ("no entry 1 has boot flag 0x81", false),
        ] {
            let table = v.at_mut(&["storage", "disks", "0", "partition_table"]);
            table.unwrap().put("problems", vec![said.to_string()]);
            let want = if is_misnumbered {
                &[misnumbered.clone()][..]
            } else {
                &[]
            };
            assert_eq!(problems_of(&v), want, "{said}");
        }
    }

    /// The plan for the dump V's disk onto a blank one of MIB.
    fn planned_onto(v: &Value, mib: u64) -> plan::Planned {
        let t = target(mib, &[], None);
        let sys = sys_of(&t, FakeRunner::default());
        let mut options = options();
        options.maps = vec![(DISK.into(), "sdq".into())];
        plan::check(&Layout::from_json(v.clone()).unwrap(), &options, &sys)
    }

    /// The plan's refusals of a disk as it is.
    fn refused(p: &plan::Planned) -> Vec<String> {
        coded(&p.problems, ProblemCode::Unsupported, "disk")
    }

    /// An entry past the disk's end (a disk copied to a smaller one), of
    /// which Haiku makes nothing, or one that ends there: write-table refuses
    /// it on a disk of that size, once that is wiped, so the plan does, and
    /// the dump warns.  A disk it fits on takes it.
    #[test]
    fn an_entry_past_the_disks_end_is_refused_before_the_wipe() {
        // autorewritten
        for (what, img, part, least) in [
            (
                "MBR, before Haiku's",
                mbr(&[(1, 0, BFS, PAST_END), (2, ACTIVE, BFS, HAIKU)]),
                "part1",
                "20.5 MiB (21528576 bytes)",
            ),
            (
                "MBR, after Haiku's",
                mbr(&[(1, ACTIVE, BFS, HAIKU), (2, 0, BFS, PAST_END)]),
                "part2",
                "20.5 MiB (21528576 bytes)",
            ),
            (
                "MBR, across the end",
                mbr(&[(1, ACTIVE, BFS, HAIKU), (2, 0, BFS, ACROSS)]),
                "1",
                "16.5 MiB (17301504 bytes)",
            ),
            (
                "GPT",
                gpt(&[PAST_END, HAIKU]),
                "part1",
                "21.5 MiB (22577152 bytes)",
            ),
        ] {
            let why =
                format!("its partitions go past the end of a disk of 16 MiB (scsi_2_0_0_{part}): ");
            let way = format!("; use a disk of at least {least}, or ");
            let says = |texts: &[&str], subject: &str| {
                assert!(
                    texts.len() == 1
                        && texts[0].starts_with(&format!("{subject}: {why}"))
                        && texts[0].contains(&way),
                    "{what}: {texts:?}"
                );
            };
            let v = dump_of(&img, "0");
            says(&warnings(&v), DISK);
            let got = refused(&planned_onto(&v, 16));
            let got: Vec<&str> = got.iter().map(String::as_str).collect();
            says(&got, "scsi_2_0_0: scsi_2_0_0 -> /dev/sdq");

            let plan = planned_onto(&v, 21);
            assert_eq!(refused(&plan), [""; 0], "{what}");
            let root = format!("mount -t bfs /dev/disk/sdq/{} ", u8::from(part == "part1"));
            let mut steps = plan.built.stage(Stage::Mount).iter();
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
        // autorewritten
        let mut seen = 0;
        for c in numbered() {
            let Some((_, node)) = c.mounts.iter().find(|(_, node)| node.contains('_')) else {
                continue;
            };
            seen += 1;
            let on_logical = format!(": Haiku is on a logical partition (scsi_2_0_0_{node}), ");
            for (mounts, why) in [
                (c.mounts, " is an extended one, "),
                (&[("/boot", *node)], &on_logical),
            ] {
                let (_t, sys) = haiku(&c.img, df_says(mounts));
                let got = refused(&planned_onto(&dumped(&sys), 16));
                assert!(
                    got.len() == 1
                        && got[0].starts_with("scsi_2_0_0: scsi_2_0_0: ")
                        && got[0].contains(why),
                    "{}: {got:?}",
                    c.what
                );
            }
        }
        assert_eq!(seen, 2);
    }

    /// / is what fstab's first line for it says; and an older bko-holt's names
    /// are a disk's one problem where it has both.
    #[test]
    fn the_root_is_the_first_in_fstab() {
        // autorewritten
        const LOGICAL: &str = r#"{"file": "/", "resolves_to": "scsi_2_0_0_1_1"}"#;
        const PRIMARY: &str = r#"{"file": "/", "resolves_to": "scsi_2_0_0_0"}"#;
        const NOWHERE: &str = r#"{"file": "/"}"#;
        const OTHER: &str = r#"{"file": "/x", "resolves_to": "scsi_2_0_0_1_1"}"#;
        let on_logical = Problem::new(
            ProblemCode::Unsupported,
            "scsi_2_0_0: Haiku is on a logical partition (scsi_2_0_0_1_1), and load can't make an extended one on Haiku, so the restore would stop there with the disk wiped: move Haiku to a primary partition, then dump and back up again",
        )
        .with("disk", DISK);
        let img = mbr(&[(1, ACTIVE, BFS, HAIKU), (2, 0, EXTENDED, LOGICALS)]);
        let mut l = Layout::from_json(dump_of(&img, "1_1")).unwrap();
        assert_eq!(layout_problems(&l), [on_logical.clone()]);
        for (lines, refused) in [
            (&[OTHER, LOGICAL, PRIMARY][..], true),
            (&[PRIMARY, LOGICAL], false),
            (&[NOWHERE, LOGICAL], false),
            (&[OTHER], false),
        ] {
            let lines = lines.iter().map(|line| crate::json::parse(line).unwrap());
            let fstab: Vec<Value> = lines.collect();
            l.v.get_mut("storage").unwrap().put("fstab", fstab);
            let want = if refused {
                &[on_logical.clone()][..]
            } else {
                &[]
            };
            assert_eq!(layout_problems(&l), want);
        }

        let mut was = older(&dump_of(&img, "1_1"));
        let root = was.at_mut(&["storage", "fstab", "0"]);
        root.unwrap().put("resolves_to", "scsi_2_0_0_4");
        let codes: Vec<ProblemCode> = problems_of(&was).iter().map(|p| p.code).collect();
        assert_eq!(codes, [ProblemCode::LayoutInconsistent]);
    }

    // ---- df

    fn volumes_of(rows: &[(&str, &str, &str)]) -> Vec<(String, String, String)> {
        let row = |&(at, ty, dev): &(&str, &str, &str)| (at.into(), ty.into(), dev.into());
        rows.iter().map(row).collect()
    }

    #[test]
    fn names_and_df() {
        // autorewritten
        const BOOT: (&str, &str, &str) = ("/boot", "bfs", "/dev/disk/scsi/2/0/0/0");
        let t = "\u{1b}[1mVolume\u{1b}[0m\n Type        Total      Free      Flags   Used%  Device\n----------- ---------- --------- ------- ------ -------------------\n\u{1b}[1m/boot             \u{1b}[0m\n        bfs   16.0 GiB  13.4 GiB QAM-P-W    16% /dev/disk/scsi/2/0/0/0  \n\u{1b}[1m/boot/system      \u{1b}[0m\n  packagefs          0         0 QAM-P--   100%                         \n";
        assert_eq!(parse_df(t), volumes_of(&[BOOT]));
        assert_eq!(parse_df_wrapped(t), volumes_of(&[BOOT]));
        // haiku6's df with the repository mounted at /tmp/bko-repo (/tmp is
        // /boot/system/cache/tmp): the long mount point wraps (RT14 rt17a).
        let t = "\u{1b}[1mVolume\u{1b}[0m\n Type        Total      Free      Flags   Used%  Device\n----------- ---------- --------- ------- ------ -------------------\n\u{1b}[1m/boot             \u{1b}[0m\n        bfs  875.0 MiB 226.0 MiB QAM-P-W    74% /dev/disk/scsi/2/0/0/0  \n\u{1b}[1m/boot/system      \u{1b}[0m\n  packagefs          0         0 QAM-P--   100%                         \n\u{1b}[1m/boot/home/config \u{1b}[0m\n  packagefs          0         0 QAM-P--   100%                         \n\u{1b}[1m/boot/system/cache/tmp/bko-repo \n                  \u{1b}[0m\n        bfs   16.0 GiB  11.8 GiB QAM-P--    26% /dev/disk/scsi/2/3/0/0  \n";
        // (The report's reading, as before: the wrapped one isn't read.)
        assert_eq!(parse_df(t), volumes_of(&[BOOT]));
        let repo = "/dev/disk/scsi/2/3/0/0";
        assert_eq!(
            parse_df_wrapped(t),
            volumes_of(&[BOOT, ("/boot/system/cache/tmp/bko-repo", "bfs", repo)])
        );
        assert_eq!(dev_name(repo).as_deref(), Some("scsi_2_3_0_0"));
    }

    #[test]
    fn a_df_volume_is_two_lines() {
        // autorewritten
        for (text, rows) in [
            ("", &[][..]),
            ("/a", &[]),
            ("/a\n", &[]),
            ("/a\nbfs /dev/x", &[("/a", "bfs", "/dev/x")]),
            // One word is both the type and the device.
            ("/a\n/dev/x", &[("/a", "/dev/x", "/dev/x")]),
            ("/a\nbfs /dev", &[]),
            ("/a\nbfs /dev/x y", &[]),
            // A mount point may follow a tab, but no space: a type's line does.
            ("\t/a b \nbfs /dev/x", &[("/a b", "bfs", "/dev/x")]),
            (" /a\nbfs /dev/x", &[]),
            ("a\nbfs /dev/x", &[]),
            // Any two lines that follow each other, none left out for another.
            (
                "/a\n/b /dev/x\nbfs /dev/y\n/a\nbfs /dev/x",
                &[
                    ("/a", "/b", "/dev/x"),
                    ("/b /dev/x", "bfs", "/dev/y"),
                    ("/a", "bfs", "/dev/x"),
                ],
            ),
            // An escape ends at its first letter, and with its line.
            (
                "\u{1b}[1;\u{1b}[0m/a\u{1b}[9\nbfs /dev/x\u{1b}",
                &[("/a", "bfs", "/dev/x")],
            ),
        ] {
            assert_eq!(parse_df(text), volumes_of(rows), "{text:?}");
            assert_eq!(parse_df_wrapped(text), volumes_of(rows), "{text:?}");
        }
        // Only the wrapped reading passes over lines with nothing to see.
        let blank = "/a\n\n \t\n\u{1b}[0m \nbfs /dev/x";
        assert_eq!(parse_df(blank), volumes_of(&[]));
        assert_eq!(
            parse_df_wrapped(blank),
            volumes_of(&[("/a", "bfs", "/dev/x")])
        );
    }

    /// `RT10m`: `df /boot`'s detailed form on haiku6 (hrev59866), exact to
    /// the block; another volume's answer, or a broken one, gives none.
    #[test]
    fn df_volume() {
        // autorewritten
        const TOTAL: u64 = 8_388_096 * 2048;
        const FREE: u64 = 7_038_887 * 2048;
        let t = "   Device No.: 3\n   Mounted at: /boot\n  Volume Name: \"Haiku\"\n  File System: bfs\n       Device: /dev/disk/scsi/2/0/0/0\n        Flags: QAM-P-W\n     I/O Size:   64.0 KiB (65536 byte)\n   Block Size:    2.0 KiB (2048 byte)\n Total Blocks:   16.0 GiB (8388096 blocks)\n  Used Blocks:    2.6 GiB (1349209 blocks)\n  Free Blocks:   13.4 GiB (7038887 blocks)\n      Usage %:   16.1 %\n  Total Nodes: 0\n   Used Nodes: 0\n   Free Nodes: 0\n   Root Inode: 524288\n";
        let answer = Some((TOTAL, FREE, FREE));
        assert_eq!(parse_df_volume(t, "/boot"), answer);
        for other in ["/Data", "/", "/boot/", "/boot/home", ""] {
            assert_eq!(parse_df_volume(t, other), None, "{other}");
        }
        assert_eq!(parse_df_volume("", "/boot"), None);
        for (from, to, want) in [
            ("(7038887 ", "(8388096 ", Some((TOTAL, TOTAL, TOTAL))),
            ("(7038887 ", "(8388097 ", None),
            ("(2048 byte)", "(0 byte)", None),
            ("(2048 byte)", "(4398046511104 byte)", None),
            ("(8388096 ", "(9007199254740992 ", None),
            ("(2048 byte)", "(2048)", None),
            ("(2048 byte)", "2048 byte", None),
            ("(2048 byte)", "()", None),
            ("2.0 KiB (2048", "(about) ( 2048", answer),
            ("Mounted at:", "Mounted on:", None),
            ("   Block Size:", "   Block:", None),
            (" Total Blocks", " Blocks", None),
            ("  Free Blocks", "  Blocks", None),
            // The first line of a name counts.
            (
                "   Block Size:",
                "\tBlock Size : (1 b)\nBlock Size:",
                answer,
            ),
            ("   Block Size:", "Block Size: ?\nBlock Size:", None),
        ] {
            assert!(t.contains(from), "{from}");
            assert_eq!(
                parse_df_volume(&t.replace(from, to), "/boot"),
                want,
                "{from} -> {to}"
            );
        }

        let runner = FakeRunner::default().with("df /boot", t);
        let calls = runner.calls.clone();
        let tree = Tree::new("haiku-usage");
        let sys = sys_of(&tree, runner);
        assert_eq!(usage(&sys, "/boot"), answer);
        assert_eq!(usage(&sys, "/Data"), None);
        assert_eq!(*calls.borrow(), ["df /boot", "df /Data"]);
    }

    // ---- the report

    /// What is mounted, a disk without a table, a device outside /dev/disk and
    /// a mount point twice too, but not one that df wraps.
    #[test]
    fn a_report_says_what_is_mounted() {
        // autorewritten
        let img = mbr(&[(1, ACTIVE, BFS, HAIKU), (2, 0, BFS, DATA)]);
        let table = "\
/boot\n bfs /dev/disk/scsi/2/0/0/0
/Data\n bfs /dev/disk/scsi/2/0/0/1
/again\n bfs /dev/disk/scsi/2/0/0/1
/boot/system/wrapped\n \n bfs /dev/disk/scsi/2/0/0/1
/whole\n bfs /dev/disk/scsi/2/1/0
/odd\n nfs /dev/x
/boot\n bfs /dev/z
/boot\n fat /dev/y
";
        let runner = FakeRunner::default()
            .with("hostname", " shredder\n")
            .with("df", table)
            .with("df /boot", DF_BOOT);
        let calls = runner.calls.clone();
        let (t, sys) = haiku(&img, runner);
        t.file("/dev/disk/scsi/2/1/0/raw", [0; 4096]);
        let v = dumped(&sys);

        assert_eq!(v.str_at(&["host", "hostname"]), Some("shredder"));
        assert_eq!(
            calls.borrow()[..7],
            [
                "hostname",
                "df",
                "df /Data",
                "df /again",
                "df /whole",
                "df /odd",
                "df /boot"
            ]
        );
        let mounted_at = |v: &Value| v.get("mounted_at").unwrap().compact();
        let at: Vec<String> = partitions(&v).iter().map(mounted_at).collect();
        assert_eq!(at, [r#"["/boot"]"#, r#"["/Data","/again"]"#]);
        let storage = v.get("storage").unwrap();
        let disks: Vec<String> = storage.arr_at(&["disks"]).iter().map(mounted_at).collect();
        assert_eq!(disks, ["[]", r#"["/whole"]"#]);

        let keys = |disk: &Value| -> Vec<String> {
            let fields = disk.as_object().unwrap().iter();
            fields.map(|(key, _)| key.clone()).collect()
        };
        let with_table = [
            "name",
            "path",
            "kind",
            "size_bytes",
            "size",
            "logical_sector_size",
            "partition_table",
            "partitions",
            "boot_code",
            "mounted_at",
        ];
        let without = with_table.into_iter().filter(|key| *key != "boot_code");
        assert_eq!(keys(&storage.arr_at(&["disks"])[0]), with_table);
        assert_eq!(
            keys(&storage.arr_at(&["disks"])[1]),
            without.collect::<Vec<_>>()
        );

        let mounts: Vec<String> = storage
            .arr_at(&["mounts"])
            .iter()
            .map(Value::compact)
            .collect();
        assert_eq!(
            mounts,
            [
                r#"{"target":"/boot","source":"/dev/disk/scsi/2/0/0/0","fstype":"bfs","device":"scsi_2_0_0_0"}"#,
                r#"{"target":"/Data","source":"/dev/disk/scsi/2/0/0/1","fstype":"bfs","device":"scsi_2_0_0_1"}"#,
                r#"{"target":"/again","source":"/dev/disk/scsi/2/0/0/1","fstype":"bfs","device":"scsi_2_0_0_1"}"#,
                r#"{"target":"/whole","source":"/dev/disk/scsi/2/1/0","fstype":"bfs","device":"scsi_2_1_0"}"#,
                r#"{"target":"/odd","source":"/dev/x","fstype":"nfs","device":"_dev_x"}"#,
                r#"{"target":"/boot","source":"/dev/z","fstype":"bfs","device":"_dev_z"}"#,
                r#"{"target":"/boot","source":"/dev/y","fstype":"fat","device":"_dev_y","size_bytes":1048576,"used_bytes":524288,"available_bytes":524288}"#,
            ]
        );
        // A BFS at /boot is the restored system's /.
        let fstab = storage.arr_at(&["fstab"]).iter().map(Value::compact);
        assert_eq!(
            fstab.collect::<Vec<_>>(),
            [
                r#"{"spec":"/dev/disk/scsi/2/0/0/0","file":"/","type":"bfs","options":"","freq":0,"passno":0,"resolves_to":"scsi_2_0_0_0","made_up":true}"#,
                r#"{"spec":"/dev/z","file":"/","type":"bfs","options":"","freq":0,"passno":0,"resolves_to":"_dev_z","made_up":true}"#,
            ]
        );
        assert_eq!(storage.get("swaps").unwrap().compact(), "[]");
        assert_eq!(
            v.get("boot").unwrap().compact(),
            r#"{"loader":{"name":"haiku","firmware":"bios","evidence":["Haiku's MBR and BFS boot block (makebootable)"]}}"#
        );
        assert_eq!(v.str_at(&["firmware", "mode"]), Some("bios"));
    }

    #[test]
    fn without_dfs_answer_a_report_goes_on() {
        // autorewritten
        let img = mbr(&[(1, ACTIVE, BFS, HAIKU)]);
        let runner = FakeRunner::default();
        let calls = runner.calls.clone();
        let (_t, sys) = haiku(&img, runner);
        let v = dumped(&sys);
        // Asked twice.
        assert_eq!(calls.borrow()[..3], ["hostname", "df", "df"]);
        let why = format!("`df` gives no answer: {}", crate::other::NO_MOUNTS);
        assert_eq!(warnings(&v)[0], why);
        assert_eq!(partitions(&v).len(), 1);
        for list in ["mounts", "fstab"] {
            assert_eq!(v.arr_at(&["storage", list]), [], "{list}");
        }
    }

    /// An ESP that isn't mounted is kept as its bytes (`esp_image`), as the
    /// other systems' dumps keep theirs, so load writes it back with the
    /// table rather than formatting it empty; a mounted one isn't.
    #[test]
    fn an_unmounted_esp_is_imaged() {
        // autorewritten
        let img = mbr(&[(1, ACTIVE, BFS, HAIKU), (2, 0, ESP, ESP_AT)]);
        let both = [("/boot", "0"), ("/EFI", "1")];
        for mounts in [&both[..1], &both] {
            let (_t, sys) = haiku(&img, df_says(mounts).with("df /boot", DF_BOOT));
            let v = dumped(&sys);
            let [boot, esp] = partitions(&v) else {
                panic!()
            };
            assert_eq!(esp.str_at(&["content", "type"]), Some("vfat"));
            let mounted = mounts.len() == 2;
            assert_eq!(esp.get("esp_image").is_some(), !mounted, "{mounts:?}");
            assert!(boot.get("esp_image").is_none());
            // The mounts' figures (RT10m): /boot's from `df /boot`; the
            // ESP's df gave none.
            let figure = |mount, key| v.u64_at(&["storage", "mounts", mount, key]);
            assert_eq!(figure("0", "size_bytes"), Some(512 * 2048));
            assert_eq!(figure("0", "used_bytes"), Some(256 * 2048));
            assert_eq!(figure("0", "available_bytes"), Some(256 * 2048));
            assert_eq!(figure("1", "size_bytes"), None);
        }
    }

    /// A bad sector is said once: the ESP's by its own field, any other as
    /// the disk's.
    #[test]
    fn a_bad_sector_is_said() {
        // autorewritten
        // An ESP with no FAT, so all of it is kept.
        let img = mbr(&[(1, ACTIVE, BFS, HAIKU), (2, 0, ESP, DATA)]);
        for (sector, in_esp) in [(HAIKU, false), (DATA + 3000, true)] {
            let (t, sys) = haiku(&img, df_says(&[("/boot", "0")]));
            let raw = format!("{DIR}/raw");
            crate::bytes::fail_read(&t.p(&raw), u64::from(sector) * 512);
            let v = dumped(&sys);
            let said = format!("{raw}: can't be read at byte ");
            let warned = warnings(&v).iter().any(|w| w.starts_with(&said));
            assert_eq!(warned, !in_esp, "{sector}: {:?}", warnings(&v));
            let esp = &partitions(&v)[1];
            assert_eq!(esp.get("esp_image_error").is_some(), in_esp, "{sector}");
        }
    }

    /// Audit other-6: an unmounted ESP too big to keep (over `ESP_IMAGE_MAX`
    /// of files, or over 4 GiB) is said, by the dump or by load's plan,
    /// which otherwise formats it empty and reports success.
    #[test]
    fn an_esp_too_big_to_image_is_said() {
        // autorewritten
        const START: u32 = 4096;
        // 70 MiB, every sector in use; and 5 GiB, sparse but for its FAT.
        for (sectors, filled) in [(143_360, true), (10_485_760, false)] {
            let fat = crate::probe::fat::sample::fat32(sectors, FAT_SERIAL, "EFI");
            let fat_end = START as usize * 512 + fat.len();
            let disk_end = (START + sectors) as usize * 512;
            let mut img = vec![0; if filled { disk_end } else { fat_end }];
            mbr_entry(&mut img, 0, ACTIVE, BFS, HAIKU, 2048);
            mbr_entry(&mut img, 1, 0, ESP, START, sectors);
            put(&mut img, HAIKU, &crate::probe::bfs::sample::image("Haiku"));
            put(&mut img, START, &fat);
            img[fat_end..].fill(0xa5);
            let boot = df_says(&[("/boot", "0")]).with("df /boot", DF_BOOT);
            let (t, sys) = haiku(&img, boot);
            let raw = std::fs::OpenOptions::new()
                .write(true)
                .open(t.p(&format!("{DIR}/raw")));
            raw.unwrap().set_len(disk_end as u64).unwrap();

            let v = dumped(&sys);
            let esp = &partitions(&v)[1];
            // The fixture: a FAT ESP, mounted nowhere, and not kept.
            assert_eq!(esp.str_at(&["content", "type"]), Some("vfat"));
            assert_eq!(
                esp.get("mounted_at"),
                Some(&Value::from(Vec::<Value>::new()))
            );
            assert!(esp.get("esp_image").is_none());

            let b = built_onto(&Layout::from_json(v.clone()).unwrap(), "sdq");
            let mut said = warnings(&v);
            said.extend(b.problems.iter().map(String::as_str));
            let names = ["ESP", "scsi_2_0_0_1", "/scsi/2/0/0/1"];
            assert!(
                said.iter()
                    .any(|text| names.iter().any(|name| text.contains(name))),
                "{} MiB ESP: {said:?}, notes {:?}",
                sectors / 2048,
                b.notes
            );
        }
    }

    /// Haiku's lsindex for a boot volume with BFS's own indices and, after
    /// them, `ADDED`: (mkindex's type word, lsindex's, the name).  Any other
    /// program is `0`'s.
    struct Indices(FakeRunner);

    const OWN: [(&str, &str, &str); 4] = [
        ("string", "Text", "BEOS:APP_SIG"),
        ("llong", "Int-64", "last_modified"),
        ("string", "Text", "name"),
        ("llong", "Int-64", "size"),
    ];
    const ADDED: [(&str, &str, &str); 3] = [
        ("string", "Text", "MAIL:from"),
        ("string", "Text", "META:name"),
        ("int", "Int-32", "PROJECT:number"),
    ];

    impl Runner for Indices {
        fn run(&self, prog: &str, args: &[&str]) -> Option<String> {
            // autorewritten
            if prog.rsplit('/').next() != Some("lsindex") {
                return self.0.run(prog, args);
            }
            // src/bin/lsindex.cpp's listings: --mkindex, -l, or the names.
            let line = |&(word, ty, name): &(&str, &str, &str)| {
                if args.contains(&"--mkindex") {
                    format!("mkindex -t {word} '{name}'\n")
                } else if args.contains(&"-l") || args.contains(&"--long") {
                    format!("{ty:>16}  11/08/2026 02:00 PM  {:>8} {name}\n", 2048)
                } else {
                    format!("{name}\n")
                }
            };
            Some(OWN.iter().chain(&ADDED).map(line).collect())
        }
    }

    /// Audit r2bsd-6: the indices added to a BFS volume (mail's, People's,
    /// the user's own `mkindex`) are on the restored one: without them a
    /// query on those attributes finds nothing.
    #[test]
    #[ignore = "r2bsd-6: Haiku BFS indices are not made again"]
    fn audit_r2bsd_6_bfs_indices_are_made_again() {
        // autorewritten
        let boot = df_says(&[("/boot", "0")]).with("df /boot", DF_BOOT);
        let (_t, sys) = haiku(&mbr(&[(1, ACTIVE, BFS, HAIKU)]), Indices(boot));
        let v = dumped(&sys);
        let b = built_onto(&Layout::from_json(v.clone()).unwrap(), "scsi_3_0_0");
        let steps: Vec<String> = [
            Stage::Partition,
            Stage::Assemble,
            Stage::Format,
            Stage::Mount,
            Stage::Restore,
            Stage::Boot,
        ]
        .iter()
        .flat_map(|&stage| b.stage(stage))
        .filter(|c| !c.is_note())
        .map(|c| format!("{} {}", c.argv.join(" "), c.stdin.as_deref().unwrap_or("")))
        .collect();
        // The fixture: the boot volume is made and mounted, with no problem.
        assert_eq!(b.problems, [""; 0]);
        assert!(
            steps.iter().any(|s| s.starts_with("mkfs -t bfs ")),
            "{steps:#?}"
        );
        let makes = |name: &str| {
            let mut steps = steps.iter();
            steps.any(|s| s.contains("mkindex") && s.contains(name))
        };
        let names = ADDED.iter().map(|&(_, _, name)| name);
        let lost: Vec<&str> = names.filter(|name| !makes(name)).collect();
        assert!(
            lost.is_empty(),
            "the source's indices {lost:?} are not made on the restored volume: in the dump: {}, warnings {:?}, notes {:?}, {steps:#?}",
            lost.iter().any(|name| v.compact().contains(name)),
            warnings(&v),
            b.notes
        );
    }
}
