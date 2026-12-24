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
use crate::load::target::{Mapping, System, not_in_place, number_in_place};
use crate::parttable::Table;

use crate::sys::Sys;
use std::borrow::Cow;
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
/// (`part_name`), a logical one's (`1_0`) too.  None for a path outside
/// /dev/disk, for /dev/disk itself, and for one with an empty, `.` or `..`
/// component.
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
    let p = entries.iter().find(|e| e.number == n && e.shown)?;
    let before = entries.iter().filter(|e| e.number < n && e.shown);
    if !p.logical {
        return Some(before.filter(|e| !e.logical).count().to_string());
    }
    // The extended partition E is in: the last to start before it.
    let extended = |e: &Entry| {
        entries
            .iter()
            .filter(|x| x.extended && !x.logical && x.start < e.start)
            .max_by_key(|x| x.start)
            .map(|x| x.number)
    };
    let of = extended(p)?;
    let i = before
        .filter(|e| e.logical && extended(e) == Some(of))
        .count();
    Some(format!("{}_{i}", leaf(entries, of)?))
}

/// T's entries, of disk `d`.
fn table_entries(d: &RawDisk, t: &Table) -> Vec<Entry> {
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
        Table::Mbr(m) => m
            .parts
            .iter()
            .map(|p| Entry {
                number: p.number,
                start: p.start,
                extended: p.is_extended(),
                logical: p.logical,
                shown: p.logical
                    || shown(
                        false,
                        p.start,
                        p.sectors,
                        matches!(p.boot_flag, 0 | 0x80),
                        end,
                    ),
            })
            .collect(),
    }
}

/// A dump's entries, of its disk `d`, each primary one SHOWN or not.
fn layout_entries(d: &Disk, shown: impl Fn(&Part) -> bool) -> Vec<Entry> {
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
    let leaf = leaf(&table_entries(d, t), n).unwrap_or_else(|| format!("part{n}"));
    format!("{}_{leaf}", d.name)
}

/// Partition `n`'s node (the table's number) on disk `d`, if it has one.
pub fn part_path(d: &RawDisk, n: u32, t: &Table) -> Option<String> {
    Some(format!(
        "{}/{}",
        dir_of(&d.name),
        leaf(&table_entries(d, t), n)?
    ))
}

/// The node of partition `n` of the dump's disk `d` on its target `t`: in a
/// table this run leaves as it is, the one it has there (`find_in_place`);
/// else by the table load writes: write-table refuses an entry Haiku would
/// skip, or writes it with a boot flag it takes.
pub fn target_path(d: &Disk, t: &str, n: u32) -> String {
    let part = d.parts.iter().find(|p| p.number == n);
    let node = match part.and_then(|p| p.in_place.as_ref()) {
        Some(there) => there.clone().ok(),
        None => leaf(&layout_entries(d, |_| true), n),
    };
    let node = node.unwrap_or_else(|| format!("part{n}"));
    format!("{}/{node}", dir_of(t))
}

/// Finds the partitions of the Haiku layout `l` on each target whose table
/// this run leaves as it is, mostly the source's own disk.  Haiku numbers
/// what is in that table now, a partition made since the dump too, so each
/// is the one load's scan has at its place, by start and size, and not the
/// one its number in the dump gives.
pub(crate) fn find_in_place(l: &mut Cow<'_, Layout>, system: &System, m: &Mapping) {
    if m.partition_runs || Family::of_layout(&l.v) != Some(Family::Haiku) {
        return;
    }
    for (src, tgt) in &m.pairs {
        let i = l.disks.iter().position(|d| d.name == *src);
        let (Some(i), Some(t)) = (i, system.disk(tgt)) else {
            continue;
        };
        // (Nothing on a blank one to take for another: a dry run of a stage
        // after the partition stage.)
        if t.blank() {
            continue;
        }
        for p in &mut l.to_mut().disks[i].parts {
            let there = |n| t.parts.iter().find(|x| x.partition_number == Some(n));
            p.in_place = Some(match number_in_place(p, t).and_then(there) {
                Some(x) => x
                    .name
                    .strip_prefix(&format!("{tgt}_"))
                    .filter(|n| !n.starts_with("part"))
                    .map(str::to_string)
                    .ok_or_else(|| "Haiku makes no partition of it".to_string()),
                None => Err(not_in_place(p, t)),
            });
        }
    }
}

