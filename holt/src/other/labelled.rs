//! NetBSD's and OpenBSD's report: disks from hw.disknames, MBR or GPT read
//! off the raw disk, the BSD disklabel inside (disklabel(8)'s text, kept for
//! load's disklabel -R), NetBSD's wedges for a GPT's partitions, OpenBSD's
//! disklabel UIDs and softraid volumes (softraid.rs), FFS with the
//! parameters dumpfs prints, and the boot code.

// A parser of on-disk bytes: here a panic is a damaged disk crashing a restore (RA3).
#![warn(
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::cast_possible_truncation,
    clippy::unwrap_used
)]

use super::bsdlabel::{self, Label};
use super::{Family, Found, RawDisk, found_json, open, read_disk};
use crate::bytes::OffsetSource;
use crate::json::{Obj, Value};
use crate::mounts;
use crate::parttable::Table;
use crate::probe::{self, Content};
use crate::sys::Sys;

/// The whole-disk ("raw") partition's letter: NetBSD/amd64's d, OpenBSD's c.
pub fn raw_letter(fam: Family) -> char {
    if fam == Family::NetBsd { 'd' } else { 'c' }
}

/// hw.disknames: NetBSD's "ld0 dk0 cd0", OpenBSD's "sd0:duid,cd0:".  Whole
/// disks only (no wedges, CD drives, floppies, RAM or vnode disks), with
/// OpenBSD's DUIDs.
pub fn disk_names(fam: Family, text: &str) -> Vec<(String, Option<String>)> {
    // autorewritten
    let mut disks: Vec<(String, Option<String>)> = text
        .split(|c: char| c == ',' || c.is_whitespace())
        .filter(|word| !word.is_empty())
        .map(|word| word.split_once(':').unwrap_or((word, "")))
        .filter(|(name, _)| is_whole_disk(fam, name))
        .map(|(name, duid)| {
            let duid = (!duid.is_empty()).then(|| duid.to_string());
            (name.to_string(), duid)
        })
        .collect();
    disks.sort_by(|(a, _), (b, _)| crate::sys::natural_cmp(a, b));
    disks
}

/// Whether hw.disknames' NAME is a whole disk's, by its driver.
fn is_whole_disk(fam: Family, name: &str) -> bool {
    if fam == Family::OpenBsd && (name.starts_with("vnd") || name.starts_with("rd")) {
        return false;
    }
    let driver = name.trim_end_matches(|c: char| c.is_ascii_digit());
    !["dk", "cd", "fd", "md", "rd", "vnd", "cgd", "ccd", "raid"].contains(&driver)
}

/// NetBSD's wedges of a disk: "dk0: EFI, 2097152 blocks at 34, type: msdos"
/// as (dk0, name, start sector).  The name is a GPT partition's, which may
/// itself hold ", " (`RustAudit1` H9-13), so the fields after it are taken
/// from the right.
pub fn parse_wedges(text: &str) -> Vec<(String, String, u64)> {
    // autorewritten
    let wedge = |line: &str| {
        let (dk, rest) = line.split_once(": ")?;
        if !dk.starts_with("dk") {
            return None;
        }
        let (name_and_size, rest) = rest.rsplit_once(" blocks at ")?;
        let (name, _size) = name_and_size.rsplit_once(", ")?;
        let start = rest.split(',').next()?.trim().parse().ok()?;
        Some((dk.to_string(), name.to_string(), start))
    };
    text.lines().filter_map(wedge).collect()
}

/// dumpfs's superblock fields, "name value" pairs, NetBSD's and OpenBSD's.
pub fn dumpfs_fields(text: &str) -> Vec<(String, String)> {
    // autorewritten
    let mut fields = Vec::new();
    // The superblock comes first; the cylinder groups after it aren't wanted.
    for line in text.lines().take(40) {
        let mut words = line.split_whitespace().peekable();
        while let Some(name) = words.next() {
            if !name.chars().all(|c| c.is_ascii_alphabetic() || c == '_') {
                continue;
            }
            // What is in brackets is a remark ("19540119 (FFS2)"), no value.
            if let Some(value) = words.next_if(|w| !w.starts_with('(')) {
                fields.push((name.to_string(), value.to_string()));
            }
        }
    }
    fields
}

