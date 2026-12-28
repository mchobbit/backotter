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
    // autoreviewed: original kept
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
    use crate::parttable::ESP;
    use crate::parttable::build::{GptSpec, mbr_entry, write_gpt};
    use crate::sys::FakeRunner;
    use crate::testutil::Tree;

    // ---- the tools' texts ------------------------------------------------

    #[test]
    fn names_and_wedges() {
        // autorewritten
        assert_eq!(raw_letter(Family::NetBsd), 'd');
        assert_eq!(raw_letter(Family::OpenBsd), 'c');

        let names = |fam, text| -> Vec<String> {
            let shown = |(name, duid): (String, Option<String>)| match duid {
                Some(duid) => format!("{name}={duid}"),
                None => name,
            };
            disk_names(fam, text).into_iter().map(shown).collect()
        };
        assert_eq!(names(Family::NetBsd, "ld0 dk0 dk1 cd0 wd1"), ["ld0", "wd1"]);
        assert_eq!(
            names(Family::OpenBsd, "cd0:,sd0:1a4a1728e6a303a2,fd0:"),
            ["sd0=1a4a1728e6a303a2"]
        );
        // sd2 before sd10; a name given twice stays so, in its order.
        assert_eq!(
            names(Family::OpenBsd, "sd10:b,sd2:,sd1:z,sd1:a:b\n"),
            ["sd1=z", "sd1=a:b", "sd2", "sd10=b"]
        );
        // A driver's name alone is no disk either; one that only begins like
        // it is, but for OpenBSD's vnode and RAM disks.
        let odd = "dk cd fd1 md2 rd3 vnd4 cgd5 ccd6 raid7 cd0x vnd0x rdx raid0a";
        assert_eq!(
            names(Family::NetBsd, odd),
            ["cd0x", "raid0a", "rdx", "vnd0x"]
        );
        assert_eq!(names(Family::OpenBsd, odd), ["cd0x", "raid0a"]);

        let wedge = |dk: &str, name: &str, at: u64| (dk.to_string(), name.to_string(), at);
        assert_eq!(
            parse_wedges(
                "/dev/rld0: 3 wedges:\n\
                 dk0: EFI, 2097152 blocks at 34, type: msdos\n\
                 dk2: AlpineBSD, 27262909 blocks at 6291490, type: ffs\n"
            ),
            [
                wedge("dk0", "EFI", 34),
                wedge("dk2", "AlpineBSD", 6_291_490)
            ]
        );
        // A GPT name with ", " (and " at ") in it is read whole.
        assert_eq!(
            parse_wedges(
                "dk1: Data, backup, 2048 blocks at 34, type: ffs\n\
                 dk3: a, 1 blocks at x, 9 blocks at 4096, type: ffs\n\
                 dk4: , 8 blocks at 64, type: msdos\n"
            ),
            [
                wedge("dk1", "Data, backup", 34),
                wedge("dk3", "a, 1 blocks at x", 4096),
                wedge("dk4", "", 64)
            ]
        );
        // What is no wedge is passed over, and those after it are read.
        assert_eq!(
            parse_wedges(
                "dk5: no fields\n\
                 dk6: x, 8 blocks at y, type: ffs\n \
                 dk7: indented, 8 blocks at 64, type: ffs\n\
                 ld0: a disk, 8 blocks at 64, type: ffs\n\
                 dk8: no type, 8 blocks at 64"
            ),
            [wedge("dk8", "no type", 64)]
        );
    }

    #[test]
    fn dumpfs_names_and_values() {
        // autorewritten
        let fields = |text: &str| -> Vec<String> {
            let shown = |(name, value)| format!("{name}={value}");
            dumpfs_fields(text).into_iter().map(shown).collect()
        };
        assert_eq!(
            fields("magic\t19540119 (FFS2)\ttime\tThu Nov  5 21:10\nsb_x 1 2 y3 4 last\n"),
            ["magic=19540119", "time=Thu", "Nov=5", "sb_x=1"]
        );
        // Any word is a value, but for one in brackets.
        assert_eq!(
            fields("flags\twapbl quotas\nnone (x) minfree 5%"),
            ["flags=wapbl", "minfree=5%"]
        );
        // The superblock is in the first 40 lines.
        let far = |lines| fields(&("\n".repeat(lines) + "ncg 4"));
        assert_eq!(far(39), ["ncg=4"]);
        assert!(far(40).is_empty());
    }

    #[test]
    fn newfs_args() {
        // autorewritten
        let netbsd = "file system: /dev/rld0a\nformat\tFFSv2\nendian\tlittle-endian\nmagic\t19540119\ttime\tThu Nov  5 21:10:45 2026\nncg\t78\tsize\t7339520\tblocks\t7115463\nbsize\t16384\tshift\t14\tmask\t0xffffc000\nfsize\t2048\tshift\t11\tmask\t0xfffff800\nbpg\t11763\tfpg\t94104\tipg\t22848\nminfree\t5%\toptim\ttime\tmaxcontig 4\tmaxbpg\t2048\n";
        assert_eq!(
            newfs_from_dumpfs(Family::NetBsd, netbsd).unwrap(),
            "newfs -O 2 -b 16384 -f 2048 -n 1782144 -m 5 -o time -e 2048 -s 29358080 DEVICE"
        );
        let openbsd = "magic\t19540119 (FFS2)\ttime\tThu Nov  5 21:11:54 2026\nncg\t71\tsize\t7340016\tblocks\t7108799\nbsize\t16384\tshift\t14\tmask\t0xffffc000\nfsize\t2048\tshift\t11\tmask\t0xfffff800\nminfree\t5%\toptim\ttime\tsymlinklen 120\nbpg\t12960\tfpg\t103680\tipg\t25920\n";
        assert_eq!(
            newfs_from_dumpfs(Family::OpenBsd, openbsd).unwrap(),
            "newfs -O 2 -b 16384 -f 2048 -i 8192 -m 5 -o time -s 29360064 DEVICE"
        );
    }

    /// `newfs_args`' rarer cases, on the least dumpfs text there can be.
    #[test]
    fn newfs_args_at_the_edges() {
        // autorewritten
        let fields = ["bsize 8192", "fsize 1024", "fpg 100", "ipg 30", "size 9"];
        let least = fields.join("\n");
        let newfs = |fam, more: &str| newfs_from_dumpfs(fam, &format!("{least}\n{more}")).unwrap();
        // FFSv1; bytes per inode and sectors rounded down only at the end.
        let v1 = "newfs -O 1 -b 8192 -f 1024 -i 3413 -s 18 DEVICE";
        assert_eq!(newfs(Family::OpenBsd, "magic 011954"), v1);
        // NetBSD without a count of cylinder groups: bytes per inode too.
        for ncg in ["", "ncg 0", "ncg x"] {
            assert_eq!(newfs(Family::NetBsd, ncg), v1, "{ncg:?}");
        }
        // -e is NetBSD's alone.
        let maxbpg = "maxbpg 7";
        assert_eq!(newfs(Family::OpenBsd, maxbpg), v1);
        assert_eq!(newfs(Family::NetBsd, maxbpg), v1.replace("-s", "-e 7 -s"));
        // Each sign of FFSv2 by itself; the words count past line 40 too.
        for sign in ["magic 19540119", "(FFS2)", "FFSv2"] {
            let v2 = v1.replace("-O 1", "-O 2");
            assert_eq!(newfs(Family::NetBsd, sign), v2, "{sign}");
        }
        let far = "\n".repeat(40) + "FFSv2";
        assert!(newfs(Family::NetBsd, &far).contains(" -O 2 "));
        // A name's first value counts, and no inodes give neither -n nor -i.
        assert_eq!(newfs(Family::OpenBsd, "bsize 1\nipg 0"), v1);
        for fam in [Family::NetBsd, Family::OpenBsd] {
            assert_eq!(
                newfs_from_dumpfs(fam, &format!("ipg 0 ncg 4\n{least}")).unwrap(),
                "newfs -O 1 -b 8192 -f 1024 -s 18 DEVICE"
            );
        }
        for lacking in fields {
            let name = lacking.split(' ').next().unwrap();
            for instead in [String::new(), format!("{name} x")] {
                let text = least.replace(lacking, &instead);
                assert_eq!(newfs_from_dumpfs(Family::NetBsd, &text), None, "{text:?}");
            }
        }
    }

    /// No dumpfs (`AlpineBSD`): newfs's options from the superblock bko-holt
    /// read itself.  NetBSD keeps the inode count (-n) and an `FFSv2` with
    /// extended attributes as -O 2ea; OpenBSD takes neither; a superblock
    /// without its block or fragment size gives no newfs at all.
    #[test]
    fn newfs_args_from_the_superblock() {
        // autorewritten
        let superblock =
            probe::ufs::probe(&crate::bytes::MemSource(probe::ufs::sample::image("root")))
                .unwrap()
                .details
                .build();
        assert_eq!(
            newfs_from_probe(Family::NetBsd, &superblock).unwrap(),
            "newfs -O 2 -b 32768 -f 4096 -n 4096 -m 0 -o time DEVICE"
        );
        assert_eq!(
            newfs_from_probe(Family::OpenBsd, &superblock).unwrap(),
            "newfs -O 2 -b 32768 -f 4096 -m 0 -o time DEVICE"
        );
        let json = |text: &str| crate::json::parse(text).unwrap();
        let ea = json(
            r#"{"block_size": 16384, "fragment_size": 2048, "inodes_per_group": 100, "cylinder_groups": 3, "minfree": 8, "optimization": "space", "extended_attributes": true}"#,
        );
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
        let bare = json(r#"{"block_size": 16384, "fragment_size": 2048}"#);
        assert_eq!(
            newfs_from_probe(Family::NetBsd, &bare).unwrap(),
            "newfs -O 2 -b 16384 -f 2048 DEVICE"
        );
        // An inode count of 0 is one, unlike dumpfs's.
        let empty = json(
            r#"{"block_size": 16384, "fragment_size": 2048, "inodes_per_group": 0, "cylinder_groups": 3, "extended_attributes": false}"#,
        );
        assert_eq!(
            newfs_from_probe(Family::NetBsd, &empty).unwrap(),
            "newfs -O 2 -b 16384 -f 2048 -n 0 DEVICE"
        );
        for size in ["block_size", "fragment_size"] {
            let mut without = ea.clone();
            if let Value::Obj(fields) = &mut without {
                fields.retain(|(name, _)| name != size);
            }
            let newfs = newfs_from_probe(Family::NetBsd, &without);
            assert_eq!(newfs, None, "without {size}");
        }
    }

    // ---- systems to dump -------------------------------------------------

    /// `disklabel DISK`'s text for a disk of `total` 512-byte sectors;
    /// `duid`: OpenBSD's line; `parts`: (letter, sectors, offset, fstype).
    pub(in crate::other) fn disklabel(
        total: u64,
        duid: Option<&str>,
        parts: &[(char, u64, u64, &str)],
    ) -> String {
        // autorewritten
        let duid = duid.map_or(String::new(), |duid| format!("duid: {duid}\n"));
        let mut text =
            format!("bytes/sector: 512\ntotal sectors: {total}\n{duid}\n16 partitions:\n");
        for (letter, size, offset, fstype) in parts {
            text += &format!(" {letter}: {size} {offset} {fstype}\n");
        }
        text
    }

    /// A disk of 16384 sectors with the MBR entries `mbr` (slot, type, start,
    /// sectors; none: no MBR at all) and each of `at`'s bytes at its sector.
    pub(in crate::other) fn bsd_disk(
        mbr: &[(usize, u8, u32, u32)],
        at: &[(usize, &[u8])],
    ) -> Vec<u8> {
        // autorewritten
        let mut img = vec![0u8; 16384 * 512];
        for &(slot, ptype, start, sectors) in mbr {
            mbr_entry(&mut img[..512], slot, 0, ptype, start, sectors);
        }
        for &(sector, bytes) in at {
            img[sector * 512..][..bytes.len()].copy_from_slice(bytes);
        }
        img
    }

    /// `bsd_disk` with a GPT: `parts` are (type, first sector, last, name).
    fn gpt_disk(parts: &[(&str, u64, u64, &str)], at: &[(usize, &[u8])]) -> Vec<u8> {
        // autorewritten
        let mut img = bsd_disk(&[], at);
        let guids: Vec<String> = (0..=parts.len())
            .map(|n| format!("bc000000-0000-4000-8000-{:012}", n + 1))
            .collect();
        let spec = GptSpec {
            disk_guid: &guids[0],
            parts: parts
                .iter()
                .zip(&guids[1..])
                .map(|(&(ty, first, last, name), guid)| (ty, guid.as_str(), first, last, 0, name))
                .collect(),
        };
        write_gpt(&mut img, 512, &spec);
        img
    }

    fn esp() -> Vec<u8> {
        probe::fat::sample::fat16(2048, 0x1a2b_3c4d, "EFI")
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
        // autoreviewed: original kept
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

    /// The dump of that system.
    fn dump(fam: Family, t: &Tree, r: FakeRunner) -> Value {
        let sys = Sys::new(t.root(), Box::new(r), true);
        let os = crate::osrel::parse(if fam == Family::NetBsd {
            "ID=netbsd\nVERSION_ID=\"11.1\"\n"
        } else {
            "ID=openbsd\nVERSION_ID=\"8.0\"\n"
        });
        report(&sys, fam, Some(&os), "2026-12-14T00:00:00Z")
    }

    /// The dump of that system and load's plan of it, the dump's disks in
    /// order onto `targets`; the plan's commands, one "Stage: words" each.
    pub(in crate::other) fn dump_and_plan(
        fam: Family,
        t: &Tree,
        r: FakeRunner,
        targets: &[&str],
    ) -> (Value, crate::load::commands::Built, Vec<String>) {
        // autorewritten
        use crate::load::{Parsed, Stage, commands, layout::Layout, target::Mapping};
        let v = dump(fam, t, r);
        let layout = Layout::from_json(v.clone()).unwrap();
        let Ok(Parsed::Run(options)) = crate::load::parse_args(&["l.json".to_string()]) else {
            unreachable!()
        };
        assert_eq!(layout.disks.len(), targets.len(), "the fixture's disks");
        let mapping = Mapping {
            pairs: layout
                .disks
                .iter()
                .zip(targets)
                .map(|(disk, target)| (disk.name.clone(), (*target).to_string()))
                .collect(),
            ..Mapping::default()
        };
        let built = commands::build(&layout, &options, &mapping);
        let stages = [
            Stage::Partition,
            Stage::Assemble,
            Stage::Format,
            Stage::Mount,
            Stage::Boot,
        ];
        let lines = stages
            .iter()
            .flat_map(|&stage| built.stage(stage).iter().map(move |c| (stage, c)))
            .filter(|(_, c)| !c.is_note())
            .map(|(stage, c)| format!("{stage:?}: {}", c.argv.join(" ")))
            .collect();
        (v, built, lines)
    }

    // ---- the dump --------------------------------------------------------

    /// What is at PATH ("storage disks 0 name") as compact JSON; "absent"
    /// when there is no such key.
    fn at(v: &Value, path: &str) -> String {
        let steps: Vec<&str> = path.split(' ').collect();
        v.at(&steps).map_or("absent".into(), Value::compact)
    }

    /// The keys of an object, in their order.
    fn keys(v: &Value) -> String {
        let fields = v.as_object().unwrap().iter();
        let names: Vec<&str> = fields.map(|(name, _)| name.as_str()).collect();
        names.join(" ")
    }

    /// The device of each of the storage's `list` (mounts, swaps, fstab);
    /// "-": none.
    fn devices(v: &Value, list: &str) -> String {
        // autorewritten
        let entries = v.at(&["storage", list]).and_then(Value::as_array).unwrap();
        let key = if list == "fstab" {
            "resolves_to"
        } else {
            "device"
        };
        let names: Vec<&str> = entries
            .iter()
            .map(|e| match e.get(key).unwrap() {
                Value::Null => "-",
                name => name.as_str().unwrap(),
            })
            .collect();
        names.join(" ")
    }

    fn warnings(v: &Value) -> Vec<&str> {
        let warnings = v.get_arr("warnings").unwrap();
        warnings.iter().filter_map(Value::as_str).collect()
    }

    /// NetBSD on a GPT disk: an ESP, / and a ZFS pool that no wedge is for.
    fn netbsd_gpt() -> (Tree, FakeRunner) {
        // autorewritten
        let ffs = "49f48d5a-b10e-11dc-b99b-0019d1879648";
        let pool = crate::json::parse(
            r#"{"version": 5000, "name": "tank", "state": 0, "txg": 7, "pool_guid": 5, "guid": 6, "vdev_tree": {"type": "disk", "id": 0, "guid": 6}}"#,
        )
        .unwrap();
        let disk = gpt_disk(
            &[
                (ESP, 64, 2111, "EFI"),
                (ffs, 4096, 8191, "root"),
                (ffs, 10240, 12287, "tank"),
            ],
            &[
                (64, &esp()),
                (4096, &probe::ufs::sample::image("")),
                (10240, &probe::zfs::pack::vdev(1 << 20, &pool)),
            ],
        );
        let t = Tree::new("netbsd-gpt");
        t.file("/dev/rld0d", disk).file(
            "/etc/fstab",
            "NAME=root / ffs rw 1 1\n\
             NAME=other /a ffs rw 1 1\n\
             /dev/rdk0 /b msdos rw 0 0\n\
             /dev/ld0 /c ffs rw 0 0\n\
             /dev/rld0 /d ffs rw 0 0\n\
             /dev/ld0d /e ffs rw 0 0\n\
             /dev/dk9 /f ffs rw 0 0\n\
             dk1 /g ffs rw 0 0\n",
        );
        let r = FakeRunner::default()
            .with("hostname", " nb\n")
            .with("sysctl -n machdep.bootmethod", " UEFI\n")
            .with("sysctl -n hw.disknames", "dk0 ld0 dk1\n")
            .with(
                "disklabel ld0",
                &disklabel(16384, None, &[('a', 4096, 4096, "4.2BSD")]),
            )
            .with(
                "dkctl ld0 listwedges",
                "/dev/rld0: 2 wedges:\n\
                 dk1: root, 4096 blocks at 4096, type: ffs\n\
                 dk0: EFI, 2048 blocks at 64, type: msdos\n",
            )
            .with(
                "mount",
                "/dev/dk1 on /z type ffs (log, local)\n\
                 tmpfs on /tmp type tmpfs (local)\n\
                 NAME=root on / type ffs (local)\n\
                 /dev/rdk1 on /m type ffs (local)\n",
            )
            .with(
                "dumpfs -s /dev/rdk1",
                &netbsd_dumpfs("FFSv2", "19540119", "wapbl "),
            );
        (t, r)
    }

    #[test]
    fn dump_of_netbsd_on_gpt() {
        // autorewritten
        let (t, r) = netbsd_gpt();
        let calls = r.calls.clone();
        t.file("/etc/zfs/zpool.cache", "damaged");
        let v = dump(Family::NetBsd, &t, r);

        let disk = v.at(&["storage", "disks", "0"]).unwrap();
        assert_eq!(
            keys(disk),
            "name path kind size_bytes size logical_sector_size duid partition_table partitions \
             label_partitions disklabel boot_code content mounted_at"
        );
        assert_eq!(at(disk, "path"), r#""/dev/rld0d""#);
        assert_eq!(at(disk, "size_bytes"), "8388608");
        // The disklabel is made up from the wedges.
        assert_eq!(at(disk, "disklabel"), "null");
        assert_eq!(at(disk, "label_partitions"), "[]");
        assert_eq!(at(disk, "content"), "null");

        let [esp, root, pool] = disk.get_arr("partitions").unwrap().as_slice() else {
            panic!("{disk:?}")
        };
        assert!(
            keys(esp).ends_with("content esp_image esp_image_format wedge_name mounted_at"),
            "{esp:?}"
        );
        assert_eq!(at(esp, "name"), r#""dk0""#);
        assert!(
            keys(root).ends_with("content newfs ffs_flags wedge_name mounted_at"),
            "{root:?}"
        );
        assert_eq!(at(root, "name"), r#""dk1""#);
        assert_eq!(at(root, "wedge_name"), r#""root""#);
        assert_eq!(
            at(root, "newfs"),
            r#""newfs -O 2 -b 16384 -f 2048 -n 1024 -m 5 -o time -e 2048 -s 8192 DEVICE""#
        );
        assert_eq!(at(root, "ffs_flags"), r#""wapbl""#);
        assert_eq!(at(root, "mounted_at"), r#"["/","/m","/z"]"#);
        // No wedge starts where the pool does.
        assert_eq!(at(pool, "name"), r#""ld0gpt3""#);
        assert!(keys(pool).ends_with("content mounted_at"), "{pool:?}");
        let members = "storage zfs pools_from_labels 0 member_devices";
        assert_eq!(at(&v, members), r#"["ld0gpt3"]"#);
        assert_ne!(at(&v, "storage zfs zpool_cache"), "null");

        assert_eq!(devices(&v, "mounts"), "dk1 - dk1 dk1");
        assert_eq!(devices(&v, "fstab"), "dk1 - dk0 ld0 ld0 - - -");
        assert_eq!(
            keys(v.get("storage").unwrap()),
            "disks mounts swaps fstab zfs"
        );
        assert_eq!(at(&v, "host hostname"), r#""nb""#);
        assert_eq!(
            at(&v, "boot"),
            r#"{"loader":{"name":"netbsd","firmware":"uefi","evidence":["netbsd's own boot blocks (uefi)"]},"boot_cfg":null,"secondary_boot":false}"#
        );

        let root = t.root().to_str().unwrap();
        let asked: Vec<String> = calls.borrow().iter().map(|c| c.replace(root, "")).collect();
        assert_eq!(
            asked[..11],
            [
                "hostname",
                "sysctl -n machdep.bootmethod",
                "sysctl -n hw.disknames",
                "disklabel ld0",
                "dkctl ld0 listwedges",
                "mount",
                "dumpfs -s /dev/rdk1",
                "df -Pk /z",
                "df -Pk /",
                "df -Pk /m",
                "swapctl -l",
            ]
        );
    }

    /// NetBSD on an MBR disk: the disklabel counts, and what is in its
    /// slice is its partitions'.
    #[test]
    fn dump_of_netbsd_on_mbr() {
        // autorewritten
        let system = || {
            let ffs = probe::ufs::sample::image("");
            let flags = netbsd_dumpfs("FFSv2", "19540119", "none ");
            netbsd_mbr("netbsd-mbr", true, true, &ffs, &flags)
        };
        let (t, r) = system();
        t.file("/boot.cfg", "timeout=5\n");
        let swaps = "Device 512-blocks\n/dev/ld0b 4096 0\n/dev/ld0d 8 0\n";
        let v = dump(Family::NetBsd, &t, r.with("swapctl -l", swaps));
        let disk = v.at(&["storage", "disks", "0"]).unwrap();
        assert_eq!(at(disk, "partitions 0 name"), r#""ld0mbr1""#);
        assert_eq!(at(disk, "partitions 0 content type"), r#""vfat""#);
        assert_eq!(at(disk, "partitions 1 name"), r#""ld0mbr4""#);
        assert_eq!(at(disk, "partitions 1 content"), "null");
        assert!(at(disk, "disklabel").starts_with(r#""bytes/sector: 512\ntotal sectors: 16384"#));
        // Neither the raw "d" nor the unused "c".
        let [root, swap, dos] = disk.get_arr("label_partitions").unwrap().as_slice() else {
            panic!("{disk:?}")
        };
        assert_eq!(
            keys(root),
            "name letter start_lba sectors start_bytes size_bytes fstype content newfs ffs_flags \
             mounted_at"
        );
        assert_eq!(at(root, "content type"), r#""ufs""#);
        assert_eq!(at(root, "ffs_flags"), r#""none""#);
        assert_eq!(at(root, "mounted_at"), r#"["/"]"#);
        assert_eq!(
            swap.compact(),
            r#"{"name":"ld0b","letter":"b","start_lba":12288,"sectors":4096,"start_bytes":6291456,"size_bytes":2097152,"fstype":"swap","content":null,"mounted_at":[]}"#
        );
        assert_eq!(at(dos, "content type"), r#""vfat""#);
        assert_eq!(devices(&v, "swaps"), "ld0b -");
        assert_eq!(at(&v, "storage swaps 0 size_bytes"), "2097152");
        assert_eq!(at(&v, "boot boot_cfg"), r#""timeout=5\n""#);
        assert_eq!(at(&v, "boot secondary_boot"), "false");

        // No dumpfs: newfs from the superblock, and no flags; one that says
        // nothing of use: neither.
        let root = "storage disks 0 label_partitions 0";
        let (t, r) = system();
        t.file("/boot", "");
        let v = dump(Family::NetBsd, &t, r.without("dumpfs"));
        assert_eq!(at(&v, "boot secondary_boot"), "true");
        assert_eq!(
            at(&v, &format!("{root} newfs")),
            r#""newfs -O 2 -b 32768 -f 4096 -n 4096 -m 0 -o time DEVICE""#
        );
        assert_eq!(at(&v, &format!("{root} ffs_flags")), "absent");
        let (t, r) = system();
        let v = dump(Family::NetBsd, &t, r.with("dumpfs -s /dev/rld0a", "what?"));
        assert_eq!(at(&v, &format!("{root} newfs")), "null");
        assert_eq!(at(&v, &format!("{root} ffs_flags")), "null");
    }

    /// An ESP's image is for one that isn't mounted: the backup has the
    /// files of one that is.
    #[test]
    fn a_mounted_esp_has_no_image() {
        let (t, r) = netbsd_gpt();
        let r = r.with("mount", "/dev/dk0 on /boot type msdos (local)\n");
        let v = dump(Family::NetBsd, &t, r);
        let esp = v.at(&["storage", "disks", "0", "partitions", "0"]).unwrap();
        assert!(
            keys(esp).ends_with("content wedge_name mounted_at"),
            "{esp:?}"
        );
    }

    /// A disk that can't be opened (ld1) or read (ld2, here a directory) is
    /// in the dump, with its wedges and a warning; so is one that disklabel
    /// says nothing of.
    #[test]
    fn unread_disks_are_in_the_dump() {
        // autorewritten
        let (t, r) = netbsd_gpt();
        let r = r.with("sysctl -n hw.disknames", "ld0 ld1 ld2").with(
            "dkctl ld1 listwedges",
            "dk5: other, 8 blocks at 64, type: ffs\n",
        );
        let r = r.with("disklabel ld2", &disklabel(16384, None, &[]));
        t.dir("/dev/rld2d");
        let v = dump(Family::NetBsd, &t, r);
        let disk = v.at(&["storage", "disks", "1"]).unwrap();
        assert_eq!(
            disk.compact(),
            r#"{"name":"ld1","path":"/dev/rld1d","kind":"disk","size_bytes":0,"size":"0 B","logical_sector_size":512,"duid":null,"partition_table":null,"partitions":[],"label_partitions":[],"disklabel":null,"content":null,"mounted_at":[]}"#
        );
        assert_eq!(devices(&v, "fstab"), "dk1 dk5 dk0 ld0 ld0 - - -");
        assert_eq!(
            warnings(&v)[..4],
            [
                "`disklabel ld1` gives no answer: what is on this disk isn't in the dump",
                "/dev/rld1d: can't read the disk",
                "`dkctl ld2 listwedges` gives no answer: this dump doesn't say which of its partitions are mounted",
                "/dev/rld2d: can't be read at byte 0 (Is a directory (os error 21)): this may leave out something that is on it",
            ]
        );
    }

    /// What gives no answer is warned of, in the order it was asked.
    #[test]
    fn a_system_that_says_nothing() {
        // autorewritten
        let firmware = "the firmware mode (UEFI or BIOS) can't be told";
        let bioctl = "`bioctl softraid0` gives no answer: softraid volumes are in this dump as disks of their own";
        let mount = "`mount` gives no answer";
        let fstab = "/etc/fstab can't be read";
        let swapctl = "`swapctl -l` gives no answer";
        for (fam, expected) in [
            (Family::NetBsd, vec![firmware, mount, fstab, swapctl]),
            (
                Family::OpenBsd,
                vec![firmware, bioctl, mount, fstab, swapctl],
            ),
        ] {
            let t = Tree::new("bsd-silent");
            t.dir("/etc/fstab");
            let v = dump(fam, &t, FakeRunner::default());
            let warned = warnings(&v);
            assert_eq!(warned.len(), expected.len(), "{warned:?}");
            for (warning, start) in warned.iter().zip(expected) {
                assert!(warning.starts_with(start), "{warned:?}: not {start}");
            }
            assert_eq!(at(&v, "storage fstab"), "null");
        }
    }

    /// With a ZFS file system mounted, a zpool that gives no answer is said.
    #[test]
    fn mounted_zfs_wants_its_pools() {
        // autorewritten
        let (t, r) = netbsd_gpt();
        assert_eq!(
            at(&dump(Family::NetBsd, &t, r), "storage zfs tools"),
            "null"
        );
        let (t, r) = netbsd_gpt();
        let r = r.with("mount", "tank on /tank type zfs (local)\n");
        let v = dump(Family::NetBsd, &t, r);
        assert_ne!(at(&v, "storage zfs tools error"), "absent");
    }

    /// NetBSD says how it was booted; what it doesn't say is unknown.
    #[test]
    fn netbsd_firmware() {
        // autorewritten
        for (answer, mode, warned) in [
            ("UEFI\n", "uefi", None),
            (" bios", "bios", None),
            ("Coreboot\n", "unknown", Some(r#"says "coreboot";"#)),
        ] {
            let (t, r) = netbsd_gpt();
            let r = r.with("sysctl -n machdep.bootmethod", answer);
            let v = dump(Family::NetBsd, &t, r);
            assert_eq!(v.str_at(&["firmware", "mode"]), Some(mode));
            assert_eq!(v.str_at(&["boot", "loader", "firmware"]), Some(mode));
            let first = warnings(&v)[0];
            assert_eq!(first.contains("firmware mode"), warned.is_some(), "{first}");
            assert!(first.contains(warned.unwrap_or("")), "{first}");
        }
    }

    const DUID: &str = "1a4a1728e6a303a2";

    /// OpenBSD's sd0 with no table: / in the disklabel's "a", then the
    /// RAID partitions "e" and "f".  Its raw "c" has a type, which mustn't
    /// make it a partition.  `offset`: where "a" begins.
    fn openbsd(sector: &str, offset: u64) -> (Tree, FakeRunner) {
        // autorewritten
        let parts = [
            ('a', 1024, offset, "4.2BSD"),
            ('b', 0, 2048, "swap"),
            ('c', 16384, 0, "4.2BSD"),
            ('d', 8, 2048, "ext2fs"),
            ('e', 8, 3072, "RAID"),
            ('f', 8, 3080, "RAID"),
        ];
        let label = disklabel(16384, Some("2222222222222222"), &parts)
            .replace("bytes/sector: 512", &format!("bytes/sector: {sector}"));
        let t = Tree::new("openbsd-label");
        t.file(
            "/dev/rsd0c",
            bsd_disk(&[], &[(64, &probe::ufs::sample::image(""))]),
        )
        .file(
            "/etc/fstab",
            format!(
                "{DUID}.a / ffs rw 1 1\n\
                 {DUID}. /whole ffs rw 1 1\n\
                 {} /upper ffs rw 1 1\n\
                 2222222222222222.a /label ffs rw 1 1\n\
                 /dev/rsd0a /raw ffs rw 1 1\n\
                 /dev/sd0c /c ffs rw 1 1\n",
                DUID.to_uppercase() + ".a"
            ),
        );
        let r = FakeRunner::default()
            .with("dmesg", "bios0 at mainbus0\n")
            .with("sysctl -n hw.disknames", &format!("sd0:{DUID},cd0:"))
            .with("disklabel sd0", &label)
            .with("bioctl softraid0", "")
            .with("mount", "/dev/sd0a on / type ffs (local)\n");
        (t, r)
    }

    #[test]
    fn dump_of_openbsd() {
        // autorewritten
        let (t, r) = openbsd("512", 64);
        let calls = r.calls.clone();
        let v = dump(Family::OpenBsd, &t, r);
        let disk = v.at(&["storage", "disks", "0"]).unwrap();
        // hw.disknames' DUID, not the disklabel's.
        assert_eq!(at(disk, "duid"), format!("{DUID:?}"));
        assert_eq!(at(disk, "partition_table"), "null");
        assert_eq!(at(disk, "boot_code"), "absent");
        // Neither the empty "b" nor the raw "c", whatever its type; "d" is one
        // as any other.
        let letters: Vec<String> = disk
            .get_arr("label_partitions")
            .unwrap()
            .iter()
            .map(|p| at(p, "letter"))
            .collect();
        assert_eq!(letters.concat(), r#""a""d""e""f""#);
        assert_eq!(at(disk, "label_partitions 0 content type"), r#""ufs""#);
        assert_eq!(devices(&v, "fstab"), "sd0a sd0 - - sd0a -");
        assert_eq!(at(&v, "boot loader name"), r#""openbsd""#);
        assert_eq!(at(&v, "boot loader firmware"), r#""bios""#);
        assert_eq!(at(&v, "host hostname"), "null");
        let asked = calls.borrow();
        assert_eq!(
            asked[..7],
            [
                "hostname",
                "dmesg",
                "sysctl -n hw.disknames",
                "bioctl softraid0",
                "disklabel sd0",
                "mount",
                "dumpfs /dev/rsd0a",
            ]
        );
    }

    /// What is found in the MBR partition of a BSD, the disklabel's own, is
    /// its first partition's; what is in another's is its own.
    #[test]
    fn a_bsd_mbr_partition_has_no_content() {
        // autorewritten
        let ffs = probe::ufs::sample::image("");
        for (ptype, content) in [
            (0xa5, "absent"),
            (0xa6, "absent"),
            (0xa9, "absent"),
            (0x07, r#""ufs""#),
        ] {
            let (t, r) = openbsd("512", 64);
            t.file(
                "/dev/rsd0c",
                bsd_disk(&[(0, ptype, 64, 4096)], &[(64, &ffs)]),
            );
            let v = dump(Family::OpenBsd, &t, r);
            let disk = v.at(&["storage", "disks", "0"]).unwrap();
            assert_eq!(at(disk, "partitions 0 content type"), content, "{ptype:#x}");
            assert_eq!(at(disk, "label_partitions 0 content type"), r#""ufs""#);
        }
    }

    /// The disklabel counts in sectors of the size it says; 0 is 512.
    #[test]
    fn sectors_of_the_disklabel() {
        // autorewritten
        for (said, sector, offset) in [("0", 512, 64), ("2048", 2048, 16)] {
            let (t, r) = openbsd(said, offset);
            let v = dump(Family::OpenBsd, &t, r);
            let disk = v.at(&["storage", "disks", "0"]).unwrap();
            assert_eq!(disk.get_u64("logical_sector_size"), Some(sector));
            assert_eq!(disk.get_u64("size_bytes"), Some(16384 * sector));
            let a = disk.at(&["label_partitions", "0"]).unwrap();
            assert_eq!(a.get_u64("start_bytes"), Some(64 * 512));
            assert_eq!(a.get_u64("size_bytes"), Some(1024 * sector));
            assert_eq!(at(a, "content type"), r#""ufs""#);
        }
    }

    /// A disk is read as one file system only when it has no partitions at
    /// all: neither a table nor the disklabel's.
    #[test]
    fn content_of_a_whole_disk() {
        // autorewritten
        let ffs = probe::ufs::sample::image("");
        let superblock = &ffs[128 * 512..];
        let ntfs = [(0, 0x07, 1024, 1024)];
        let a = [('a', 1024, 1024, "4.2BSD")];
        for (mbr, parts, content) in [
            (&[][..], &[][..], r#""ufs""#),
            (&ntfs, &[], "absent"),
            (&[], &a, "absent"),
        ] {
            let (t, r) = openbsd("512", 64);
            t.file("/dev/rsd0c", bsd_disk(mbr, &[(128, superblock)]));
            let r = r.with("disklabel sd0", &disklabel(16384, None, parts));
            let v = dump(Family::OpenBsd, &t, r);
            assert_eq!(at(&v, "storage disks 0 content type"), content);
        }
    }

    /// A chunk and a key disk each name their volume, which isn't among the
    /// disks.
    #[test]
    fn chunks_name_their_volume() {
        // autorewritten
        let (t, r) = openbsd("512", 64);
        let r = r
            .with("sysctl -n hw.disknames", &format!("sd0:{DUID},sd1:"))
            .with("disklabel sd1", &disklabel(8, None, &[]))
            .with(
                "bioctl softraid0",
                "softraid0 0 Online 4096 sd1 CRYPTO\n\
                 0 Online 4096 0:0.0 noencl <sd0e>\n\
                 1 Online 4096 0:1.0 key disk <sd0f>\n",
            );
        let v = dump(Family::OpenBsd, &t, r);
        assert_eq!(
            keys(v.get("storage").unwrap()),
            "disks softraid_volumes mounts swaps fstab zfs"
        );
        assert_eq!(at(&v, "storage disks 1"), "absent");
        assert_eq!(at(&v, "storage softraid_volumes 0 name"), r#""sd1""#);
        let volume_of = |n| {
            at(
                &v,
                &format!("storage disks 0 label_partitions {n} softraid_volume"),
            )
        };
        assert_eq!(volume_of(0), "absent");
        assert_eq!(volume_of(2), r#""sd1""#);
        assert_eq!(volume_of(3), r#""sd1""#);
    }

    // ---- load's plan of the dump: known gaps -----------------------------

    /// Audit r2bsd-3: OpenBSD on a GPT disk (UEFI's default: an ESP, and
    /// OpenBSD's partition holding the disklabel, whose "i" is the ESP).
    /// load either refuses it, or plans nothing on the GPT partitions' own
    /// names (/dev/sd11, /dev/sd12: OpenBSD has no such nodes) and no
    /// `newfs_msdos` over the ESP it writes as the source's.
    #[test]
    #[ignore = "r2bsd-3: OpenBSD on GPT is planned on nodes that do not exist"]
    fn audit_r2bsd_3_openbsd_on_gpt_is_refused_or_planned_on_real_nodes() {
        // autorewritten
        let openbsd_area = "824cc7a0-36a8-11e3-890a-952519ad3f61";
        let disk = gpt_disk(
            &[
                (ESP, 64, 2111, "EFI System Area"),
                (openbsd_area, 4096, 16350, "OpenBSD Area"),
            ],
            &[(64, &esp()), (4096, &probe::ufs::sample::image(""))],
        );
        let duid = "1111111111111111";
        let label = disklabel(
            16384,
            Some(duid),
            &[
                ('a', 12255, 4096, "4.2BSD"),
                ('c', 16384, 0, "unused"),
                ('i', 2048, 64, "MSDOS"),
            ],
        );
        let t = Tree::new("openbsd-gpt");
        t.file("/dev/rsd0c", disk)
            .file("/etc/fstab", format!("{duid}.a / ffs rw 1 1\n"));
        let r = FakeRunner::default()
            .with("hostname", "ob\n")
            .with(
                "dmesg",
                "OpenBSD 8.0 (GENERIC)\nbios0 at mainbus0\nefi0 at bios0: UEFI 2.7\n",
            )
            .with("sysctl -n hw.disknames", &format!("sd0:{duid}"))
            .with("disklabel sd0", &label)
            .with("mount", "/dev/sd0a on / type ffs (local)\n");
        let (v, built, lines) = dump_and_plan(Family::OpenBsd, &t, r, &["sd1"]);
        // The fixture: a UEFI GPT disk, its ESP kept as its bytes, / in "a".
        assert_eq!(v.str_at(&["boot", "loader", "firmware"]), Some("uefi"));
        let disk = v.at(&["storage", "disks", "0"]).unwrap();
        assert!(
            disk.at(&["partitions", "0", "esp_image"]).is_some(),
            "{disk:?}"
        );
        assert_eq!(
            disk.str_at(&["partitions", "1", "type"]),
            Some(openbsd_area)
        );
        let no_nodes = ["/dev/sd11", "/dev/rsd11", "/dev/sd12", "/dev/rsd12"];
        let wrong: Vec<&String> = lines
            .iter()
            .filter(|line| {
                no_nodes.iter().any(|node| line.contains(node))
                    || (line.contains("newfs_msdos") && line.contains("sd1i"))
            })
            .collect();
        assert!(
            !built.problems.is_empty() || wrong.is_empty(),
            "nothing refuses (dump warnings {:?}; plan problems {:?}), and the plan has {wrong:#?}",
            v.get("warnings"),
            built.problems
        );
    }

    /// Audit r2bsd-5: NetBSD's `FFSv2ea` (newfs -O 2ea: extended attributes
    /// and ACLs) is made as one again, with dumpfs on the source as without.
    #[test]
    #[ignore = "r2bsd-5: NetBSD FFSv2ea is not recreated"]
    fn audit_r2bsd_5_ffsv2ea_is_recreated_with_extended_attributes() {
        // autorewritten
        // The sample superblock, with FS_UFS2EA_MAGIC.
        let mut root = probe::ufs::sample::image("");
        root[65536 + 1372..][..4].copy_from_slice(&0x1901_2038_u32.to_le_bytes());
        let dumpfs = netbsd_dumpfs("FFSv2ea", "19012038", "wapbl ");
        let (t, r) = netbsd_mbr("netbsd-2ea", false, false, &root, &dumpfs);
        let (v, built, lines) = dump_and_plan(Family::NetBsd, &t, r, &["ld4"]);
        let a = v
            .at(&["storage", "disks", "0", "label_partitions", "0"])
            .unwrap();
        // The fixture: the dump knows, and load has no problem with it.
        assert_eq!(at(a, "content extended_attributes"), "true");
        assert_eq!(built.problems, Vec::<String>::new());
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
        // autorewritten
        let root = probe::ufs::sample::image("");
        let dumpfs =
            netbsd_dumpfs("FFSv2", "19540119", "wapbl quotas ") + "usrquota 4 grpquota 5\n";
        let (t, r) = netbsd_mbr("netbsd-quota", false, false, &root, &dumpfs);
        let (v, built, lines) = dump_and_plan(Family::NetBsd, &t, r, &["ld4"]);
        assert_eq!(built.problems, Vec::<String>::new());
        assert!(lines.iter().any(|l| l.contains(" newfs ")), "{lines:#?}");
        let makes_or_tunes = |line: &&String| line.contains("newfs ") || line.contains("tunefs ");
        let off: Vec<&str> = ["-q user", "-q group"]
            .into_iter()
            .filter(|quota| {
                !lines
                    .iter()
                    .filter(makes_or_tunes)
                    .any(|l| l.contains(quota))
            })
            .collect();
        let newfs: Vec<&String> = lines.iter().filter(|l| l.contains("newfs ")).collect();
        assert!(
            off.is_empty(),
            "the source has user and group quotas, and no newfs or tunefs gives {off:?}: {newfs:?}; dump's ffs_flags {}, warnings {:?}; plan notes {:?}",
            at(&v, "storage disks 0 label_partitions 0 ffs_flags"),
            v.get("warnings"),
            built.notes
        );
    }
}