/// What load calls the partitions of a disk of a Haiku dump (`names_of`).
enum Names {
    /// What the dump does.
    Kept,
    /// Haiku's names, one a partition, in place of an older bko-holt's.
    Haikus(Vec<String>),
    /// An older bko-holt's, and no telling which partition / is on (its
    /// device by the dump).
    Unclear(String),
}

/// What load calls the partitions of disk `d` of the Haiku dump `v`.  An
/// older bko-holt named them by the table's numbers less one, but the
/// volumes mounted, and so /, as df does, by Haiku's numbers (QA 28).  The
/// two differ on a disk with an entry Haiku doesn't count before a used one,
/// or with logical partitions: the partitions get Haiku's names there,
/// unless only by the dump's is / on a BFS volume of the size df gave.
fn names_of(v: &Value, d: &Disk) -> Names {
    let Some(table) = &d.table else {
        return Names::Kept;
    };
    let said =
        device_in(v, &d.name).map_or(&[][..], |x| x.arr_at(&["partition_table", "problems"]));
    let flag = |n: u32| {
        let odd = format!("entry {n} has boot flag ");
        !said
            .iter()
            .any(|p| p.as_str().is_some_and(|p| p.starts_with(&odd)))
    };
    let (gpt, end) = (table.kind == TableKind::Gpt, d.size_bytes / d.sector_size);
    let entries = layout_entries(d, |p| {
        shown(gpt, p.start_lba, p.sectors, flag(p.number), end)
    });
    let all = |leaf: &dyn Fn(u32) -> String| -> Vec<String> {
        let parts = d.parts.iter();
        parts
            .map(|p| format!("{}_{}", d.name, leaf(p.number)))
            .collect()
    };
    let older = all(&|n| n.saturating_sub(1).to_string());
    let haikus = all(&|n| leaf(&entries, n).unwrap_or_else(|| format!("part{n}")));
    if older == haikus || d.parts.iter().zip(&older).any(|(p, n)| p.name != *n) {
        return Names::Kept;
    }
    let mut fstab = v.arr_at(&["storage", "fstab"]).iter();
    let Some(root) = fstab
        .find(|e| e.get_str("file") == Some("/"))
        .and_then(|e| e.get_str("resolves_to"))
        .filter(|r| r.strip_prefix(&d.name).is_some_and(|l| l.starts_with('_')))
    else {
        return Names::Haikus(haikus);
    };
    let mut mounts = v.arr_at(&["storage", "mounts"]).iter();
    let size = mounts
        .find(|m| m.get_str("device") == Some(root))
        .and_then(|m| m.get_u64("size_bytes"));
    let fits = |names: &[String]| {
        d.parts.iter().zip(names).any(|(p, n)| {
            let c = &p.content;
            n == root
                && c.get_str("type") == Some("befs")
                && size
                    .zip(c.get_u64("size_bytes"))
                    .is_none_or(|(m, c)| m == c)
        })
    };
    if fits(&haikus) {
        Names::Haikus(haikus)
    } else if fits(&older) {
        Names::Kept
    } else {
        Names::Unclear(root.to_string())
    }
}

/// The mount points of the volumes the dump `v` has mounted from DEV.
fn mounted_from(v: &Value, dev: &str) -> Vec<String> {
    v.arr_at(&["storage", "mounts"])
        .iter()
        .filter(|m| m.get_str("device") == Some(dev))
        .filter_map(|m| m.get_str("target").map(str::to_string))
        .collect()
}