/// newfs's options for the FFS dumpfs describes: version, block and
/// fragment sizes, inodes per group (as bytes per inode), free space and
/// optimisation, and the size, in sectors.
pub fn newfs_from_dumpfs(fam: Family, text: &str) -> Option<String> {
    // autorewritten
    let fields = dumpfs_fields(text);
    let word = |name: &str| {
        let (_, value) = fields.iter().find(|(n, _)| n == name)?;
        Some(value.trim_end_matches('%'))
    };
    let number = |name: &str| word(name)?.parse::<u64>().ok();

    let v2 = text.contains("FFSv2") || text.contains("(FFS2)") || word("magic") == Some("19540119");
    let block = number("bsize")?;
    let fragment = number("fsize")?;
    let fragments_per_group = number("fpg")?;
    let inodes_per_group = number("ipg")?;
    let fragments = number("size")?;
    let groups = number("ncg").unwrap_or(0);

    let version = if v2 { 2 } else { 1 };
    let mut newfs = format!("newfs -O {version} -b {block} -f {fragment}");
    // NetBSD's newfs takes the inode count itself (-n), which gives the
    // source's inodes per group exactly; OpenBSD's only bytes per inode.
    if inodes_per_group > 0 {
        newfs.push_str(&if fam == Family::NetBsd && groups > 0 {
            format!(" -n {}", inodes_per_group * groups)
        } else {
            format!(" -i {}", fragments_per_group * fragment / inodes_per_group)
        });
    }
    if let Some(percent) = word("minfree") {
        newfs.push_str(&format!(" -m {percent}"));
    }
    if let Some(goal) = word("optim") {
        newfs.push_str(&format!(" -o {goal}"));
    }
    if let Some(blocks) = word("maxbpg").filter(|_| fam == Family::NetBsd) {
        newfs.push_str(&format!(" -e {blocks}"));
    }
    // size is in fragments; newfs's -s is in sectors.
    newfs.push_str(&format!(" -s {} DEVICE", fragments * fragment / 512));
    Some(newfs)
}

/// newfs's options from the superblock bko-holt read itself: version
/// (`FFSv2` with extended attributes is NetBSD's -O 2ea), block and fragment
/// sizes, the inode count, free space and optimisation; the whole partition.
pub fn newfs_from_probe(fam: Family, d: &Value) -> Option<String> {
    // autorewritten
    let number = |key: &str| d.get(key).and_then(Value::as_u64);
    let netbsd = fam == Family::NetBsd;
    let attributes = d.get("extended_attributes") == Some(&Value::Bool(true));

    let version = if netbsd && attributes { "2ea" } else { "2" };
    let block = number("block_size")?;
    let fragment = number("fragment_size")?;
    let mut newfs = format!("newfs -O {version} -b {block} -f {fragment}");
    let inodes = number("inodes_per_group").zip(number("cylinder_groups"));
    if let Some((per_group, groups)) = inodes.filter(|_| netbsd) {
        newfs.push_str(&format!(" -n {}", per_group * groups));
    }
    if let Some(percent) = number("minfree") {
        newfs.push_str(&format!(" -m {percent}"));
    }
    if let Some(goal) = d.get("optimization").and_then(Value::as_str) {
        newfs.push_str(&format!(" -o {goal}"));
    }
    newfs.push_str(" DEVICE");
    Some(newfs)
}

/// A disk as report reads it: its table, partitions and disklabel.
#[derive(Debug)]
struct DiskSeen {
    d: RawDisk,
    /// OpenBSD's disklabel UID, as hw.disknames gives it.
    duid: Option<String>,
    /// The disklabel, as disklabel(8) prints it and as read; None where it
    /// isn't the disk's own.
    label: Option<(String, Label)>,
    /// The table's partitions.
    found: Vec<Found>,
    /// The disklabel's partitions: (name, `LabelPart`, contents).
    lparts: Vec<(String, bsdlabel::LabelPart, Vec<Content>)>,
    /// NetBSD's wedges: (dk0, name, start sector).
    wedges: Vec<(String, String, u64)>,
    /// What is on a disk with no partitions of either kind.
    whole: Vec<Content>,
    table: Option<Table>,
}

/// The device a spec names: /dev/ld0a, /dev/rld0a, /dev/dk2, NAME=wedge,
/// OpenBSD's DUID.a.
fn resolve(spec: &str, seen: &[DiskSeen]) -> Option<String> {
    // autorewritten
    if let Some(wanted) = spec.strip_prefix("NAME=") {
        let mut wedges = seen.iter().flat_map(|s| &s.wedges);
        let (dk, _, _) = wedges.find(|(_, name, _)| name == wanted)?;
        return Some(dk.clone());
    }
    if let Some((duid, letter)) = spec.split_once('.') {
        if duid.len() == 16 && duid.chars().all(|c| c.is_ascii_hexdigit()) {
            let disk = seen.iter().find(|s| s.duid.as_deref() == Some(duid))?;
            return Some(format!("{}{letter}", disk.d.name));
        }
    }
    let node = spec.strip_prefix("/dev/")?;
    // The raw device's r goes (rld0a); raid0a's is its own.
    let name = node
        .strip_prefix('r')
        .filter(|n| n.starts_with("dk") || seen.iter().any(|s| n.starts_with(&s.d.name)))
        .unwrap_or(node);
    let known = seen.iter().any(|s| {
        s.d.name == name
            || s.lparts.iter().any(|(part, _, _)| part == name)
            || s.wedges.iter().any(|(dk, _, _)| dk == name)
    });
    known.then(|| name.to_string())
}

