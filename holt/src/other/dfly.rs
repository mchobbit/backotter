//! `DragonFly`'s report: disks from kern.disks and diskinfo, the MBR, each
//! `DragonFly` slice's disklabel64 (disklabel64 -r's text, kept for load's
//! disklabel64 -R), UFS (/boot) with dumpfs -m's newfs, HAMMER2 with its
//! PFS names, and the boot code.

use super::{Family, Found, RawDisk, found_json, open, read_disk};
use crate::bytes::OffsetSource;
use crate::json::{Obj, Value};
use crate::mounts;
use crate::probe::{self, Content};
use crate::sys::Sys;
/// `DragonFly`'s diskinfo: "/dev/vbd0  blksize=512  offset=0x0  size=0x400000000 ...":
/// (sector size, bytes).
pub fn parse_diskinfo(text: &str) -> Option<(u64, u64)> {
    // autorewritten
    let mut sector = None;
    let mut size = None;
    for word in text.split_whitespace() {
        if let Some(decimal) = word.strip_prefix("blksize=") {
            sector = decimal.parse().ok();
        } else if let Some(hex) = word.strip_prefix("size=0x") {
            size = u64::from_str_radix(hex, 16).ok();
        }
    }
    Some((sector?, size?))
}

/// A disklabel64 partition, its size and offset in KiB, the offset from the
/// label's data base.
#[derive(Debug, Clone, PartialEq)]
pub struct L64Part {
    pub letter: char,
    pub size_kib: u64,
    pub offset_kib: u64,
    pub fstype: String,
}

/// disklabel64 -r's text: the partitions' data base (bytes from the slice's
/// start) and the partitions, whose sizes and offsets it prints in its
/// display blocks (1 KiB unless it says otherwise).
pub fn parse_disklabel64(text: &str) -> (u64, Vec<L64Part>) {
    // autorewritten
    let mut base = 0;
    let mut block = 1024;
    let mut parts = Vec::new();
    for line in text.lines().map(str::trim) {
        if let Some(value) = line.strip_prefix("partitions data base:") {
            let hex = first_word(value).trim_start_matches("0x");
            base = u64::from_str_radix(hex, 16).unwrap_or(0);
        } else if let Some(value) = line.strip_prefix("display block size:") {
            block = first_word(value).parse().unwrap_or(1024);
        } else {
            parts.extend(label64_part(line, block));
        }
    }
    (base, parts)
}

/// The first word of VALUE, a label's: a remark may follow it ("1024  # for
/// partition display and edit only").  "" if it has none.
fn first_word(value: &str) -> &str {
    value.split_whitespace().next().unwrap_or("")
}

/// The partition on LINE of a disklabel64, "a:  1048576  0  4.2BSD  # ...":
/// letter, size and offset in blocks of BLOCK bytes, fstype.  None for any
/// other line ("a-stor_uuid: ..."), and for a size or offset past 64 bits
/// in bytes: the label is the disk's, and may say anything.
fn label64_part(line: &str, block: u64) -> Option<L64Part> {
    // autorewritten
    let (name, rest) = line.split_once(':')?;
    let letter = name.parse::<char>().ok().filter(char::is_ascii_lowercase)?;
    let mut fields = rest.split_whitespace();
    let (size, offset, fstype) = (fields.next()?, fields.next()?, fields.next()?);
    let kib = |blocks: &str| Some(blocks.parse::<u64>().ok()?.checked_mul(block)? / 1024);
    Some(L64Part {
        letter,
        size_kib: kib(size)?,
        offset_kib: kib(offset)?,
        fstype: fstype.to_string(),
    })
}

/// Every whole disk, in kern.disks' order: but CD drives, vnode and memory
/// disks, and any diskinfo can't size.  Shared by dump and load's scan.
pub fn disks(sys: &Sys) -> Vec<RawDisk> {
    // autorewritten
    super::sysctl_disks(sys, "kern.disks")
        .split_whitespace()
        .filter(|name| is_whole_disk(name))
        .filter_map(|name| {
            let path = format!("/dev/{name}");
            let (sector, size) = parse_diskinfo(&super::diskinfo(sys, &[&path], name)?)?;
            Some(RawDisk {
                name: name.to_string(),
                path,
                size,
                sector,
                model: None,
                serial: None,
            })
        })
        .collect()
}

/// Whether kern.disks' NAME is a real disk's, by its driver: not a CD
/// drive's (cd0, acd0), a vnode disk's (vn0) or a memory disk's (md0).
fn is_whole_disk(name: &str) -> bool {
    let driver = name.trim_end_matches(|c: char| c.is_ascii_digit());
    !["cd", "acd", "vn", "md"].contains(&driver)
}

/// Which of NAMES (disks, slices and partitions) a SPEC names: /dev/vbd0s1a,
/// vbd0s1d@ROOT (a HAMMER2 PFS).
fn resolve(spec: &str, names: &[String]) -> Option<String> {
    let node = spec.strip_prefix("/dev/").unwrap_or(spec);
    let device = node.split_once('@').map_or(node, |(device, _pfs)| device);
    names.iter().find(|name| *name == device).cloned()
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
    let mount_list = mounts::parse_mount_p(&super::listed(sys, "mount", &["-p"], super::NO_MOUNTS));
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
        t.file("/dev/vbd0", dfly_disk());
        t.file("/etc/fstab", "vbd0s1d@ROOT\t/\thammer2\trw\t1\t1\n/dev/vbd0s1a\t/boot\tufs\trw\t2\t2\n/dev/vbd0s1b\tnone\tswap\tsw\t0\t0\n");
        t.file("/boot/loader.conf", "autoboot_delay=\"3\"\n");
        let runner = runner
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
            );
        Sys::new(t.root(), Box::new(runner), true)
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
        assert_eq!(u(&["storage", "mounts", "0", "size_bytes"]), Some(1000 * 1024));
        assert_eq!(u(&["storage", "mounts", "0", "used_bytes"]), Some(400 * 1024));
        assert_eq!(u(&["storage", "mounts", "0", "available_bytes"]), Some(500 * 1024));
        assert_eq!(at(&["storage", "mounts", "1", "size_bytes"]), None);
        assert_eq!(at(&["storage", "mounts", "2", "used_bytes"]), None);
        let calls = calls.borrow();
        assert!(calls.iter().any(|c| c.starts_with("df -Pk") && c.ends_with("/boot")), "{calls:?}");
        assert!(!calls.iter().any(|c| c.starts_with("df") && c.ends_with("/dev")), "{calls:?}");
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
}