/// Gives the partitions of a Haiku dump by an older bko-holt Haiku's names
/// (`names_of`), in `v` and DISKS, and where each was mounted by those.  One
/// renamed keeps the dump's as `dump_name`, for `layout_notes`.
pub(crate) fn rename_parts(v: &mut Value, disks: &mut [Disk]) {
    if Family::of_layout(v) != Some(Family::Haiku) {
        return;
    }
    for d in disks {
        let Names::Haikus(names) = names_of(v, d) else {
            continue;
        };
        for (p, name) in d.parts.iter_mut().zip(names) {
            if p.name == name {
                continue;
            }
            let at = mounted_from(v, &name);
            let on = v
                .at_mut(&["storage", "disks"])
                .and_then(Value::as_array_mut)
                .into_iter()
                .flatten()
                .find(|x| x.get_str("name") == Some(&d.name))
                .and_then(|x| x.get_mut("partitions")?.as_array_mut())
                .into_iter()
                .flatten()
                .find(|x| x.get_u64_lenient("number") == Some(u64::from(p.number)));
            if let Some(x) = on {
                x.put("dump_name", p.name.as_str());
                x.put("name", name.as_str());
                x.put("mounted_at", at);
            }
            p.name = name;
        }
    }
}

/// What the plan says of a Haiku dump by an older bko-holt: the partitions
/// `rename_parts` gave Haiku's names, by disk, and an EFI system partition
/// that by the older name looked mounted, so that the dump has no image of
/// it.
pub fn layout_notes(l: &Layout) -> Vec<String> {
    let mut out = Vec::new();
    for d in l.arr(&["storage", "disks"]) {
        let renamed: Vec<(&str, &str, &Value)> = d
            .arr_at(&["partitions"])
            .iter()
            .filter_map(|p| Some((p.get_str("dump_name")?, p.get_str("name")?, p)))
            .collect();
        if renamed.is_empty() {
            continue;
        }
        let names: Vec<String> = renamed
            .iter()
            .map(|(old, new, _)| format!("{old} is {new}"))
            .collect();
        out.push(format!(
            "{}: an older bko-holt made this dump and numbered its partitions by the table's entries; load numbers them as Haiku does: {}",
            d.get_str("name").unwrap_or_default(),
            names.join(", ")
        ));
        for (old, new, p) in renamed {
            let took = mounted_from(&l.v, old);
            if crate::load::unbacked::is_esp(p)
                && p.get("esp_image").is_none()
                && !took.is_empty()
                && mounted_from(&l.v, new).is_empty()
            {
                out.push(format!(
                    "{new}: WARNING: this EFI system partition comes back EMPTY: the older bko-holt that made this dump took it for the one mounted at {}, so its files aren't in the dump; if the machine starts by UEFI, put its boot loader back there",
                    took.join(", ")
                ));
            }
        }
    }
    out
}