pub fn report(
    sys: &Sys,
    fam: Family,
    os: Option<&crate::osrel::OsRelease>,
    generated: &str,
) -> Value {
    let hostname = sys.run("hostname", &[]).map(|s| s.trim().to_string());
    let firmware = match fam {
        Family::NetBsd => match sys
            .run("sysctl", &["-n", "machdep.bootmethod"])
            .map(|s| s.trim().to_ascii_lowercase())
        {
            Some(m) if m == "uefi" => "uefi",
            Some(m) if m == "bios" => "bios",
            m => super::firmware_unknown(
                sys,
                "sysctl",
                "`sysctl -n machdep.bootmethod`",
                m.as_deref(),
            ),
        },
        _ => match sys.run("dmesg", &[]) {
            Some(t) if t.contains("efi0 at ") => "uefi",
            Some(_) => "bios",
            None => super::firmware_unknown(sys, "dmesg", "`dmesg`", None),
        },
    };
    let names = disk_names(fam, &super::sysctl_disks(sys, "hw.disknames"));
    // OpenBSD's softraid volumes (softraid.rs): each is a disk in
    // hw.disknames, read as one, and reported as a virtual disk on its
    // chunks, not a disk of its own.
    let volumes = if fam == Family::OpenBsd {
        super::softraid::parse_bioctl(&super::listed(
            sys,
            "bioctl",
            &["softraid0"],
            "softraid volumes are in this dump as disks of their own",
        ))
    } else {
        Vec::new()
    };
    let mut seen: Vec<DiskSeen> = Vec::new();
    for (name, duid) in names {
        let text = sys.ask_any("disklabel", &[&name]).unwrap_or_else(|| {
            sys.warn(format!(
                "`disklabel {name}` gives no answer: what is on this disk isn't in the dump"
            ));
            String::new()
        });
        let lab = bsdlabel::parse(&text);
        let sector = if lab.bytes_per_sector > 0 {
            lab.bytes_per_sector
        } else {
            512
        };
        let d = RawDisk {
            name: name.clone(),
            path: format!("/dev/r{name}{}", raw_letter(fam)),
            size: lab.total_sectors * sector,
            sector,
            model: None,
            serial: duid.clone(),
        };
        let wedges = if fam == Family::NetBsd {
            parse_wedges(&super::listed(
                sys,
                "dkctl",
                &[&name, "listwedges"],
                "this dump doesn't say which of its partitions are mounted",
            ))
        } else {
            Vec::new()
        };
        let Some(src) = open(sys, &d) else {
            sys.warn(format!("{}: can't read the disk", d.path));
            seen.push(DiskSeen {
                d,
                duid,
                label: None,
                found: vec![],
                lparts: vec![],
                wedges,
                whole: vec![],
                table: None,
            });
            continue;
        };
        let nm = name.clone();
        let wd = wedges.clone();
        let (table, found) = read_disk(&src, &d, &|n, t| match t {
            Table::Gpt { gpt, .. } => {
                let start = gpt
                    .parts
                    .iter()
                    .find(|p| p.number == n)
                    .map_or(0, |p| p.first_lba);
                wd.iter()
                    .find(|(_, _, s)| *s == start)
                    .map_or_else(|| format!("{nm}gpt{n}"), |(dk, _, _)| dk.clone())
            }
            Table::Mbr(_) => format!("{nm}mbr{n}"),
        });
        // The disklabel's own partitions: NetBSD's only on an MBR disk (on a
        // GPT it's made up from the wedges); OpenBSD's always.
        let real_label = fam == Family::OpenBsd || matches!(table, Some(Table::Mbr(_)));
        let mut lparts = Vec::new();
        if real_label {
            for p in lab
                .parts
                .iter()
                .filter(|p| p.letter != raw_letter(fam) && p.fstype != "unused" && p.size > 0)
            {
                let c = probe::probe_all(&OffsetSource {
                    inner: &src,
                    start: p.offset * sector,
                    len: p.size * sector,
                });
                lparts.push((format!("{name}{}", p.letter), p.clone(), c));
            }
        }
        let whole = if table.is_none() && lparts.is_empty() {
            probe::probe_all(&src)
        } else {
            Vec::new()
        };
        sys.warn_unread(&d.path, &src);
        // The MBR partition the disklabel is in starts where its first
        // partition does: what's found there is that partition's.
        let mut found = found;
        if real_label {
            for f in found
                .iter_mut()
                .filter(|f| matches!(f.field("type"), Some("0xa6" | "0xa9" | "0xa5")))
            {
                f.contents.clear();
            }
        }
        seen.push(DiskSeen {
            d,
            duid,
            label: real_label.then(|| (text.clone(), lab)),
            found,
            lparts,
            wedges,
            whole,
            table,
        });
    }
    // mount(8)'s list.
    let mounted: Vec<(String, String, String, String)> =
        super::listed(sys, "mount", &[], super::NO_MOUNTS)
            .lines()
            .filter_map(bsdlabel::parse_mount_line)
            .collect();
    let mounted_at = |name: &str| -> Vec<String> {
        let mut t: Vec<String> = mounted
            .iter()
            .filter(|m| resolve(&m.0, &seen).as_deref() == Some(name))
            .map(|m| m.1.clone())
            .collect();
        t.sort();
        t
    };
    let ffs_extra = |name: &str, c: &[Content]| -> Obj {
        let mut x = Obj::new();
        if c.first().is_some_and(|c| c.kind == "ufs") {
            let raw = format!("/dev/r{name}");
            let t = match fam {
                Family::NetBsd => sys.run("dumpfs", &["-s", &raw]),
                _ => sys.run("dumpfs", &[&raw]),
            };
            if let Some(t) = t {
                x.put("newfs", newfs_from_dumpfs(fam, &t));
                x.put(
                    "ffs_flags",
                    dumpfs_fields(&t)
                        .into_iter()
                        .find(|(k, _)| k == "flags")
                        .map(|(_, v)| v),
                );
            } else if let Some(d) = c.first().map(|c| c.details.clone().build()) {
                // No dumpfs (AlpineBSD): newfs from the superblock as read.
                x.put("newfs", newfs_from_probe(fam, &d));
            }
        }
        x
    };
    // A CRYPTO volume's KDF hint, from its chunk's softraid metadata.
    let hint = |v: &super::softraid::Volume| -> Option<super::softraid::KdfHint> {
        let [chunk] = v.chunks.as_slice() else {
            return None;
        };
        let s = seen
            .iter()
            .find(|s| s.lparts.iter().any(|(n, _, _)| n == chunk))?;
        let (_, p, _) = s.lparts.iter().find(|(n, _, _)| n == chunk)?;
        let src = open(sys, &s.d)?;
        let meta = OffsetSource {
            inner: &src,
            start: p.offset * s.d.sector + super::softraid::META_OFFSET,
            len: super::softraid::META_LEN as u64,
        };
        super::softraid::kdf_hint(&crate::bytes::ByteSource::read_at(
            &meta,
            0,
            super::softraid::META_LEN,
        ))
    };
    let mut disks_json = Vec::new();
    let mut volumes_json = Vec::new();
    let mut members: Vec<(String, Content)> = Vec::new();
    for s in &seen {
        let mut parts = Vec::new();
        let disk_src = open(sys, &s.d);
        for f in &s.found {
            let mut extra = ffs_extra(&f.name, &f.contents);
            if let Some(ds) = &disk_src {
                super::esp_image(ds, f, &mounted_at(&f.name), &mut extra);
            }
            if let Some((_, wname, _)) = s.wedges.iter().find(|(dk, _, _)| *dk == f.name) {
                extra.put("wedge_name", wname.as_str());
            }
            for c in &f.contents {
                members.push((f.name.clone(), c.clone()));
            }
            parts.push(found_json(f, mounted_at(&f.name), extra));
        }
        let lparts: Vec<Value> = s
            .lparts
            .iter()
            .map(|(n, p, c)| {
                let mut o = Obj::new()
                    .set("name", n.as_str())
                    .set("letter", p.letter.to_string())
                    .set("start_lba", p.offset)
                    .set("sectors", p.size)
                    .set("start_bytes", p.offset * s.d.sector)
                    .set("size_bytes", p.size * s.d.sector)
                    .set("fstype", p.fstype.as_str())
                    .set("content", probe::content_json(c));
                for (k, v) in ffs_extra(n, c).0 {
                    o.put(&k, v);
                }
                if let Some(v) = volumes
                    .iter()
                    .find(|v| v.chunks.contains(n) || v.key_disk.as_ref() == Some(n))
                {
                    o.put("softraid_volume", v.device.as_str());
                }
                o.put("mounted_at", mounted_at(n));
                o.build()
            })
            .collect();
        let vol = volumes.iter().find(|v| v.device == s.d.name);
        let mut o = super::disk_obj(
            &s.d,
            if vol.is_some() { "softraid" } else { "disk" },
            Obj::new().set_some(
                "softraid",
                vol.map(|v| super::softraid::volume_json(v, hint(v))),
            ),
        )
        .set("duid", s.duid.clone())
        .set("partition_table", super::table_json(s.table.as_ref(), &s.d))
        .set("partitions", parts)
        .set("label_partitions", lparts)
        .set("disklabel", s.label.as_ref().map(|(t, _)| t.clone()));
        if let Some(t) = &s.table {
            o.put("boot_code", super::boot_code_json(t));
        }
        o.put("content", probe::content_json(&s.whole));
        o.put("mounted_at", mounted_at(&s.d.name));
        if vol.is_some() {
            volumes_json.push(o.build());
        } else {
            disks_json.push(o.build());
        }
    }
    let mut mounts_json: Vec<Value> = mounted
        .iter()
        .map(|m| {
            Obj::new()
                .set("target", m.1.as_str())
                .set("source", m.0.as_str())
                .set("fstype", m.2.as_str())
                .set("options", m.3.as_str())
                .set("device", resolve(&m.0, &seen))
                .build()
        })
        .collect();
    // Each mount's size and space used (RT10m).
    super::add_usage(&mut mounts_json, |t| sys.df_usage(t));
    let fstab = match sys.read_or_warn("/etc/fstab", mounts::FSTAB_SAYS) {
        Some(t) => Value::Arr(
            mounts::parse_fstab(&t)
                .iter()
                .map(|e| e.to_json(resolve(&e.spec, &seen).as_deref()))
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
                .set("device", resolve(file, &seen))
                .build()
        })
        .collect();
    let member_refs: Vec<(String, &Content)> =
        members.iter().map(|(n, c)| (n.clone(), c)).collect();
    let zfs = crate::report::zfs_section(
        sys,
        &member_refs,
        &["/etc/zfs/zpool.cache"],
        mounted.iter().any(|m| m.2 == "zfs"),
        &[],
    );
    let mut storage = Obj::new().set("disks", disks_json);
    if !volumes_json.is_empty() {
        storage.put("softraid_volumes", volumes_json);
    }
    let storage = storage
        .set("mounts", mounts_json)
        .set("swaps", swaps)
        .set("fstab", fstab)
        .set("zfs", zfs);
    let loader = if fam == Family::NetBsd {
        "netbsd"
    } else {
        "openbsd"
    };
    let boot = Obj::new()
        .set(
            "loader",
            Obj::new()
                .set("name", loader)
                .set("firmware", firmware)
                .set(
                    "evidence",
                    vec![format!("{loader}'s own boot blocks ({firmware})")],
                ),
        )
        .set(
            "boot_cfg",
            if fam == Family::NetBsd {
                sys.read("/boot.cfg")
            } else {
                None
            },
        )
        .set("secondary_boot", sys.is_file("/boot"));
    super::frame(sys, fam, os, generated, hostname, firmware, storage, boot)
}

