//! `DragonFly`'s report: disks from kern.disks and diskinfo, the MBR, each
//! `DragonFly` slice's disklabel64 (disklabel64 -r's text, kept for load's
//! disklabel64 -R), UFS (/boot) with dumpfs -m's newfs, HAMMER2 with its
//! PFS names, and the boot code.

use super::{Family, Found, RawDisk, found_json, open, read_disk};
use crate::bytes::OffsetSource;
use crate::json::{Obj, Value};
use crate::load::codes::{Problem, ProblemCode};
use crate::load::layout::Layout;
use crate::mounts;
use crate::probe::{self, Content};
use crate::sys::Sys;

/// `DragonFly`'s diskinfo: "/dev/vbd0  blksize=512  offset=0x0  size=0x400000000 ...":
/// (sector size, bytes).
pub fn parse_diskinfo(text: &str) -> Option<(u64, u64)> {
    let mut bs = None;
    let mut size = None;
    for w in text.split_whitespace() {
        if let Some(v) = w.strip_prefix("blksize=") {
            bs = v.parse().ok();
        } else if let Some(v) = w.strip_prefix("size=0x") {
            size = u64::from_str_radix(v, 16).ok();
        }
    }
    Some((bs?, size?))
}

/// A disklabel64 partition: letter, KiB offset from the data base, KiB
/// size, fstype.
#[derive(Debug, Clone, PartialEq)]
pub struct L64Part {
    pub letter: char,
    pub size_kib: u64,
    pub offset_kib: u64,
    pub fstype: String,
}

/// disklabel64 -r's text: the partitions' data base (bytes from the slice's
/// start) and the partitions (sizes and offsets in its display blocks of
/// 1 KiB).
pub fn parse_disklabel64(text: &str) -> (u64, Vec<L64Part>) {
    let mut base = 0;
    let mut block = 1024;
    let mut parts = Vec::new();
    for line in text.lines() {
        let t = line.trim();
        if let Some(v) = t.strip_prefix("partitions data base:") {
            base = v
                .split_whitespace()
                .next()
                .and_then(|h| u64::from_str_radix(h.trim_start_matches("0x"), 16).ok())
                .unwrap_or(0);
        } else if let Some(v) = t.strip_prefix("display block size:") {
            block = v
                .split_whitespace()
                .next()
                .and_then(|n| n.parse().ok())
                .unwrap_or(1024);
        } else if let Some((l, rest)) = t.split_once(':') {
            let mut c = l.chars();
            let (Some(letter), None) = (c.next(), c.next()) else {
                continue;
            };
            let f: Vec<&str> = rest.split_whitespace().collect();
            if !letter.is_ascii_lowercase() || f.len() < 3 {
                continue;
            }
            let (Ok(size), Ok(offset)) = (f[0].parse::<u64>(), f[1].parse::<u64>()) else {
                continue;
            };
            // The label is the disk's: a size or offset past 64 bits is no partition.
            let (Some(size_kib), Some(offset_kib)) = (
                size.checked_mul(block).map(|b| b / 1024),
                offset.checked_mul(block).map(|b| b / 1024),
            ) else {
                continue;
            };
            parts.push(L64Part {
                letter,
                size_kib,
                offset_kib,
                fstype: f[2].to_string(),
            });
        }
    }
    (base, parts)
}

/// Every whole disk, in kern.disks' order: but CD drives, vnode and memory
/// disks, and any diskinfo can't size.  Shared by dump and load's scan.
pub fn disks(sys: &Sys) -> Vec<RawDisk> {
    super::sysctl_disks(sys, "kern.disks")
        .split_whitespace()
        .filter(|n| {
            !["cd", "acd", "vn", "md"]
                .iter()
                .any(|p| n.starts_with(p) && n[p.len()..].chars().all(|c| c.is_ascii_digit()))
        })
        .filter_map(|n| {
            let args = [&*format!("/dev/{n}")];
            let (sector, size) = parse_diskinfo(&super::diskinfo(sys, &args, n)?)?;
            Some(RawDisk {
                name: n.to_string(),
                path: format!("/dev/{n}"),
                size,
                sector,
                model: None,
                serial: None,
            })
        })
        .collect()
}

/// The partition a spec names: /dev/vbd0s1a, vbd0s1d@ROOT (a HAMMER2 PFS).
fn resolve(spec: &str, names: &[String]) -> Option<String> {
    let s = spec.strip_prefix("/dev/").unwrap_or(spec);
    let s = s.split('@').next()?;
    names.iter().any(|n| n == s).then(|| s.to_string())
}