/// The plan's problems with a Haiku dump's partitions: an older bko-holt's
/// names, and no telling which partition is which (`names_of`); and / on a
/// logical partition: write-table writes none, and would stop with the disk
/// wiped.
pub fn layout_problems(l: &Layout) -> Vec<Problem> {
    if Family::of_layout(&l.v) != Some(Family::Haiku) {
        return Vec::new();
    }
    let root = l
        .arr(&["storage", "fstab"])
        .iter()
        .find(|e| e.get("file").and_then(Value::as_str) == Some("/"))
        .and_then(|e| e.get("resolves_to")?.as_str());
    let mut out = Vec::new();
    for d in &l.disks {
        if let Names::Unclear(dev) = names_of(&l.v, d) {
            out.push(
                Problem::new(
                    ProblemCode::LayoutInconsistent,
                    format!(
                        "{}: an older bko-holt made this dump and misnumbered its partitions, and which of them is {dev}, Haiku's own, can't be told: dump and back up again with this bko-holt",
                        d.name
                    ),
                )
                .with("dev", dev),
            );
        } else if let Some(p) = d.parts.iter().find(|p| p.logical && root == Some(&p.name)) {
            out.push(
                Problem::new(
                    ProblemCode::Unsupported,
                    format!(
                        "{}: Haiku is on a logical partition ({}), and load can't make an extended one on Haiku, so the restore would stop there with the disk wiped: move Haiku to a primary partition, then dump and back up again",
                        d.name, p.name
                    ),
                )
                .with("disk", &d.name),
            );
        }
    }
    out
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
    let mut all: Vec<(RawDisk, Option<Table>, Vec<Value>)> = Vec::new();
    for d in disks(sys) {
        let Ok(src) = FileSource::open_sized(&sys.p(&d.path), d.size) else {
            sys.warn(format!("{}: can't read the disk", d.path));
            continue;
        };
        let (t, found) = read_disk(&src, &d, &|n, t| part_name(&d, n, t));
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

    /// On a disk whose table this run leaves as it is, its own say, the
    /// entries Haiku skips take no number, as they would in load's table: the
    /// volumes are made and mounted on the nodes df has there.  A volume on
    /// one of those has no node, and is refused; an ESP the dump kept the
    /// bytes of stays.
    #[test]
    fn a_table_that_stays_is_numbered_as_it_is() {
        use crate::load::{Stage, commands};
        for c in numbered() {
            let what = c.what;
            let (_t, sys) = haiku_on(&c.img, c.mounts);
            let l = Layout::from_json(dumped(&sys)).unwrap();
            let here = crate::other::load::scan(&sys, Family::Haiku, &load_opts(), &[]);
            let m = Mapping {
                pairs: vec![("scsi_2_0_0".into(), "scsi_2_0_0".into())],
                ..Mapping::default()
            };
            let mut l = Cow::Owned(l);
            find_in_place(&mut l, &here, &m);
            let b = commands::build(&l, &load_opts(), &m);
            let on = |stage: Stage, cmd: &str| -> Vec<String> {
                let steps = b.stage(stage).iter().map(|s| &s.argv);
                steps
                    .filter(|a| a.starts_with(&[cmd, "-t", "bfs"].map(String::from)))
                    .filter_map(|a| {
                        a.iter()
                            .find(|w| w.starts_with("/dev/") || w.starts_with('<'))
                    })
                    .cloned()
                    .collect()
            };
            let bfs = l.disks[0]
                .parts
                .iter()
                .filter(|p| p.content.get_str("type") == Some("befs"));
            let (mut nodes, mut none) = (Vec::new(), Vec::new());
            for p in bfs {
                match p.name.strip_prefix("scsi_2_0_0_").unwrap() {
                    n if n.starts_with("part") => none.push(p.name.clone()),
                    n => nodes.push(format!("/dev/disk/scsi/2/0/0/{n}")),
                }
            }
            if let Some(n) = none.first() {
                let refused = format!("{n}: Haiku makes no partition of it on /dev/scsi_2_0_0, ");
                assert!(
                    b.problems.len() == 1 && b.problems[0].starts_with(&refused),
                    "{what}: {:?}, and made on {:?}",
                    b.problems,
                    on(Stage::Format, "mkfs")
                );
                continue;
            }
            assert_eq!(b.problems, [""; 0], "{what}");
            assert_eq!(on(Stage::Format, "mkfs"), nodes, "{what}");
            let boot = c.mounts.iter().find(|m| m.0 == "/boot").unwrap().1;
            assert_eq!(
                on(Stage::Mount, "mount"),
                [format!("/dev/disk/scsi/2/0/0/{boot}")],
                "{what}"
            );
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
        t.file(&std::env::current_exe().unwrap().to_string_lossy(), "");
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

    /// Haiku numbers a partition made since the dump, in an entry that was
    /// empty, too, and so those after it anew (QA 28).  On a table that stays
    /// each volume is made and mounted on the partition at its place there,
    /// whatever its number, and never on the new one.
    #[test]
    fn a_partition_made_since_the_dump_is_left_alone() {
        const HAIKU: u32 = 2048;
        let mut wrong = Vec::new();
        for (what, was, now, boot, made) in [
            (
                "GPT, between Haiku and Data",
                gpt(&[2048, 0, 4096]),
                gpt(&[2048, 6152, 4096]),
                ["0", "0"],
                "mkfs 0, mkfs 2",
            ),
            (
                "GPT, before Haiku",
                gpt(&[0, 2048]),
                gpt(&[4096, 2048]),
                ["0", "1"],
                "mkfs 1",
            ),
            (
                "GPT, before Haiku, nothing in it yet",
                gpt(&[0, 2048]),
                gpt(&[24576, 2048]),
                ["0", "1"],
                "mkfs 1",
            ),
            (
                "MBR, before Haiku",
                mbr(&[(1, 0x80, 0xeb, HAIKU)]),
                mbr(&[(0, 0, 0xeb, 4096), (1, 0x80, 0xeb, HAIKU)]),
                ["0", "1"],
                "mkfs 1",
            ),
            (
                "MBR, before Haiku and logical ones",
                mbr(&[(1, 0x80, 0xeb, HAIKU), (2, 0, 5, 6144)]),
                mbr(&[(0, 0, 0xeb, 4096), (1, 0x80, 0xeb, HAIKU), (2, 0, 5, 6144)]),
                ["0", "1"],
                "mkfs 1, mkfs 2_0, mkfs 2_1",
            ),
        ] {
            let there = dump_of(&now, boot[1]);
            let new = dump_of(&was, boot[0]);
            for (dump, v) in [("this", &new), ("an older", &older(&new))] {
                let root = format!("mount {}", boot[1]);
                for (args, code, on) in [
                    ("--only mount", 0, root.as_str()),
                    ("--only format --erase sdq", 0, made),
                    // (As far as boot: a dry run has restored nothing.)
                    ("--through boot", 1, &root),
                    ("--only status", 0, "format done"),
                ] {
                    let got = in_place(v, &now, &there, args);
                    if (got.0, got.1.as_str()) != (code, on) {
                        wrong.push(format!("{what}, {dump} bko-holt's dump, {args}: {got:?}"));
                    }
                }
            }
        }
        assert!(wrong.is_empty(), "{wrong:#?}");
    }

    /// Where the table that stays has no partition at the place of one of the
    /// dump's, by its start and size, no other stands in for it: a step that
    /// needs it is refused with nothing written.  Its number in the table
    /// says nothing.  The refusal says where the dump has it, what is there
    /// now, and that --erase loses that.
    #[test]
    fn a_partition_that_isnt_at_its_place_is_refused() {
        let two = mbr(&[(0, 0x80, 0xeb, 2048), (1, 0, 0xeb, 4096)]);
        let as_big = mbr(&[(0, 0x80, 0xeb, 2048), (1, 0, 0xef, 4096)]);
        let grown = mbr(&[(0, 0x80, 0xef, 2048), (1, 0, 0xeb, 6152)]);
        let was = gpt(&[2048, 4096]);
        // (With a volume where the extended partition begins.)
        let mut three = mbr(&[(0, 0x80, 0xeb, 2048), (2, 0, 0xeb, 6144)]);
        three.copy_within(4096 * 512..5120 * 512, 6144 * 512);
        let extended = mbr(&[(0, 0x80, 0xeb, 2048), (2, 0, 5, 6144)]);
        const NONE: &str = "no partition is";
        for (what, was, now, boot, mount, gone) in [
            (
                "the two change entries",
                &was,
                gpt(&[4096, 2048]),
                "1",
                "mount 1",
                None,
            ),
            (
                "Data is elsewhere",
                &was,
                gpt(&[2048, 6152]),
                "0",
                "mount 0",
                Some(("1", "4096-6143", NONE)),
            ),
            (
                "Data has another size",
                &two,
                as_big,
                "0",
                "mount 0",
                Some(("1", "4096-6143", "sdq_1 (sectors 4096-8191) is")),
            ),
            (
                "Haiku has another size",
                &two,
                grown,
                "0",
                "",
                Some(("0", "2048-4095", "sdq_0 (sectors 2048-6143) is")),
            ),
            (
                "Haiku is elsewhere",
                &was,
                gpt(&[6152, 4096]),
                "0",
                "",
                Some(("0", "2048-4095", NONE)),
            ),
            (
                "two are where Haiku was",
                &was,
                gpt(&[1024, 3072]),
                "0",
                "",
                Some((
                    "0",
                    "2048-4095",
                    "sdq_0 (sectors 1024-3071), sdq_1 (sectors 3072-5119) are",
                )),
            ),
            (
                "an extended partition is where the third was",
                &three,
                extended,
                "0",
                "mount 0",
                Some(("1", "6144-8191", "sdq_1_0 (sectors 6152-8199) is")),
            ),
        ] {
            let there = dump_of(&now, boot);
            let new = dump_of(was, "0");
            for v in [&new, &older(&new)] {
                let (code, on, err) = in_place(v, &now, &there, "--only mount");
                let want = if mount.is_empty() { 4 } else { 0 };
                assert_eq!((code, on.as_str()), (want, mount), "{what}: {err}");
                let mounts = (code, err);
                let (code, on, err) = in_place(v, &now, &there, "--only format --erase sdq");
                let Some((gone, at, is)) = gone else {
                    assert_eq!((code, on.as_str()), (0, "mkfs 1, mkfs 0"), "{what}: {err}");
                    continue;
                };
                assert_eq!((code, on.as_str()), (4, ""), "{what}: {err}");
                for (code, err) in [mounts, (code, err)] {
                    let why = format!(
                        "scsi_2_0_0_{gone}: the dump has it at sectors {at}, and {is} there now on /dev/sdq, "
                    );
                    let way = "with --erase /dev/sdq would make it anew, and lose what is on that disk now";
                    assert_eq!(
                        err.contains(&why) && err.contains(way),
                        code == 4,
                        "{what}: {err}"
                    );
                }
            }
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

    /// A volume on an entry Haiku makes no partition of stops only a step of
    /// this run that needs it, not the stages after the format: with one past
    /// the disk's end those go on, as before QA 28.  Its table can't be
    /// written to this disk either, so the refusal doesn't say --erase.
    #[test]
    fn a_volume_haiku_doesnt_show_stops_only_the_steps_on_it() {
        let mut cut = gpt(&[2048, 31744]);
        cut.copy_within(4096 * 512..5120 * 512, 31744 * 512);
        for (what, img, way) in [
            ("GPT, past the disk's end", cut, "use a disk of at least "),
            (
                "MBR, boot flag 0x81",
                mbr(&[(0, 0x80, 0xeb, 2048), (1, 0x81, 0xeb, 4096)]),
                "--erase /dev/sdq",
            ),
        ] {
            let new = dump_of(&img, "0");
            for v in [&new, &older(&new)] {
                for (args, code, on) in [
                    ("--only mount", 0, "mount 0"),
                    ("--only restore", 0, ""),
                    // (A dry run has restored nothing.)
                    ("--only boot", 1, ""),
                ] {
                    let got = in_place(v, &img, &new, args);
                    assert_eq!(
                        (got.0, got.1.as_str()),
                        (code, on),
                        "{what} {args}: {}",
                        got.2
                    );
                }
                for args in ["--only format --erase sdq", "--through boot"] {
                    let (code, on, err) = in_place(v, &img, &new, args);
                    assert_eq!((code, on.as_str()), (4, ""), "{what} {args}: {err}");
                    let why = "scsi_2_0_0_part2: Haiku makes no partition of it on /dev/sdq, ";
                    let said = err.lines().find(|l| l.contains(why)).unwrap_or(&err);
                    assert!(
                        said.contains(why) && said.contains(way),
                        "{what} {args}: {err}"
                    );
                    assert_eq!(
                        said.contains("--erase"),
                        way.contains("--erase"),
                        "{what}: {said}"
                    );
                }
            }
        }
    }

    /// V, a dump by this bko-holt, as an older one made it: each partition by
    /// the table's number less one, and mounted where df has that name, so an
    /// ESP there not kept.
    fn older(v: &Value) -> Value {
        let mut v = v.clone();
        let mounts = v.arr_at(&["storage", "mounts"]).to_vec();
        for p in v
            .at_mut(&["storage", "disks", "0", "partitions"])
            .and_then(Value::as_array_mut)
            .unwrap()
        {
            let name = format!("scsi_2_0_0_{}", p.get_u64("number").unwrap() - 1);
            let at: Vec<String> = mounts
                .iter()
                .filter(|m| m.get_str("device") == Some(&name))
                .map(|m| m.get_str("target").unwrap().to_string())
                .collect();
            if !at.is_empty() {
                unimaged(p);
            }
            p.put("mounted_at", at);
            p.put("name", name);
        }
        v
    }

    /// The partition P, no image of it in the dump.
    fn unimaged(p: &mut Value) {
        if let Value::Obj(kv) = p {
            kv.retain(|(k, _)| !k.starts_with("esp_image"));
        }
    }

    /// The names of V's partitions, and where each was mounted, as load has
    /// them.
    fn named(v: &Value) -> Vec<(String, Value)> {
        let l = Layout::from_json(v.clone()).unwrap();
        let at = |n: &str| l.device(n)?.get("mounted_at").cloned();
        let parts = l.disks[0].parts.iter();
        parts
            .map(|p| (p.name.clone(), at(&p.name).unwrap_or(Value::Null)))
            .collect()
    }

    /// An older bko-holt named a dump's partitions by the table's entries
    /// (QA 28), and its mounts by df, Haiku's numbers: load renames the
    /// partitions, says so, and goes on as with this bko-holt's dump of the
    /// same disk.  An ESP such a name took for mounted isn't in the dump:
    /// that is said too.
    #[test]
    fn an_older_dumps_partitions_get_haikus_names() {
        use crate::load::{commands, target::Mapping};
        for c in numbered() {
            let what = c.what;
            let (_t, sys) = haiku_on(&c.img, c.mounts);
            let mut now = dumped(&sys);
            let was = older(&now);
            let esp = |v: &Value| {
                v.arr_at(&["storage", "disks", "0", "partitions"])
                    .iter()
                    .position(|p| p.get("esp_image").is_some())
            };
            // The ESP this bko-holt keeps, and the older one didn't.
            let lost = esp(&now).filter(|_| esp(&was).is_none());
            assert_eq!(
                lost.is_some(),
                what.contains("an ESP before Haiku"),
                "{what}"
            );
            if let Some(i) = lost {
                let i = i.to_string();
                unimaged(
                    now.at_mut(&["storage", "disks", "0", "partitions", &i])
                        .unwrap(),
                );
            }
            assert_eq!(named(&was), named(&now), "{what}");
            let steps = |v: &Value| {
                let m = Mapping {
                    pairs: vec![("scsi_2_0_0".into(), "scsi_3_0_0".into())],
                    ..Mapping::default()
                };
                let b = commands::build(&Layout::from_json(v.clone()).unwrap(), &load_opts(), &m);
                (format!("{:?}", b.stages), b.problems)
            };
            assert_eq!(steps(&was), steps(&now), "{what}");
            // What it says: the names that changed, and the ESP.
            let said = |v: &Value| -> Vec<String> {
                let notes = mapped(v).notes;
                let of = notes.iter().map(|n| n.to_string());
                of.filter(|n| n.contains("older bko-holt")).collect()
            };
            assert_eq!(said(&now), Vec::<String>::new(), "{what}");
            let names = c
                .nodes
                .iter()
                .zip(was.arr_at(&["storage", "disks", "0", "partitions"]));
            let changed: Vec<String> = names
                .map(|(node, p)| (p.get_str("name").unwrap(), format!("scsi_2_0_0_{node}")))
                .filter(|(old, new)| old != new)
                .map(|(old, new)| format!("{old} is {new}"))
                .collect();
            let got = said(&was);
            let some = usize::from(!changed.is_empty());
            assert_eq!(
                got.len(),
                some + usize::from(lost.is_some()),
                "{what}: {got:?}"
            );
            if some > 0 {
                assert!(
                    got[0].ends_with(&format!(": {}", changed.join(", "))),
                    "{what}: {got:?}"
                );
            }
            if let Some(i) = lost {
                let esp = format!("scsi_2_0_0_{}: WARNING: ", c.nodes[i]);
                assert!(
                    got[1].starts_with(&esp) && got[1].contains("/boot"),
                    "{what}: {got:?}"
                );
            }
            // --leave-out-disk and the like read the layout again.
            let l = Layout::from_json(was.clone()).unwrap();
            assert_eq!(named(&l.v), named(&now), "{what}");
            assert_eq!(said(&l.v), got, "{what}");
            for v in [&was, &now] {
                let refused = layout_refusals(v, ProblemCode::LayoutInconsistent, "dev");
                assert_eq!(refused, Vec::<String>::new(), "{what}");
            }
        }
    }

    /// An older dump's partitions get Haiku's names unless only by the dump's
    /// own is / on a volume of the size df gave (a table changed since Haiku
    /// was started): then it loads as before.  By neither, load can't tell
    /// which partition is which, and refuses.
    #[test]
    fn an_older_dumps_boot_volume_says_which_names_are_right() {
        let disk = mbr(&[(1, 0, 0xeb, 4096), (2, 0x80, 0xeb, 2048)]);
        let (_t, sys) = haiku_on(&disk, &[("/boot", "1"), ("/Data", "0")]);
        let was = older(&dumped(&sys));
        // Haiku on DEV, a volume of KIB; entry 2's has 1024, entry 3's 512.
        let with = |dev: &str, kib: u64| {
            let mut v = was.clone();
            let st = v.get_mut("storage").unwrap();
            st.at_mut(&["disks", "0", "partitions", "1", "content"])
                .unwrap()
                .put("size_bytes", 512u64 << 10);
            let m = st.at_mut(&["mounts", "0"]).unwrap();
            m.put("device", dev);
            m.put("size_bytes", kib << 10);
            st.at_mut(&["fstab", "0"]).unwrap().put("resolves_to", dev);
            v
        };
        let names = |v: &Value| named(v).into_iter().map(|n| n.0).collect::<Vec<_>>();
        let refused = |v: &Value| layout_refusals(v, ProblemCode::LayoutInconsistent, "dev");
        let (haikus, dumps) = (
            ["scsi_2_0_0_0", "scsi_2_0_0_1"],
            ["scsi_2_0_0_1", "scsi_2_0_0_2"],
        );
        for (dev, kib, want) in [
            ("scsi_2_0_0_1", 512, haikus),
            // On another disk.
            ("scsi_3_0_0_1", 256, haikus),
            // The size of the volume the dump has by that name, not of the
            // one Haiku has by it; and a name only the dump has.
            ("scsi_2_0_0_1", 1024, dumps),
            ("scsi_2_0_0_2", 512, dumps),
        ] {
            let v = with(dev, kib);
            assert_eq!(names(&v), want, "{dev} {kib}");
            assert_eq!(refused(&v), Vec::<String>::new(), "{dev} {kib}");
        }
        for (dev, kib) in [("scsi_2_0_0_5", 512), ("scsi_2_0_0_1", 256)] {
            let v = with(dev, kib);
            assert_eq!(names(&v), dumps, "{dev} {kib}");
            let got = refused(&v);
            assert_eq!(got.len(), 1, "{dev} {kib}: {got:?}");
            assert!(
                got[0].starts_with(&format!("{dev}: scsi_2_0_0: ")),
                "{got:?}"
            );
        }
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
    /// the dump warns.  A disk it fits on takes it, and one with the table on
    /// it already keeps that, Haiku's partition the first there.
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
            for v in [&now, &older(&now)] {
                let got = refused(&planned_onto(v, 16, &[], None));
                assert!(
                    got.len() == 1
                        && got[0]
                            .starts_with(&format!("scsi_2_0_0: scsi_2_0_0 -> /dev/sdq: {why}"))
                        && got[0].contains(&way),
                    "{what}: {got:?}"
                );
                for (mib, img, there, node) in [
                    (21, &[][..], None, u8::from(part == "part1")),
                    (16, &img, Some(&now), 0),
                ] {
                    let p = planned_onto(v, mib, img, there);
                    assert_eq!(refused(&p), [""; 0], "{what}, {mib} MiB");
                    let root = format!("mount -t bfs /dev/disk/sdq/{node} ");
                    let mut steps = p.built.stage(crate::load::Stage::Mount).iter();
                    assert!(
                        steps.any(|c| c.shell().starts_with(&root)),
                        "{what}, {mib} MiB: no {root}"
                    );
                }
            }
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