#[cfg(test)]
pub(in crate::other) mod tests {
    use super::*;

    #[test]
    fn names_and_wedges() {
        assert_eq!(
            disk_names(Family::NetBsd, "ld0 dk0 dk1 cd0 wd1"),
            vec![("ld0".into(), None), ("wd1".into(), None)]
        );
        assert_eq!(
            disk_names(Family::OpenBsd, "cd0:,sd0:1a4a1728e6a303a2,fd0:"),
            vec![("sd0".into(), Some("1a4a1728e6a303a2".into()))]
        );
        let w = parse_wedges(
            "/dev/rld0: 3 wedges:\ndk0: EFI, 2097152 blocks at 34, type: msdos\ndk2: AlpineBSD, 27262909 blocks at 6291490, type: ffs\n",
        );
        assert_eq!(
            w,
            vec![
                ("dk0".into(), "EFI".into(), 34),
                ("dk2".into(), "AlpineBSD".into(), 6_291_490)
            ]
        );
        // A GPT name with ", " (and " at ") in it is read whole.
        let w = parse_wedges(
            "dk1: Data, backup, 2048 blocks at 34, type: ffs\ndk3: a, 1 blocks at x, 9 blocks at 4096, type: ffs\ndk4: , 8 blocks at 64, type: msdos\n",
        );
        assert_eq!(
            w,
            vec![
                ("dk1".into(), "Data, backup".into(), 34),
                ("dk3".into(), "a, 1 blocks at x".into(), 4096),
                ("dk4".into(), "".into(), 64)
            ]
        );
        assert!(parse_wedges("dk5: no fields\ndk6: x, 8 blocks at y, type: ffs\n").is_empty());
    }