/// The drivers of `DragonFly`'s disks, by the names in kern.disks.
pub(crate) const DISK_DRIVERS: [&str; 13] = [
    "ad", "da", "nvme", "vbd", "vkd", "mmcsd", "aacd", "amrd", "idad", "ipsd", "mfid", "mlxd",
    "twed",
];

/// The directories of /dev with more names for its disks' partitions.
const MORE_NAMES: [&str; 6] = [
    "serno/",
    "part-by-uuid/",
    "part-by-label/",
    "slice-by-uuid/",
    "slice-by-label/",
    "mapper/",
];

/// The filesystem mounted at `at` (of TYPE), or the swap (no `at`), on NAME,
/// which is on a disk of the system but on no partition of the dump.
#[derive(Debug, PartialEq)]
struct Lost {
    name: String,
    at: Option<(String, String)>,
    /// It was mounted: the backup has its files.  Else only fstab says so.
    mounted: bool,
}

impl Lost {
    /// "/boot (ufs) is mounted from it" (IS: "is" or "was").
    fn how(&self, is: &str) -> String {
        match &self.at {
            Some((at, ty)) if self.mounted => format!("{at} ({ty}) {is} mounted from it"),
            Some((at, ty)) => format!("fstab mounts {at} ({ty}) from it"),
            None => "the system swaps on it".into(),
        }
    }
}

/// What the dump's STORAGE has mounted or in fstab on no partition of its
/// disks: a label or a table this bko-holt, or the older one that made the
/// dump, doesn't read.  Not a CD, an image file's device, a `noauto` line or
/// one for a disk that isn't attached.
fn lost(storage: &Value) -> Vec<Lost> {
    let list = |k: &str| {
        storage
            .get(k)
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
    };
    let on_disk = |n: &str| {
        let unit = n.find(|c: char| c.is_ascii_digit()).unwrap_or(n.len());
        DISK_DRIVERS.contains(&&n[..unit])
    };
    // vbd0s1a is on vbd0.
    let here = |n: &str| {
        list("disks").filter_map(|d| d.get_str("name")).any(|d| {
            n.strip_prefix(d)
                .is_some_and(|r| !r.starts_with(|c: char| c.is_ascii_digit()))
        })
    };
    let mut out: Vec<Lost> = Vec::new();
    for (key, device, spec) in [
        ("mounts", "device", "source"),
        ("swaps", "device", "file"),
        ("fstab", "resolves_to", "spec"),
    ] {
        for e in list(key).filter(|e| e.get_str(device).is_none()) {
            let Some(n) = e.get_str(spec) else { continue };
            let n = n.strip_prefix("/dev/").unwrap_or(n);
            let n = n.split('@').next().unwrap_or(n);
            let ty = e
                .get_str("fstype")
                .or_else(|| e.get_str("type"))
                .unwrap_or("swap");
            let fstab = key == "fstab";
            let noauto = || {
                e.get_str("options")
                    .is_some_and(|o| o.split(',').any(|o| o == "noauto"))
            };
            let local = if fstab {
                here(n) && !noauto()
            } else {
                here(n) || on_disk(n) || MORE_NAMES.iter().any(|d| n.starts_with(d))
            };
            if !local
                || matches!(ty, "cd9660" | "udf")
                || (ty != "swap" && !crate::load::unrecognised::needs_fs(ty))
                || out.iter().any(|l| l.name == n)
            {
                continue;
            }
            let at = e.get_str("target").or_else(|| e.get_str("file"));
            out.push(Lost {
                name: n.to_string(),
                at: at
                    .filter(|_| ty != "swap")
                    .map(|at| (at.to_string(), ty.to_string())),
                mounted: key == "mounts",
            });
        }
    }
    out
}

/// The mounted ones of `lost` of dump or layout V, a `DragonFly` system's.
fn lost_mounts(v: &Value) -> Vec<Lost> {
    let mut out = match v.get("storage") {
        Some(st) if Family::of_layout(v) == Some(Family::DragonFly) => lost(st),
        _ => Vec::new(),
    };
    out.retain(|l| l.mounted);
    out
}

/// `dump`'s warnings of what is on no partition of the report V and load
/// refuses V for (`layout_problems`).
pub(crate) fn dump_warnings(v: &Value) -> Vec<String> {
    lost_mounts(v)
        .iter()
        .map(|l| {
            format!(
                "{}: {}, but bko-holt found no such partition: bko-holt load refuses this layout; unmount it, or move its files to a partition bko-holt finds, then dump and back up again",
                l.name,
                l.how("is")
            )
        })
        .collect()
}