    #[test]
    fn newfs_args() {
        let nb = "file system: /dev/rld0a\nformat\tFFSv2\nendian\tlittle-endian\nmagic\t19540119\ttime\tThu Nov  5 21:10:45 2026\nncg\t78\tsize\t7339520\tblocks\t7115463\nbsize\t16384\tshift\t14\tmask\t0xffffc000\nfsize\t2048\tshift\t11\tmask\t0xfffff800\nbpg\t11763\tfpg\t94104\tipg\t22848\nminfree\t5%\toptim\ttime\tmaxcontig 4\tmaxbpg\t2048\n";
        assert_eq!(
            newfs_from_dumpfs(Family::NetBsd, nb).unwrap(),
            "newfs -O 2 -b 16384 -f 2048 -n 1782144 -m 5 -o time -e 2048 -s 29358080 DEVICE"
        );
        let ob = "magic\t19540119 (FFS2)\ttime\tThu Nov  5 21:11:54 2026\nncg\t71\tsize\t7340016\tblocks\t7108799\nbsize\t16384\tshift\t14\tmask\t0xffffc000\nfsize\t2048\tshift\t11\tmask\t0xfffff800\nminfree\t5%\toptim\ttime\tsymlinklen 120\nbpg\t12960\tfpg\t103680\tipg\t25920\n";
        assert_eq!(
            newfs_from_dumpfs(Family::OpenBsd, ob).unwrap(),
            "newfs -O 2 -b 16384 -f 2048 -i 8192 -m 5 -o time -s 29360064 DEVICE"
        );
    }

    /// No dumpfs (`AlpineBSD`): newfs's options from the superblock bko-holt
    /// read itself.  NetBSD keeps the inode count (-n) and an `FFSv2` with
    /// extended attributes as -O 2ea; OpenBSD takes neither; a superblock
    /// without its block or fragment size gives no newfs at all.
    #[test]
    fn newfs_args_from_the_superblock() {
        let d = probe::ufs::probe(&crate::bytes::MemSource(probe::ufs::sample::image("root")))
            .unwrap()
            .details
            .build();
        assert_eq!(
            newfs_from_probe(Family::NetBsd, &d).unwrap(),
            "newfs -O 2 -b 32768 -f 4096 -n 4096 -m 0 -o time DEVICE"
        );
        assert_eq!(
            newfs_from_probe(Family::OpenBsd, &d).unwrap(),
            "newfs -O 2 -b 32768 -f 4096 -m 0 -o time DEVICE"
        );
        let ea = crate::json::parse(
            r#"{"block_size": 16384, "fragment_size": 2048, "inodes_per_group": 100, "cylinder_groups": 3, "minfree": 8, "optimization": "space", "extended_attributes": true}"#,
        )
        .unwrap();
        assert_eq!(
            newfs_from_probe(Family::NetBsd, &ea).unwrap(),
            "newfs -O 2ea -b 16384 -f 2048 -n 300 -m 8 -o space DEVICE"
        );
        assert_eq!(
            newfs_from_probe(Family::OpenBsd, &ea).unwrap(),
            "newfs -O 2 -b 16384 -f 2048 -m 8 -o space DEVICE"
        );
        // Only what the superblock gave: no inode count, free space or
        // optimisation when it lacks them.
        let bare = crate::json::parse(r#"{"block_size": 16384, "fragment_size": 2048}"#).unwrap();
        assert_eq!(
            newfs_from_probe(Family::NetBsd, &bare).unwrap(),
            "newfs -O 2 -b 16384 -f 2048 DEVICE"
        );
        for k in ["block_size", "fragment_size"] {
            let mut v = ea.clone();
            if let Value::Obj(o) = &mut v {
                o.retain(|(n, _)| n != k);
            }
            assert_eq!(newfs_from_probe(Family::NetBsd, &v), None, "without {k}");
        }
    }

    // ---- dump, then load's plan of it -----------------------------------

    use crate::sys::FakeRunner;
    use crate::testutil::Tree;

    /// `disklabel DISK`'s text for a disk of `total` 512-byte sectors;
    /// `duid`: OpenBSD's line; `parts`: (letter, sectors, offset, fstype).
    pub(in crate::other) fn disklabel(
        total: u64,
        duid: Option<&str>,
        parts: &[(char, u64, u64, &str)],
    ) -> String {
        let mut t = format!("bytes/sector: 512\ntotal sectors: {total}\n");
        if let Some(d) = duid {
            t += &format!("duid: {d}\n");
        }
        t += "\n16 partitions:\n";
        for (l, size, offset, fstype) in parts {
            t += &format!(" {l}: {size} {offset} {fstype}\n");
        }
        t
    }

    /// A disk of 16384 sectors with the MBR entries `mbr` (slot, type, start,
    /// sectors; none: no MBR at all) and each of `at`'s bytes at its sector.
    pub(in crate::other) fn bsd_disk(
        mbr: &[(usize, u8, u32, u32)],
        at: &[(usize, &[u8])],
    ) -> Vec<u8> {
        let mut img = vec![0u8; 16384 * 512];
        for &(slot, ptype, start, sectors) in mbr {
            crate::parttable::build::mbr_entry(&mut img[..512], slot, 0, ptype, start, sectors);
        }
        for &(sector, bytes) in at {
            img[sector * 512..sector * 512 + bytes.len()].copy_from_slice(bytes);
        }
        img
    }

    /// NetBSD 11.1 booted by BIOS from ld0: the NetBSD slice (MBR slot 3)
    /// with / in the disklabel's "a" (`root`, its file system) and swap in
    /// "b".  `fat`: a FAT16 in slot 0 before it; `e`: with the disklabel's
    /// entry for that FAT, mounted on /dos.  `dumpfs`: of /.
    pub(in crate::other) fn netbsd_mbr(
        tag: &str,
        fat: bool,
        e: bool,
        root: &[u8],
        dumpfs: &str,
    ) -> (Tree, FakeRunner) {
        let dos = probe::fat::sample::fat16(2048, 0x1a2b_3c4d, "DOS");
        let mut mbr = vec![(3, 0xa9, 4096, 12288)];
        let mut at: Vec<(usize, &[u8])> = vec![(4096, root)];
        if fat {
            mbr.push((0, 0x0e, 64, 2048));
            at.push((64, &dos));
        }
        let mut parts = vec![
            ('a', 8192, 4096, "4.2BSD"),
            ('b', 4096, 12288, "swap"),
            ('c', 12288, 4096, "unused"),
            ('d', 16384, 0, "unused"),
        ];
        let mut fstab = "/dev/ld0a / ffs rw,log 1 1\n/dev/ld0b none swap sw 0 0\n".to_string();
        let mut mount = "/dev/ld0a on / type ffs (log, local)\n".to_string();
        if e {
            parts.push(('e', 2048, 64, "MSDOS"));
            fstab += "/dev/ld0e /dos msdos rw 0 0\n";
            mount += "/dev/ld0e on /dos type msdos (local)\n";
        }
        let t = Tree::new(tag);
        t.file("/dev/rld0d", bsd_disk(&mbr, &at))
            .file("/etc/fstab", fstab);
        let r = FakeRunner::default()
            .with("hostname", "nb\n")
            .with("sysctl -n machdep.bootmethod", "BIOS\n")
            .with("sysctl -n hw.disknames", "ld0")
            .with("disklabel ld0", &disklabel(16384, None, &parts))
            .with("mount", &mount)
            .with("dumpfs -s /dev/rld0a", dumpfs);
        (t, r)
    }

    /// NetBSD's `dumpfs -s` of `netbsd_mbr`'s /: `format`, `magic` and
    /// `flags` as it prints them.
    pub(in crate::other) fn netbsd_dumpfs(format: &str, magic: &str, flags: &str) -> String {
        format!(
            "file system: /dev/rld0a\nformat\t{format}\nendian\tlittle-endian\nmagic\t{magic}\ttime\tThu Nov  5 21:10:45 2026\nncg\t4\tsize\t2048\tblocks\t1900\nbsize\t16384\tshift\t14\tmask\t0xffffc000\nfsize\t2048\tshift\t11\tmask\t0xfffff800\nbpg\t64\tfpg\t512\tipg\t256\nminfree\t5%\toptim\ttime\tmaxcontig 4\tmaxbpg\t2048\nflags\t{flags}\n"
        )
    }

    /// The dump of that system and load's plan of it, the dump's disks in
    /// order onto `targets`; the plan's commands, one "Stage: words" each.
    pub(in crate::other) fn dump_and_plan(
        fam: Family,
        t: &Tree,
        r: FakeRunner,
        targets: &[&str],
    ) -> (Value, crate::load::commands::Built, Vec<String>) {
        use crate::load::{Parsed, Stage, commands, layout::Layout, target::Mapping};
        let sys = Sys::new(t.root(), Box::new(r), true);
        let os = crate::osrel::parse(if fam == Family::NetBsd {
            "ID=netbsd\nVERSION_ID=\"11.1\"\n"
        } else {
            "ID=openbsd\nVERSION_ID=\"8.0\"\n"
        });
        let v = report(&sys, fam, Some(&os), "2026-12-14T00:00:00Z");
        let l = Layout::from_json(v.clone()).unwrap();
        let Ok(Parsed::Run(o)) = crate::load::parse_args(&["l.json".to_string()]) else {
            unreachable!()
        };
        assert_eq!(l.disks.len(), targets.len(), "the fixture's disks");
        let pairs = l
            .disks
            .iter()
            .zip(targets)
            .map(|(d, t)| (d.name.clone(), (*t).to_string()))
            .collect();
        let b = commands::build(
            &l,
            &o,
            &Mapping {
                pairs,
                ..Mapping::default()
            },
        );
        let lines = [
            Stage::Partition,
            Stage::Assemble,
            Stage::Format,
            Stage::Mount,
            Stage::Boot,
        ]
        .iter()
        .flat_map(|&s| b.stage(s).iter().map(move |c| (s, c)))
        .filter(|(_, c)| !c.is_note())
        .map(|(s, c)| format!("{s:?}: {}", c.argv.join(" ")))
        .collect();
        (v, b, lines)
    }

    /// Audit r2bsd-3: OpenBSD on a GPT disk (UEFI's default: an ESP, and
    /// OpenBSD's partition holding the disklabel, whose "i" is the ESP).
    /// load either refuses it, or plans nothing on the GPT partitions' own
    /// names (/dev/sd11, /dev/sd12: OpenBSD has no such nodes) and no
    /// newfs_msdos over the ESP it writes as the source's.
    #[test]
    #[ignore = "r2bsd-3: OpenBSD on GPT is planned on nodes that do not exist"]
    fn audit_r2bsd_3_openbsd_on_gpt_is_refused_or_planned_on_real_nodes() {
        use crate::parttable::build::{GptSpec, write_gpt};
        let mut img = vec![0u8; 16384 * 512];
        write_gpt(
            &mut img,
            512,
            &GptSpec {
                disk_guid: "bc000000-0000-4000-8000-000000000001",
                parts: vec![
                    (
                        crate::parttable::ESP,
                        "bc000000-0000-4000-8000-000000000002",
                        64,
                        2111,
                        0,
                        "EFI System Area",
                    ),
                    (
                        "824cc7a0-36a8-11e3-890a-952519ad3f61",
                        "bc000000-0000-4000-8000-000000000003",
                        4096,
                        16350,
                        0,
                        "OpenBSD Area",
                    ),
                ],
            },
        );
        let esp = probe::fat::sample::fat16(2048, 0x1a2b_3c4d, "EFI");
        img[64 * 512..64 * 512 + esp.len()].copy_from_slice(&esp);
        let ufs = probe::ufs::sample::image("");
        img[4096 * 512..4096 * 512 + ufs.len()].copy_from_slice(&ufs);
        let duid = "1111111111111111";
        let t = Tree::new("openbsd-gpt");
        t.file("/dev/rsd0c", img)
            .file("/etc/fstab", format!("{duid}.a / ffs rw 1 1\n"));
        let r = FakeRunner::default()
            .with("hostname", "ob\n")
            .with(
                "dmesg",
                "OpenBSD 8.0 (GENERIC)\nbios0 at mainbus0\nefi0 at bios0: UEFI 2.7\n",
            )
            .with("sysctl -n hw.disknames", &format!("sd0:{duid}"))
            .with(
                "disklabel sd0",
                &disklabel(
                    16384,
                    Some(duid),
                    &[
                        ('a', 12255, 4096, "4.2BSD"),
                        ('c', 16384, 0, "unused"),
                        ('i', 2048, 64, "MSDOS"),
                    ],
                ),
            )
            .with("mount", "/dev/sd0a on / type ffs (local)\n");
        let (v, b, lines) = dump_and_plan(Family::OpenBsd, &t, r, &["sd1"]);
        // The fixture: a UEFI GPT disk, its ESP kept as its bytes, / in "a".
        assert_eq!(
            v.at(&["boot", "loader", "firmware"])
                .and_then(Value::as_str),
            Some("uefi")
        );
        let disk = v.at(&["storage", "disks", "0"]).unwrap();
        assert!(
            disk.at(&["partitions", "0", "esp_image"]).is_some(),
            "{disk:?}"
        );
        assert_eq!(
            disk.at(&["partitions", "1", "type"])
                .and_then(Value::as_str),
            Some("824cc7a0-36a8-11e3-890a-952519ad3f61")
        );
        let wrong: Vec<&String> = lines
            .iter()
            .filter(|l| {
                ["/dev/sd11", "/dev/rsd11", "/dev/sd12", "/dev/rsd12"]
                    .iter()
                    .any(|n| l.contains(n))
                    || (l.contains("newfs_msdos") && l.contains("sd1i"))
            })
            .collect();
        assert!(
            !b.problems.is_empty() || wrong.is_empty(),
            "nothing refuses (dump warnings {:?}; plan problems {:?}), and the plan has {wrong:#?}",
            v.get("warnings"),
            b.problems
        );
    }

    /// Audit r2bsd-5: NetBSD's FFSv2ea (newfs -O 2ea: extended attributes
    /// and ACLs) is made as one again, with dumpfs on the source as without.
    #[test]
    #[ignore = "r2bsd-5: NetBSD FFSv2ea is not recreated"]
    fn audit_r2bsd_5_ffsv2ea_is_recreated_with_extended_attributes() {
        // The sample superblock, with FS_UFS2EA_MAGIC.
        let mut root = probe::ufs::sample::image("");
        root[65536 + 1372..65536 + 1376].copy_from_slice(&0x1901_2038_u32.to_le_bytes());
        let (t, r) = netbsd_mbr(
            "netbsd-2ea",
            false,
            false,
            &root,
            &netbsd_dumpfs("FFSv2ea", "19012038", "wapbl "),
        );
        let (v, b, lines) = dump_and_plan(Family::NetBsd, &t, r, &["ld4"]);
        let a = v
            .at(&["storage", "disks", "0", "label_partitions", "0"])
            .unwrap();
        // The fixture: the dump knows, and load has no problem with it.
        assert_eq!(
            a.at(&["content", "extended_attributes"]),
            Some(&Value::Bool(true))
        );
        assert_eq!(b.problems, Vec::<String>::new());
        let newfs: Vec<&String> = lines.iter().filter(|l| l.contains(" newfs ")).collect();
        assert!(
            newfs.len() == 1 && newfs[0].contains(" -O 2ea "),
            "the source's / is FFSv2ea (the dump's newfs: {:?}), and load makes {newfs:?}",
            a.get("newfs")
        );
    }

    /// Audit r2bsd-7: NetBSD's quotas in the file system (quota2: newfs or
    /// tunefs -q) are on again on the restored one, for each type the
    /// source had.
    #[test]
    #[ignore = "r2bsd-7: NetBSD quotas are not turned on again"]
    fn audit_r2bsd_7_netbsd_quotas_are_on_again() {
        let dumpfs =
            netbsd_dumpfs("FFSv2", "19540119", "wapbl quotas ") + "usrquota 4 grpquota 5\n";
        let (t, r) = netbsd_mbr(
            "netbsd-quota",
            false,
            false,
            &probe::ufs::sample::image(""),
            &dumpfs,
        );
        let (v, b, lines) = dump_and_plan(Family::NetBsd, &t, r, &["ld4"]);
        assert_eq!(b.problems, Vec::<String>::new());
        assert!(lines.iter().any(|l| l.contains(" newfs ")), "{lines:#?}");
        let off: Vec<&str> = ["-q user", "-q group"]
            .into_iter()
            .filter(|q| {
                !lines
                    .iter()
                    .any(|l| (l.contains("newfs ") || l.contains("tunefs ")) && l.contains(q))
            })
            .collect();
        let newfs: Vec<&String> = lines.iter().filter(|l| l.contains("newfs ")).collect();
        assert!(
            off.is_empty(),
            "the source has user and group quotas, and no newfs or tunefs gives {off:?}: {newfs:?}; dump's ffs_flags {:?}, warnings {:?}; plan notes {:?}",
            v.at(&[
                "storage",
                "disks",
                "0",
                "label_partitions",
                "0",
                "ffs_flags"
            ]),
            v.get("warnings"),
            b.notes
        );
    }
}