/// The plan's problems with a `DragonFly` dump: a filesystem that was mounted
/// from no partition of the dump.  Its files are in the backup, and would go
/// into the filesystem above.
pub fn layout_problems(l: &Layout) -> Vec<Problem> {
    // DECISION(dfly-lost-mount): a filesystem mounted from no partition of the dump is refused,
    // one that only fstab names is not, nor swap: no file of the backup is on those.
    // Alternative: refuse those too. Default, not asked.
    lost_mounts(&l.v)
        .iter()
        .map(|l| {
            Problem::new(
                ProblemCode::LayoutInconsistent,
                format!(
                    "{}: {}, but the dump has no such partition, so it wouldn't be made again: an older bko-holt made this dump, or one that can't read that partition: dump and back up again with this bko-holt; if the machine is gone, the files are still in the backup and can be restored by hand",
                    l.name,
                    l.how("was")
                ),
            )
            .with("dev", &l.name)
        })
        .collect()
}

pub fn report(
    sys: &Sys,
    fam: Family,
    os: Option<&crate::osrel::OsRelease>,
    generated: &str,
) -> Value {
    let hostname = sys.run("hostname", &[]).map(|s| s.trim().to_string());
    let mut raw = disks(sys);
    raw.sort_by(|a, b| crate::sys::natural_cmp(&a.name, &b.name));
    let mount_list = mounts::parse_fstab(&super::listed(sys, "mount", &["-p"], super::NO_MOUNTS));
    #[derive(Debug)]
    struct Seen {
        d: RawDisk,
        found: Vec<Found>,
        labels: Vec<(u32, String, u64, Vec<L64Part>)>,
        lcontents: Vec<(String, u64, u64, L64Part, u32, Vec<Content>)>,
        table: Option<crate::parttable::Table>,
    }
    let mut seen: Vec<Seen> = Vec::new();
    for d in raw {
        let Some(src) = open(sys, &d) else {
            sys.warn(format!("{}: can't read the disk", d.path));
            continue;
        };
        let n = d.name.as_str();
        let (table, found) = read_disk(&src, &d, &|k, _| format!("{n}s{k}"));
        let mut labels = Vec::new();
        let mut lcontents = Vec::new();
        for f in &found {
            let is_dfly = f.field("type") == Some("0x6c");
            if !is_dfly {
                continue;
            }
            let Some(text) = sys.run("disklabel64", &["-r", &f.name]) else {
                continue;
            };
            let (base, parts) = parse_disklabel64(&text);
            for p in &parts {
                let (Some(start), Some(len)) = (
                    p.offset_kib
                        .checked_mul(1024)
                        .and_then(|o| o.checked_add(base))
                        .and_then(|o| o.checked_add(f.start)),
                    p.size_kib.checked_mul(1024),
                ) else {
                    sys.warn(format!(
                        "{}{}: disklabel64's offset or size doesn't fit in 64 bits",
                        f.name, p.letter
                    ));
                    continue;
                };
                let c = probe::probe_all(&OffsetSource {
                    inner: &src,
                    start,
                    len,
                });
                lcontents.push((
                    format!("{}{}", f.name, p.letter),
                    start,
                    len,
                    p.clone(),
                    f.number,
                    c,
                ));
            }
            labels.push((f.number, text, base, parts));
        }
        sys.warn_unread(&d.path, &src);
        seen.push(Seen {
            d,
            found,
            labels,
            lcontents,
            table,
        });
    }
    let all_names: Vec<String> = seen
        .iter()
        .flat_map(|s| {
            std::iter::once(s.d.name.clone())
                .chain(s.found.iter().map(|f| f.name.clone()))
                .chain(s.lcontents.iter().map(|l| l.0.clone()))
        })
        .collect();
    let mounted_at = |name: &str| -> Vec<String> {
        let mut t: Vec<String> = mount_list
            .iter()
            .filter(|m| resolve(&m.spec, &all_names).as_deref() == Some(name))
            .map(|m| m.file.clone())
            .collect();
        t.sort();
        t
    };
    let mut disks_json = Vec::new();
    for s in &seen {
        let parts: Vec<Value> = s
            .found
            .iter()
            .map(|f| found_json(f, mounted_at(&f.name), Obj::new()))
            .collect();
        let lparts: Vec<Value> = s
            .lcontents
            .iter()
            .map(|(name, start, len, p, slice, c)| {
                let mut o = Obj::new()
                    .set("name", name.as_str())
                    .set("letter", p.letter.to_string())
                    .set("slice", *slice)
                    .set("start_bytes", *start)
                    .set("size_bytes", *len)
                    .set("fstype", p.fstype.as_str())
                    .set("content", probe::content_json(c));
                if c.first().is_some_and(|c| c.kind == "ufs") {
                    let dev = format!("/dev/{name}");
                    if let Some(t) = sys.run("dumpfs", &["-m", &dev]) {
                        o.put("newfs", super::freebsd::newfs_of(&t, &dev));
                    }
                }
                if c.first().is_some_and(|c| c.kind == "hammer2") {
                    // Its PFSs, from where it's mounted.
                    if let Some(mp) = mounted_at(name).first() {
                        let pfs: Vec<String> = sys
                            .run("hammer2", &["pfs-list", mp])
                            .unwrap_or_default()
                            .lines()
                            .skip(1)
                            .filter_map(|l| l.split_whitespace().nth(2).map(str::to_string))
                            .collect();
                        o.put("pfs", pfs);
                    }
                }
                o.put("mounted_at", mounted_at(name));
                o.build()
            })
            .collect();
        let mut o = super::disk_obj(&s.d, "disk", Obj::new())
            .set("partition_table", super::table_json(s.table.as_ref(), &s.d))
            .set("partitions", parts)
            .set("label_partitions", lparts)
            .set(
                "disklabels64",
                s.labels
                    .iter()
                    .map(|(n, t, _, _)| Obj::new().set("slice", *n).set("text", t.as_str()).build())
                    .collect::<Vec<_>>(),
            );
        if let Some(t) = &s.table {
            o.put("boot_code", super::boot_code_json(t));
        }
        o.put("mounted_at", mounted_at(&s.d.name));
        disks_json.push(o.build());
    }
    let mut mounts_json: Vec<Value> = mount_list
        .iter()
        .map(|m| {
            Obj::new()
                .set("target", m.file.as_str())
                .set("source", m.spec.as_str())
                .set("fstype", m.vfstype.as_str())
                .set("options", m.options.as_str())
                .set("device", resolve(&m.spec, &all_names))
                .build()
        })
        .collect();
    // Each mount's size and space used (RT10m).
    super::add_usage(&mut mounts_json, |t| sys.df_usage(t));
    let fstab = match sys.read_or_warn("/etc/fstab", mounts::FSTAB_SAYS) {
        Some(t) => Value::Arr(
            mounts::parse_fstab(&t)
                .iter()
                .map(|e| e.to_json(resolve(&e.spec, &all_names).as_deref()))
                .collect(),
        ),
        None => Value::Null,
    };
    let swaps: Vec<Value> = super::swapctl_list(&super::swaps_listed(fam, sys))
        .into_iter()
        .map(|(file, size)| {
            Obj::new()
                .set("file", file)
                .set("size_bytes", size)
                .set("device", resolve(file, &all_names))
                .build()
        })
        .collect();
    let storage = Obj::new()
        .set("disks", disks_json)
        .set("mounts", mounts_json)
        .set("swaps", swaps)
        .set("fstab", fstab);
    for l in lost(&storage.clone().build()).iter().filter(|l| !l.mounted) {
        sys.warn(format!(
            "{}: {}, but bko-holt found no such partition: a restore won't make it",
            l.name,
            l.how("is")
        ));
    }
    let boot = Obj::new()
        .set(
            "loader",
            Obj::new()
                .set("name", "dragonfly")
                .set("firmware", "bios")
                .set(
                    "evidence",
                    vec!["DragonFly's boot0/boot1/boot2".to_string()],
                ),
        )
        .set("loader_conf", sys.read("/boot/loader.conf"));
    super::frame(sys, fam, os, generated, hostname, "bios", storage, boot)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn diskinfo_and_label64() {
        assert_eq!(
            parse_diskinfo(
                "/dev/vbd0        blksize=512  offset=0x000000000000 size=0x000400000000 16384.00 MB\n"
            ),
            Some((512, 1 << 34))
        );
        let t = "# /dev/vbd0s1:\ndiskid: 4214edb6-d687-11f1-a493-010000000000\nboot2 data base:      0x000000001000\npartitions data base: 0x0000000f8200\ndisplay block size: 1024\t# for partition display and edit only\n\n16 partitions:\n#          size     offset    fstype   fsuuid\n  a:    1048576          0    4.2BSD\t#    1024.000MB\n  b:    2097152    1048576      swap\t#    2048.000MB\n  d:   13629440    3145728   HAMMER2\t#   13310.000MB\n  a-stor_uuid: 42158474-d687-11f1-a493-010000000000\n";
        let (base, parts) = parse_disklabel64(t);
        assert_eq!(base, 0xf8200);
        assert_eq!(parts.len(), 3);
        assert_eq!(
            parts[2],
            L64Part {
                letter: 'd',
                size_kib: 13_629_440,
                offset_kib: 3_145_728,
                fstype: "HAMMER2".into()
            }
        );
        assert_eq!(
            resolve("vbd0s1d@ROOT", &["vbd0s1d".to_string()]).as_deref(),
            Some("vbd0s1d")
        );
    }

    /// `RustAudit1` H1-01: a disklabel64 line whose size or offset in bytes
    /// doesn't fit in 64 bits is no partition, not an overflow.
    #[test]
    fn label64_past_64_bits() {
        let t = "partitions data base: 0x0000000f8200\ndisplay block size: 4096\n  a:    1048576          0    4.2BSD\n  b:   18446744073709551615    1048576      swap\n  d:   1024    18446744073709551615   HAMMER2\n";
        let (_, parts) = parse_disklabel64(t);
        assert_eq!(
            parts,
            vec![L64Part {
                letter: 'a',
                size_kib: 4_194_304,
                offset_kib: 0,
                fstype: "4.2BSD".into()
            }]
        );
    }

    /// The `DragonFly` image the report tests read: an 8 MiB disk, one MBR
    /// slice (type 0x6c) from 1 MiB, its disklabel64's data base 32 KiB in,
    /// with UFS at a (/boot), swap at b and HAMMER2 at d (the root's PFS).
    fn dfly_disk() -> Vec<u8> {
        use crate::parttable::build::mbr_entry;
        let mut img = vec![0u8; 8 << 20];
        mbr_entry(&mut img[..512], 0, 0x80, 0x6c, 2048, 14336);
        img[510] = 0x55;
        img[511] = 0xaa;
        let base = (1 << 20) + 0x8000;
        let ufs = probe::ufs::sample::image("");
        img[base..base + ufs.len()].copy_from_slice(&ufs);
        let h2 = probe::hammer2::sample::image();
        let d = base + 1152 * 1024;
        img[d..d + h2.len()].copy_from_slice(&h2);
        img
    }

    const LABEL64: &str = "# /dev/vbd0s1:\ndiskid: 4214edb6-d687-11f1-a493-010000000000\npartitions data base: 0x000000008000\ndisplay block size: 1024\n\n16 partitions:\n#          size     offset    fstype   fsuuid\n  a:        128          0    4.2BSD\n  b:       1024        128      swap\n  d:       2048       1152   HAMMER2\n  e:          8 18014398509481983    4.2BSD\n";

    fn dfly_sys(t: &crate::testutil::Tree, runner: crate::sys::FakeRunner) -> Sys {
        let runner = dfly_runner(t, runner);
        Sys::new(t.root(), Box::new(runner), true)
    }

    fn dfly_runner(
        t: &crate::testutil::Tree,
        runner: crate::sys::FakeRunner,
    ) -> crate::sys::FakeRunner {
        t.file("/dev/vbd0", dfly_disk());
        t.file("/etc/fstab", "vbd0s1d@ROOT\t/\thammer2\trw\t1\t1\n/dev/vbd0s1a\t/boot\tufs\trw\t2\t2\n/dev/vbd0s1b\tnone\tswap\tsw\t0\t0\n");
        t.file("/boot/loader.conf", "autoboot_delay=\"3\"\n");
        runner
            .with("hostname", "dfly6\n")
            .with("sysctl -n kern.disks", "cd0 vbd0 md0 vn1\n")
            .with(
                "diskinfo /dev/vbd0",
                "/dev/vbd0        blksize=512  offset=0x000000000000 size=0x000000800000 8.00 MB\n",
            )
            .with(
                "mount -p",
                "vbd0s1d@ROOT\t/\thammer2\trw\t1 1\ndevfs\t/dev\tdevfs\trw,nosymfollow\t0 0\n/dev/vbd0s1a\t/boot\tufs\trw\t2 2\n",
            )
            .with("disklabel64 -r vbd0s1", LABEL64)
            .with(
                "swapctl -l",
                "Device          512-blocks     Used    Avail Capacity  Priority\n/dev/vbd0s1b       2048        0     2048     0%    0\n",
            )
    }

    /// `DragonFly`'s whole report off a disk image and its tools' answers:
    /// the disk (CD, memory and vnode disks left out), the slice, the
    /// disklabel64's partitions found inside it at the label's data base
    /// with their contents, UFS's newfs from dumpfs -m, HAMMER2's PFS names
    /// from where it's mounted, the mounts, fstab and swap tied to their
    /// partitions, and the label's text kept for load.
    #[test]
    fn report_of_a_dragonfly_disk() {
        let t = crate::testutil::Tree::new("dfly-report");
        // / answers df (RT10m); /boot doesn't, and devfs isn't asked.
        let df_root = format!("df -Pk {}", t.root().join("").display());
        let runner = crate::sys::FakeRunner::default()
            .with(
                &df_root,
                "Filesystem   1024-blocks Used Available Capacity Mounted on\nvbd0s1d@ROOT 1000 400 500 45% /\n",
            )
            .with(
                "dumpfs -m /dev/vbd0s1a",
                "# newfs command for /dev/vbd0s1a (/dev/vbd0s1a)\nnewfs -b 32768 -f 4096 -m 8 -o time -s 256 /dev/vbd0s1a\n",
            )
            .with(
                "hammer2 pfs-list /",
                "Type        ClusterId (pfs_clid)                 Label\nMASTER      9a6ba7c6-d687-11f1-a493-010000000000 LOCAL\nMASTER      9a6ba7c6-d687-11f1-a493-010000000001 ROOT\n",
            );
        let calls = runner.calls.clone();
        let sys = dfly_sys(&t, runner);
        let v = report(&sys, Family::DragonFly, None, "2026-12-04T00:00:00Z");
        let at = |p: &[&str]| v.at(p).cloned();
        let s = |p: &[&str]| at(p).and_then(|x| x.as_str().map(str::to_string));
        let u = |p: &[&str]| at(p).and_then(|x| x.as_u64());
        assert_eq!(s(&["host", "hostname"]).as_deref(), Some("dfly6"));
        assert_eq!(s(&["firmware", "mode"]).as_deref(), Some("bios"));
        assert_eq!(s(&["boot", "loader", "name"]).as_deref(), Some("dragonfly"));
        assert_eq!(
            s(&["boot", "loader_conf"]).as_deref(),
            Some("autoboot_delay=\"3\"\n")
        );
        let disks = at(&["storage", "disks"]).unwrap();
        assert_eq!(disks.as_array().map(Vec::len), Some(1), "{disks:?}");
        assert_eq!(
            s(&["storage", "disks", "0", "name"]).as_deref(),
            Some("vbd0")
        );
        assert_eq!(u(&["storage", "disks", "0", "size_bytes"]), Some(8 << 20));
        // The slice, and the label's text as disklabel64 -r printed it.
        assert_eq!(
            s(&["storage", "disks", "0", "partitions", "0", "name"]).as_deref(),
            Some("vbd0s1")
        );
        assert_eq!(
            u(&["storage", "disks", "0", "disklabels64", "0", "slice"]),
            Some(1)
        );
        assert_eq!(
            s(&["storage", "disks", "0", "disklabels64", "0", "text"]).as_deref(),
            Some(LABEL64)
        );
        // The label's partitions: a, b and d; e, whose offset is past 64
        // bits once in bytes, is warned of and left out.
        let lp = |i: &str, k: &str| at(&["storage", "disks", "0", "label_partitions", i, k]);
        let names: Vec<String> = at(&["storage", "disks", "0", "label_partitions"])
            .and_then(|a| a.as_array().cloned())
            .unwrap()
            .iter()
            .filter_map(|p| p.get("name").and_then(Value::as_str).map(str::to_string))
            .collect();
        assert_eq!(names, ["vbd0s1a", "vbd0s1b", "vbd0s1d"]);
        assert!(
            sys.warnings()
                .iter()
                .any(|w| w.contains("vbd0s1e") && w.contains("64 bits")),
            "{:?}",
            sys.warnings()
        );
        let base = (1u64 << 20) + 0x8000;
        assert_eq!(lp("0", "start_bytes").and_then(|x| x.as_u64()), Some(base));
        assert_eq!(
            lp("0", "size_bytes").and_then(|x| x.as_u64()),
            Some(128 * 1024)
        );
        assert_eq!(lp("0", "slice").and_then(|x| x.as_u64()), Some(1));
        assert_eq!(
            lp("0", "content")
                .and_then(|c| c.get("type").and_then(Value::as_str).map(str::to_string))
                .as_deref(),
            Some("ufs")
        );
        assert_eq!(
            lp("0", "newfs")
                .and_then(|x| x.as_str().map(str::to_string))
                .as_deref(),
            Some("newfs -b 32768 -f 4096 -m 8 -o time -s 256 DEVICE")
        );
        assert_eq!(
            lp("0", "mounted_at"),
            Some(Value::Arr(vec!["/boot".into()]))
        );
        assert_eq!(
            lp("1", "fstype")
                .and_then(|x| x.as_str().map(str::to_string))
                .as_deref(),
            Some("swap")
        );
        assert_eq!(
            lp("1", "start_bytes").and_then(|x| x.as_u64()),
            Some(base + 128 * 1024)
        );
        assert_eq!(
            lp("2", "start_bytes").and_then(|x| x.as_u64()),
            Some(base + 1152 * 1024)
        );
        assert_eq!(
            lp("2", "content")
                .and_then(|c| c.get("type").and_then(Value::as_str).map(str::to_string))
                .as_deref(),
            Some("hammer2")
        );
        assert_eq!(
            lp("2", "pfs"),
            Some(Value::Arr(vec!["LOCAL".into(), "ROOT".into()]))
        );
        assert_eq!(lp("2", "mounted_at"), Some(Value::Arr(vec!["/".into()])));
        // Mounts, fstab and swap name their partitions (a PFS by its own).
        assert_eq!(
            s(&["storage", "mounts", "0", "device"]).as_deref(),
            Some("vbd0s1d")
        );
        assert_eq!(at(&["storage", "mounts", "1", "device"]), Some(Value::Null));
        // The mounts' figures (RT10m).
        assert_eq!(
            u(&["storage", "mounts", "0", "size_bytes"]),
            Some(1000 * 1024)
        );
        assert_eq!(
            u(&["storage", "mounts", "0", "used_bytes"]),
            Some(400 * 1024)
        );
        assert_eq!(
            u(&["storage", "mounts", "0", "available_bytes"]),
            Some(500 * 1024)
        );
        assert_eq!(at(&["storage", "mounts", "1", "size_bytes"]), None);
        assert_eq!(at(&["storage", "mounts", "2", "used_bytes"]), None);
        let calls = calls.borrow();
        assert!(
            calls
                .iter()
                .any(|c| c.starts_with("df -Pk") && c.ends_with("/boot")),
            "{calls:?}"
        );
        assert!(
            !calls
                .iter()
                .any(|c| c.starts_with("df") && c.ends_with("/dev")),
            "{calls:?}"
        );
        assert_eq!(
            s(&["storage", "mounts", "2", "device"]).as_deref(),
            Some("vbd0s1a")
        );
        assert_eq!(
            s(&["storage", "swaps", "0", "device"]).as_deref(),
            Some("vbd0s1b")
        );
        assert_eq!(
            u(&["storage", "swaps", "0", "size_bytes"]),
            Some(2048 * 512)
        );
        assert_eq!(
            at(&["storage", "fstab"]).and_then(|f| f.as_array().map(Vec::len)),
            Some(3)
        );
        assert!(at(&["storage", "disks", "0", "boot_code"]).is_some());
    }

    /// Without the root's privilege, or without its tools' answers, the
    /// report says less but still frames a dump: no disk it can't read, no
    /// PFS names or newfs it wasn't told, no fstab it can't read.
    #[test]
    fn report_says_less_without_its_tools() {
        let t = crate::testutil::Tree::new("dfly-report-less");
        let sys = dfly_sys(&t, crate::sys::FakeRunner::default());
        let v = report(&sys, Family::DragonFly, None, "x");
        let lp = |i: &str, k: &str| {
            v.at(&["storage", "disks", "0", "label_partitions", i, k])
                .cloned()
        };
        assert!(lp("0", "content").is_some());
        assert!(lp("0", "newfs").is_none());
        assert!(lp("2", "pfs").is_some_and(|p| p == Value::Arr(Vec::new())));
        // Not privileged: the disk can't be opened, and is said so.
        let t2 = crate::testutil::Tree::new("dfly-report-unpriv");
        t2.file("/dev/vbd0", dfly_disk());
        let sys = Sys::new(
            t2.root(),
            Box::new(
                crate::sys::FakeRunner::default()
                    .with("sysctl -n kern.disks", "vbd0\n")
                    .with(
                        "diskinfo /dev/vbd0",
                        "/dev/vbd0 blksize=512 offset=0x0 size=0x800000\n",
                    ),
            ),
            false,
        );
        let v = report(&sys, Family::DragonFly, None, "x");
        assert_eq!(
            v.at(&["storage", "disks"])
                .and_then(|d| d.as_array().map(Vec::len)),
            Some(0)
        );
        assert_eq!(v.at(&["storage", "fstab"]), Some(&Value::Null));
        assert!(
            sys.warnings()
                .iter()
                .any(|w| w == "/dev/vbd0: can't read the disk"),
            "{:?}",
            sys.warnings()
        );
    }

    /// What a disk that dump reads no label of leaves out: a filesystem
    /// mounted from it is refused, by dump's warning and by load; swap and a
    /// line of fstab's alone are warned of.  Not a CD, an image file's
    /// device, a `noauto` line, or one for a disk that isn't here.
    #[test]
    fn a_mount_on_no_partition_of_the_dump() {
        let t = crate::testutil::Tree::new("dfly-lost");
        let runner = dfly_runner(&t, crate::sys::FakeRunner::default())
            .with("sysctl -n kern.disks", "cd0 vbd0 vbd1 md0 vn1\n")
            .with(
                "diskinfo /dev/vbd1",
                "/dev/vbd1 blksize=512 offset=0x0 size=0x100000\n",
            )
            .with(
                "mount -p",
                "vbd0s1d@ROOT\t/\thammer2\trw\t1 1\n/dev/vbd0s1a\t/boot\tufs\trw\t2 2\n/dev/vbd1s1a\t/data\tufs\trw\t2 2\nserno/X1.s1d@DATA\t/more\thammer2\trw\t0 0\n/dev/cd0\t/mnt/cd\tcd9660\tro\t0 0\n/dev/vn0s1a\t/mnt/img\tufs\trw\t0 0\ntmpfs\t/tmp\ttmpfs\trw\t0 0\n",
            )
            .with(
                "swapctl -l",
                "Device 512-blocks Used Avail Capacity Priority\n/dev/vbd1s1b 2048 0 2048 0% 0\n/usr/swapfile 2048 0 2048 0% 0\n",
            );
        let sys = Sys::new(t.root(), Box::new(runner), true);
        t.file("/dev/vbd1", vec![0u8; 1 << 20]);
        t.file("/etc/fstab", "vbd0s1d@ROOT\t/\thammer2\trw\t1\t1\n/dev/vbd0s1a\t/boot\tufs\trw\t2\t2\n/dev/vbd1s1a\t/data\tufs\trw\t2\t2\n/dev/vbd1s1b\tnone\tswap\tsw\t0\t0\n/dev/vbd1s1e\t/old\tufs\trw\t2\t2\n/dev/vbd1s1f\t/usb\tufs\trw,noauto\t0\t0\n/dev/da9s1a\t/gone\tufs\trw\t0\t0\n");
        let os = crate::osrel::parse("ID=dragonfly\nVERSION_ID=6.4\n");
        let v = report(&sys, Family::DragonFly, Some(&os), "x");
        let warned = sys.warnings();
        let lost: Vec<&String> = warned
            .iter()
            .filter(|w| w.contains("found no such partition"))
            .collect();
        let of = |n: &str| {
            let mut w = lost.iter().filter(|w| w.starts_with(&format!("{n}: ")));
            let one = w.next().unwrap_or_else(|| panic!("{n}: {warned:?}"));
            assert!(w.next().is_none(), "{n}: {warned:?}");
            one.contains("load refuses")
        };
        assert!(of("vbd1s1a"));
        assert!(of("serno/X1.s1d"));
        assert!(!of("vbd1s1b"));
        assert!(!of("vbd1s1e"));
        assert_eq!(lost.len(), 4, "{warned:?}");
        let refused = v.get("restore_refused").map(|r| r.compact());
        assert!(refused.is_some_and(|r| r.contains("vbd1s1a") && !r.contains("vbd1s1b")));

        let l = Layout::from_json(v).unwrap();
        let p = layout_problems(&l);
        assert_eq!(p.len(), 2, "{p:?}");
        assert_eq!(p[0].code, ProblemCode::LayoutInconsistent);
        assert!(
            p[0].text.starts_with(
                "vbd1s1a: /data (ufs) was mounted from it, but the dump has no such partition"
            ),
            "{p:?}"
        );
    }

    /// A dump whose every mount is on a partition of it: nothing to say.
    #[test]
    fn a_whole_dump_has_no_lost_mount() {
        let p = format!(
            "{}/tests/corpus/dragonfly6/src.json",
            env!("CARGO_MANIFEST_DIR")
        );
        let v = crate::json::parse(&std::fs::read_to_string(p).unwrap()).unwrap();
        assert_eq!(lost(v.get("storage").unwrap()), []);
        let l = Layout::from_json(v).unwrap();
        assert_eq!(layout_problems(&l).len(), 0);
    }
}
