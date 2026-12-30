//! FreeBSD's report (`HardenedBSD`, `GhostBSD` and `MidnightBSD` too): disks
//! from kern.disks and diskinfo, GPT or MBR read off them, GEOM labels, UFS
//! with the newfs command dumpfs -m gives for it, ZFS, and the boot blocks.

use super::{Family, Found, RawDisk, found_json, glabel, open, read_disk};
use crate::bytes::{ByteSource, OffsetSource, contains};
use crate::json::{Obj, Value};
use crate::mounts;
use crate::parttable::Table;
use crate::probe::{self, Content};
use crate::sys::Sys;
use std::path::Path;

/// GPT type of the BIOS boot partition gpart bootcode -p fills.
pub const FREEBSD_BOOT: &str = "83bd6b9d-7f41-11dc-be0b-001560b84f0f";
/// `MidnightBSD`'s own.  Its pmbr looks for this type alone, and its gptboot
/// and gptzfsboot know only `MidnightBSD`'s types, as FreeBSD's know only
/// FreeBSD's (read off the boot files of the ISO called 4.1.0, a 4.0.5 build).
pub const MIDNIGHTBSD_BOOT: &str = "85d5e45e-237c-11e1-b4b3-e89a8f7fc3a7";

/// What gpart calls the GPT type PTYPE, where that is a boot partition's of
/// this family.
pub fn boot_type(ptype: &str) -> Option<&'static str> {
    [
        (FREEBSD_BOOT, "freebsd-boot"),
        (MIDNIGHTBSD_BOOT, "mnbsd-boot"),
    ]
    .into_iter()
    .find(|(t, _)| t.eq_ignore_ascii_case(ptype))
    .map(|(_, name)| name)
}

/// Whether dump or layout V is `MidnightBSD`'s, which a FreeBSD's boot code
/// doesn't start.
pub fn is_midnightbsd(v: &Value) -> bool {
    v.str_at(&["os", "id"]) == Some("midnightbsd")
}

/// The disks kern.disks lists, but CD drives and memory disks.
pub fn disks(sys: &Sys) -> Vec<RawDisk> {
    let list = super::sysctl_disks(sys, "kern.disks");
    let mut names: Vec<&str> = list
        .split_whitespace()
        .filter(|n| !n.starts_with("cd") && !n.starts_with("md"))
        .collect();
    names.sort_by(|a, b| crate::sys::natural_cmp(a, b));
    names
        .into_iter()
        .filter_map(|n| {
            let info = super::parse_diskinfo_v(&super::diskinfo(sys, &["-v", n], n)?);
            let get = |k: &str| {
                info.iter()
                    .find(|(d, _)| d.starts_with(k))
                    .map(|(_, v)| v.clone())
                    .filter(|v| !v.is_empty())
            };
            Some(RawDisk {
                name: n.to_string(),
                path: format!("/dev/{n}"),
                size: get("mediasize in bytes")?.parse().ok()?,
                sector: get("sectorsize")
                    .and_then(|s| s.parse().ok())
                    .unwrap_or(512),
                model: get("Disk descr."),
                serial: get("Disk ident."),
            })
        })
        .collect()
}

/// vtbd0p2 for a GPT entry, vtbd0s1 for an MBR slice.
pub fn part_name(disk: &str, n: u32, t: &Table) -> String {
    match t {
        Table::Gpt { .. } => format!("{disk}p{n}"),
        Table::Mbr(_) => format!("{disk}s{n}"),
    }
}

/// What's in a boot partition (`boot_type`): gptzfsboot (which reads ZFS) or
/// gptboot (UFS).
pub fn boot_partition_kind(src: &dyn ByteSource) -> &'static str {
    let b = src.read_at(0, src.size().min(1 << 20) as usize);
    if crate::bytes::is_zero(&b) {
        "empty"
    } else if contains(&b, b"zfs") || contains(&b, b"ZFS") {
        "gptzfsboot"
    } else if contains(&b, b"BTX") {
        "gptboot"
    } else {
        "unknown"
    }
}

/// FreeBSD's MBR boot code: pmbr (in front of a GPT) or boot0 (MBR).
pub fn mbr_code_kind(code: &[u8]) -> &'static str {
    if contains(code, b"Boot loader too large") || contains(code, b"Missing boot loader") {
        "freebsd-pmbr"
    } else if contains(code, b"\r\nBoot: ") && contains(code, b"FreeBS\xc4Drive ") {
        "freebsd-boot0"
    } else {
        crate::bootcode::identify(code).kind.as_str()
    }
}

/// `tunefs -p`'s lines, "tunefs: POSIX.1e ACLs: (-a)   disabled": flag
/// and value.
pub fn parse_tunefs_p(text: &str) -> Vec<(String, String)> {
    text.lines()
        .filter_map(|l| {
            let i = l.find("(-")?;
            let flag = l[i + 1..].split(')').next()?.to_string();
            let v = l[i..].split_once(')')?.1.trim().to_string();
            Some((flag, v))
        })
        .collect()
}

/// What `tunefs -p DEV` says of DEV's UFS, for the dump: each flag and its
/// value.  FreeBSD's prints all of it on standard error (warnx) and nothing
/// on standard output, exit 0; what a release says on standard output counts
/// too.  None, with a warning, when it fails (or isn't there, or runs out of
/// time) or says nothing this reads: an empty record would look like an
/// answer, and `load` goes by the mount options for a UFS without one, or
/// says that its ACLs aren't known.
/// No warning where no command runs (--sysroot).
pub(super) fn tunefs_of(sys: &Sys, dev: &str) -> Option<Value> {
    let (out, err) = sys.run_both("tunefs", &["-p", dev]).unwrap_or_default();
    let mut o = Obj::new();
    for (k, v) in [out, err].iter().flat_map(|t| parse_tunefs_p(t)) {
        o.put(&k, v);
    }
    if o.is_empty() {
        if sys.runs_commands() {
            sys.warn(format!(
                "{dev}: `tunefs -p` gives nothing bko-holt can read: this UFS's settings aren't in the dump (whether ACLs are on, load then takes from its mount options, if it is mounted)"
            ));
        }
        return None;
    }
    Some(o.build())
}

/// `snapshots_said` of the UFS C, mounted at PLACE, when it has any.
pub(super) fn snapshots_warning(c: &Content, place: &str) -> Option<String> {
    let (_, n) = c.details.0.iter().find(|(k, _)| k == "snapshots")?;
    Some(snapshots_said(place, n.as_u64()?))
}

/// What a UFS's N snapshots, mounted at PLACE, are to a backup and to a
/// restore of it: ordinary files, each as big as all that the UFS held.
pub(super) fn snapshots_said(place: &str, n: u64) -> String {
    let what = if n == 1 {
        "a UFS snapshot".to_string()
    } else {
        format!("{n} UFS snapshots")
    };
    format!(
        "{place} has {what}. A backup reads each as an ordinary file with all that this file system held when it was made, and a restore writes it back as such a file, not as a snapshot: it takes that much more room, and may not fit. Leave them out of the backup, or delete them before it (`find -x {place} -flags +snapshot` lists them)"
    )
}

/// dumpfs -m's newfs command, with the device as DEVICE.
pub fn newfs_of(dumpfs_m: &str, dev: &str) -> Option<String> {
    let l = dumpfs_m.lines().find(|l| l.starts_with("newfs "))?;
    Some(
        l.trim()
            .strip_suffix(dev)
            .map_or_else(|| l.trim().to_string(), |s| format!("{s}DEVICE")),
    )
}

/// The partitions of a BSD disklabel (bsdlabel) in a FreeBSD MBR slice, read
/// off the slice: (letter, start, length), in bytes from the slice's start,
/// the whole-slice partition c left out.  The label is the slice's second
/// sector; its offsets are the slice's own when c starts at 0 (mkimg and
/// gpart write them so), else the disk's, made the slice's here.  FreeBSD's
/// rescue image keeps its root in such a label ("a", 16 sectors in), where a
/// probe of the slice itself doesn't reach its superblock.
pub fn bsdlabel_parts(slice: &dyn ByteSource) -> Vec<(char, u64, u64)> {
    const DISKMAGIC: u32 = 0x8256_4557;
    let Some(b) = slice.read_exact_at(512, 512) else {
        return Vec::new();
    };
    if crate::bytes::le32(&b, 0) != DISKMAGIC || crate::bytes::le32(&b, 132) != DISKMAGIC {
        return Vec::new();
    }
    // (The label's own fields: a sector size that's none (0, 512) or a
    // power of two up to 64 KiB, and sums checked, so a corrupt or crafted
    // label on any disk gives nothing rather than wrapping.)
    let secsize = match crate::bytes::le32(&b, 40) {
        0 => 512,
        n if (512..=65536).contains(&n) && n.is_power_of_two() => u64::from(n),
        _ => return Vec::new(),
    };
    let n = (crate::bytes::le16(&b, 138) as usize).min(20);
    let entry = |i: usize| {
        (
            u64::from(crate::bytes::le32(&b, 148 + 16 * i)),
            u64::from(crate::bytes::le32(&b, 148 + 16 * i + 4)),
        )
    };
    let base = if n > 2 { entry(2).1 } else { 0 };
    (0..n)
        .filter(|&i| i != 2)
        .filter_map(|i| {
            let (size, off) = entry(i);
            if size == 0 || off < base {
                return None;
            }
            let (start, len) = (
                (off - base).checked_mul(secsize)?,
                size.checked_mul(secsize)?,
            );
            (start.checked_add(len)? <= slice.size()).then_some((
                (b'a' + i as u8) as char,
                start,
                len,
            ))
        })
        .collect()
}

/// What `g_label_gpt_taste` (`sys/geom/label/g_label_gpt.c`, releng/15.0)
/// makes of a GPT name before glabel mangles it: its UTF-16 as UTF-8, a
/// byte-order mark (U+FEFF) left out and a swapped one (U+FFFE) swapping
/// the byte order of what follows; a surrogate takes the unit after it
/// whatever that is, U+FFFD unless the two are a pair.  `name` is the
/// table's name as `parttable` decoded it (UTF-16 up to the first NUL,
/// unpaired surrogates already U+FFFD), so it's exact for every name that
/// decoded without loss.
fn gpt_label_bytes(name: &str) -> Vec<u8> {
    let units: Vec<u16> = name.encode_utf16().collect();
    let mut out = Vec::with_capacity(units.len() * 3);
    let mut swapped = false;
    let unit = |u: u16, swapped: bool| u32::from(if swapped { u.swap_bytes() } else { u });
    let mut i = 0;
    while i < units.len() && units[i] != 0 {
        let mut ch = unit(units[i], swapped);
        i += 1;
        if ch & 0xf800 == 0xd800 {
            let c = if i < units.len() {
                i += 1;
                unit(units[i - 1], swapped)
            } else {
                0xfffd
            };
            ch = if ch & 0x400 == 0 && c & 0xfc00 == 0xdc00 {
                ((ch & 0x3ff) << 10) + (c & 0x3ff) + 0x10000
            } else {
                0xfffd
            };
        } else if ch == 0xfffe {
            swapped = !swapped;
            continue;
        } else if ch == 0xfeff {
            continue;
        }
        // Every ch here is a Unicode scalar value (no surrogate is left),
        // so its UTF-8 is the C's.
        if let Some(c) = char::from_u32(ch) {
            out.extend_from_slice(c.encode_utf8(&mut [0; 4]).as_bytes());
        }
    }
    out
}

/// The node GEOM's label class gives a label under /dev/
/// (`sys/geom/label/g_label.c`, releng/15.0), `dirprefix` and all (gpt/,
/// label/, ufs/): the
/// label as a C string in its 128-byte buffer, then `g_label_mangle_name`:
/// trailing and leading white space (the kernel's `isspace`: space, tab,
/// LF, VT, FF, CR) trimmed, and each byte that isn't printable ASCII, is
/// white space, '"' or '%' written as %XX (upper case).  None when GEOM makes no node of
/// it: nothing left; more than the buffer's 127 bytes mangled (the sbuf
/// overflows and the label is emptied); a name `g_label_is_name_ok`
/// refuses (starting "../", holding "/../", or whose first "/.." ends it);
/// or `dirprefix` and the name 64 bytes or more (`g_label_create`'s
/// `name[64]`).
pub fn glabel_node(dirprefix: &str, label: &[u8]) -> Option<String> {
    use std::fmt::Write as _;
    let label = &label[..label.iter().position(|&b| b == 0).unwrap_or(label.len())];
    let label = &label[..label.len().min(127)];
    let space = |b: &u8| *b == b' ' || (b'\t'..=b'\r').contains(b);
    let end = label.iter().rposition(|b| !space(b))? + 1;
    let start = label.iter().position(|b| !space(b))?;
    let mut name = String::with_capacity(end - start);
    for &b in &label[start..end] {
        if !(0x21..=0x7e).contains(&b) || b == b'"' || b == b'%' {
            let _ = write!(name, "%{b:02X}");
        } else {
            name.push(b as char);
        }
    }
    let refused = name.len() > 127
        || name.starts_with("../")
        || name.contains("/../")
        || name.find("/..").is_some_and(|i| i + 3 == name.len());
    let node = format!("{dirprefix}{name}");
    (!refused && node.len() < 64).then_some(node)
}

/// The /dev/gpt/ node of a GPT name, without /dev/: gpt/my%20disk for
/// `my disk`; None for a name GEOM makes no node of (`glabel_node`).
pub fn gpt_node(name: &str) -> Option<String> {
    glabel_node("gpt/", &gpt_label_bytes(name))
}

/// The names one driver's disks have beside their own, as (own, other):
/// FreeBSD 14 and later call an NVMe disk nda0 and make /dev/nvd0, its name
/// in older releases, a link to it; an fstab from then still has that one.
/// The unit's number is the same (`disk_add_alias`).
const ALIASES: [(&str, &str); 2] = [("nda", "nvd"), ("sdda", "mmcsd")];

/// NAME, one of the kernel's other names for a disk or a partition of it
/// (nvd0p2), by the disk's own (nda0p2); None for any other name.
pub(crate) fn own_name(name: &str) -> Option<String> {
    ALIASES.iter().find_map(|(own, other)| {
        let rest = name.strip_prefix(other)?;
        rest.starts_with(|c: char| c.is_ascii_digit())
            .then(|| format!("{own}{rest}"))
    })
}

/// The device spec SPEC by its disk's own name, where /dev has the other one
/// as a link to it: /dev/nda0p2 for /dev/nvd0p2 (.eli too); the provider by
/// its own name, for the label of what is inside GELI or on a whole disk
/// (`geom::labelled`); else SPEC.
pub(super) fn real_spec(sys: &Sys, spec: &str) -> String {
    if let Some(on) = super::geom::labelled(sys, spec) {
        return on;
    }
    let (dev, eli) = spec
        .strip_suffix(".eli")
        .map_or((spec, ""), |d| (d, ".eli"));
    let own = dev.strip_prefix("/dev/").and_then(own_name);
    match own.filter(|own| sys.readlink(dev).as_ref() == Some(own)) {
        Some(own) => format!("/dev/{own}{eli}"),
        None => spec.to_string(),
    }
}

/// The directories of /dev that GEOM puts a file system's own label in, and
/// the types of the file systems whose label it is.
const FS_LABELS: [(&str, &[&str]); 3] = [
    ("ufs/", &["ufs"]),
    ("msdosfs/", &["vfat", "msdos"]),
    ("ext2fs/", &["ext2", "ext3", "ext4"]),
];

/// The partition a device spec names: /dev/vtbd0p2, /dev/gpt/LABEL,
/// /dev/gptid/UUID, /dev/label/NAME (glabel), /dev/ufsid/ID, /dev/ufs/LABEL
/// (`FS_LABELS`), /dev/diskid/DISK-SERIALp2;
/// and `DragonFly`'s /dev/part-by-label/NAME.LETTER, the partition LETTER of
/// the slice whose disklabel64 is named NAME.  Each disk's list of names
/// holds its GEOM labels (FreeBSD) or its slices' disklabel64 names
/// (`DragonFly`), as (partition, name).
pub fn resolve(
    spec: &str,
    disks: &[(RawDisk, Vec<Found>, Vec<(String, String)>)],
) -> Option<String> {
    // A GELI provider (/dev/X.eli, onetime swap's too): X's partition.
    if let Some(x) = spec.strip_suffix(".eli") {
        return resolve(x, disks);
    }
    let s = spec.strip_prefix("/dev/")?;
    let parts = || {
        disks
            .iter()
            .flat_map(|(_, f, g)| f.iter().map(move |p| (p, g)))
    };
    let pj = |p: &Found, k: &str| {
        p.json
            .0
            .iter()
            .find(|(key, _)| key == k)
            .and_then(|(_, v)| v.as_str().map(str::to_string))
    };
    if let Some(l) = s.strip_prefix("part-by-label/") {
        let (name, letter) = l.rsplit_once('.')?;
        if letter.len() != 1 || !letter.bytes().all(|c| c.is_ascii_lowercase()) {
            return None;
        }
        return parts()
            .find(|(p, g)| g.iter().any(|(n, gl)| *n == p.name && gl == name))
            .map(|(p, _)| format!("{}{letter}", p.name));
    }
    if s.starts_with("gpt/") {
        return parts()
            .find(|(p, _)| pj(p, "partlabel").and_then(|n| gpt_node(&n)).as_deref() == Some(s))
            .map(|(p, _)| p.name.clone());
    }
    if let Some(u) = s.strip_prefix("gptid/") {
        return parts()
            .find(|(p, _)| pj(p, "uuid").is_some_and(|x| x.eq_ignore_ascii_case(u)))
            .map(|(p, _)| p.name.clone());
    }
    if s.starts_with("label/") {
        // (A whole disk's too.)
        return disks
            .iter()
            .flat_map(|(_, _, g)| g)
            .find(|(_, gl)| glabel_node("label/", gl.as_bytes()).as_deref() == Some(s))
            .map(|(n, _)| n.clone());
    }
    if let Some(u) = s.strip_prefix("ufsid/") {
        return parts()
            .find(|(p, _)| p.contents.first().and_then(|c| c.uuid.as_deref()) == Some(u))
            .map(|(p, _)| p.name.clone());
    }
    // A disk by its serial number, or a partition of it.
    if s.starts_with("diskid/") {
        return disks.iter().find_map(|(d, found, _)| {
            let node = glabel_node("diskid/DISK-", d.serial.as_deref()?.as_bytes())?;
            let name = format!("{}{}", d.name, s.strip_prefix(&node)?);
            (name == d.name || found.iter().any(|p| p.name == name)).then_some(name)
        });
    }
    // A file system's own label (glabel(8)): ufs/, msdosfs/ and ext2fs/.
    if let Some((dir, kinds)) = FS_LABELS.iter().find(|(d, _)| s.starts_with(d)) {
        return parts()
            .find(|(p, _)| {
                p.contents
                    .first()
                    .filter(|c| kinds.contains(&c.kind.as_str()))
                    .and_then(|c| {
                        // (A FAT's: its boot sector's first, as
                        // g_label_msdosfs.c takes it.)
                        let boot = c.details.0.iter().find(|(k, _)| k == "boot_sector_label");
                        let boot = boot.and_then(|(_, v)| v.as_str());
                        boot.or(c.label.as_deref())
                    })
                    .and_then(|l| glabel_node(dir, l.as_bytes()))
                    .as_deref()
                    == Some(s)
            })
            .map(|(p, _)| p.name.clone());
    }
    if disks.iter().any(|(d, _, _)| d.name == s) || parts().any(|(p, _)| p.name == s) {
        return Some(s.to_string());
    }
    None
}

/// The device of the layout that DEV, a name GEOM gives one beside its own
/// (without /dev/), is: gpt/LABEL, gptid/UUID, label/NAME (glabel),
/// diskid/DISK-SERIAL with what follows it for a partition, each a GELI
/// provider's too with .eli; and X.nop (gnop) is X, as gnop keeps nothing on
/// the disk.  `zpool status` names a pool's devices so where the pool was
/// made or last imported by them.  None where no device has the name, or two
/// have it.
pub(crate) fn layout_dev(layout: &crate::load::layout::Layout, dev: &str) -> Option<String> {
    let here = |n: String| layout.device(&n).is_some().then_some(n);
    if let Some(x) = dev.strip_suffix(".eli") {
        return here(format!("{}.eli", layout_dev(layout, x)?));
    }
    if let Some(x) = dev.strip_suffix(".nop") {
        return here(x.to_string()).or_else(|| layout_dev(layout, x));
    }
    let disks = layout.arr(&["storage", "disks"]);
    let mut found: Vec<String> = Vec::new();
    if dev.starts_with("diskid/") {
        for d in disks {
            let node = d.get_str("serial").and_then(|x| glabel_node("diskid/", format!("DISK-{x}").as_bytes()));
            let rest = node.and_then(|n| dev.strip_prefix(&n).map(str::to_string));
            found.extend(rest.zip(d.get_str("name")).and_then(|(r, n)| here(format!("{n}{r}"))));
        }
    } else {
        let (class, _) = dev.split_once('/')?;
        for p in disks.iter().flat_map(|d| std::iter::once(d).chain(d.arr_at(&["partitions"]))) {
            let node = match class {
                "gpt" => p.get_str("partlabel").and_then(gpt_node),
                "gptid" => p.get_str("uuid").map(|u| format!("gptid/{}", u.to_ascii_lowercase())),
                "label" => p.get_str("glabel").and_then(|l| glabel_node("label/", l.as_bytes())),
                _ => None,
            };
            if node.as_deref() == Some(dev) {
                found.extend(p.get_str("name").map(str::to_string));
            }
        }
    }
    match &found[..] {
        [one] => Some(one.clone()),
        _ => None,
    }
}

/// The disks a FreeBSD dump keeps for --only-disk ONLY and --exclude-disk
/// EXCLUDE: as Linux's (`crate::report::choose_disks`), of the disks
/// kern.disks lists, named by kernel name, /dev path or serial (diskinfo's
/// ident).
///
/// # Errors
///
/// As Linux's: a spec that names no disk here, or a disk left out that
/// the system needs, and why.
pub fn choose_disks(sys: &Sys, only: &[String], exclude: &[String]) -> Result<(Vec<String>, Vec<String>), String> {
    let all = disks(sys);
    let here: Vec<crate::disksel::Here<'_>> = all
        .iter()
        .map(|d| crate::disksel::Here {
            name: &d.name,
            serials: d.serial.iter().cloned().collect(),
            parts: Vec::new(),
        })
        .collect();
    let (only, exclude) = crate::disksel::resolve_lists(sys, only, exclude, &here)?;
    let names: Vec<String> = all.iter().map(|d| d.name.clone()).collect();
    let kept = crate::disksel::choose(&only, &exclude, &names, |d, swap| {
        needed_by_system(sys, d, swap)
    })?;
    Ok((kept, exclude))
}

/// The GEOM tree as `sysctl kern.geom.conftxt` prints it: every provider
/// (ada0p4, ada0p4.eli, gpt/zfs0, diskid/DISK-X, mirror/gm0, mirror/gm0p2,
/// raid/r0) with the whole disks (DISK class) it stands on.  conftxt prints
/// each disk's providers under it, a depth first, so a mirror or a RAID
/// over two disks is printed under each.
pub fn geom_disks(conftxt: &str) -> Vec<(String, Vec<String>)> {
    let mut out: Vec<(String, Vec<String>)> = Vec::new();
    let mut root: Option<String> = None;
    for l in conftxt.lines() {
        let w: Vec<&str> = l.split_whitespace().collect();
        let (Some(depth), Some(class), Some(name)) = (w.first(), w.get(1), w.get(2)) else {
            continue;
        };
        if *depth == "0" {
            root = (*class == "DISK").then(|| (*name).to_string());
        }
        let Some(r) = &root else { continue };
        match out.iter_mut().find(|(n, _)| n == name) {
            Some((_, ds)) if !ds.contains(r) => ds.push(r.clone()),
            Some(_) => {}
            None => out.push(((*name).to_string(), vec![r.clone()])),
        }
    }
    out
}

/// The provider that the GEOM label NAME (gpt/zfs0, label/tank, diskid/DISK-Xp3;
/// with .eli, the GELI on it) is another name of, in the tree
/// `kern.geom.conftxt` prints: the first above it that is no label.
pub(crate) fn under_label(conftxt: &str, name: &str) -> Option<String> {
    let (bare, eli) = name.strip_suffix(".eli").map_or((name, ""), |n| (n, ".eli"));
    let mut above: Vec<(usize, &str, &str)> = Vec::new();
    for l in conftxt.lines() {
        let mut w = l.split_whitespace();
        let (Some(depth), Some(class), Some(n)) = (w.next().and_then(|d| d.parse().ok()), w.next(), w.next()) else {
            continue;
        };
        above.retain(|(d, ..)| *d < depth);
        if n == bare && class == "LABEL" {
            let (.., on) = above.iter().rev().find(|(_, c, _)| *c != "LABEL")?;
            return Some(format!("{on}{eli}"));
        }
        above.push((depth, class, n));
    }
    None
}

/// What `kern.geom.conftxt` (CONFTXT) shows on the whole disk DISK that keeps
/// it, or a partition of it, open for writing while it is there, so that
/// nothing else can write the disk: each GEOM provider, with the command that
/// lets go of it.  An old disk's gmirror comes up by itself where the kernel
/// has `geom_mirror`, and again as soon as something has written the disk, so
/// a stop alone doesn't last: its own metadata goes too, from this disk only; the others are attached by hand.  (gconcat and gstripe
/// open their disks only while something uses theirs.)
pub fn geom_holders(conftxt: &str, disk: &str) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    let mut here = false;
    // The provider at each depth, for the one a class stands on.
    let mut above: Vec<&str> = Vec::new();
    for l in conftxt.lines() {
        let w: Vec<&str> = l.split_whitespace().collect();
        let (Some(depth), Some(class), Some(name)) = (w.first(), w.get(1), w.get(2)) else {
            continue;
        };
        let Ok(deep) = depth.parse::<usize>() else {
            continue;
        };
        above.truncate(deep);
        let on = above.last().copied().unwrap_or(disk);
        above.push(name);
        if *depth == "0" {
            here = *class == "DISK" && *name == disk;
            continue;
        }
        let short = name.rsplit('/').next().unwrap_or(name);
        let stop = match *class {
            "ELI" => format!("geli detach {name}"),
            "MIRROR" => format!("gmirror stop {short}; gmirror clear {on}"),
            "RAID3" => format!("graid3 stop {short}; graid3 clear {on}"),
            "RAID" => format!("graid stop {short}"),
            "JOURNAL" => format!("gjournal stop {name}; gjournal clear {on}"),
            _ => continue,
        };
        if here && !out.iter().any(|(n, _)| n == name) {
            out.push(((*name).to_string(), stop));
        }
    }
    out
}

/// A disk as `resolve` takes it: the disk, its partitions, its GEOM
/// labels.
type ReadDisk = (RawDisk, Vec<Found>, Vec<(String, String)>);

/// NAMES's disks, each read for `resolve` (an unreadable one with no
/// partitions).
fn read_named(sys: &Sys, names: &[String]) -> Vec<ReadDisk> {
    let mut seen: Vec<ReadDisk> = Vec::new();
    for d in disks(sys).into_iter().filter(|d| names.contains(&d.name)) {
        let Some(src) = open(sys, &d) else {
            seen.push((d, Vec::new(), Vec::new()));
            continue;
        };
        let name = d.name.clone();
        let (_, found) = read_disk(&src, &d, &|n, t| part_name(&name, n, t));
        let mut labels = Vec::new();
        for f in &found {
            if let Some(l) = glabel(&OffsetSource {
                inner: &src,
                start: f.start,
                len: f.size,
            }) {
                labels.push((f.name.clone(), l));
            }
        }
        seen.push((d, found, labels));
    }
    seen
}

/// Why the running FreeBSD system needs each of NAMES (whole disks), as
/// Linux's `crate::report::needed_by_system` says it: a file system mounted
/// at a `system_mount` stands on it (through partitions, GEOM labels, GELI,
/// gmirror, graid, diskid: the GEOM tree, else the disk's own labels), or
/// is a dataset of an imported pool with a vdev there (`zpool status -P`,
/// each vdev through the GEOM tree); with SWAP, active swap is there.
pub fn needed_by_system(sys: &Sys, names: &[String], swap: bool) -> Vec<(String, String)> {
    if names.is_empty() {
        return Vec::new();
    }
    let seen = read_named(sys, names);
    // No answer isn't "not needed": then the system may need every one.
    let any = |why: &str| names.iter().map(|n| (n.clone(), why.to_string())).collect();
    let Some(conftxt) = sys.ask("sysctl", &["-n", "kern.geom.conftxt"]) else {
        return any("`sysctl -n kern.geom.conftxt` doesn't say what stands on it");
    };
    let geom = geom_disks(&conftxt);
    // The disks among NAMES a device spec stands on, with the provider
    // that says so.
    let under = |spec: &str| -> Vec<(String, String)> {
        let spec = &real_spec(sys, spec);
        let p = spec.strip_prefix("/dev/").unwrap_or(spec);
        let mut v: Vec<(String, String)> = geom
            .iter()
            .filter(|(n, _)| n == p)
            .flat_map(|(_, ds)| ds.iter())
            .filter(|d| names.contains(d))
            .map(|d| (d.clone(), p.to_string()))
            .collect();
        for s in &seen {
            if v.iter().any(|(d, _)| *d == s.0.name) {
                continue;
            }
            if let Some(part) = resolve(spec, std::slice::from_ref(s)) {
                v.push((s.0.name.clone(), part));
            }
        }
        v
    };
    let mut out: Vec<(String, String)> = Vec::new();
    let mut add = |d: String, why: String| {
        if !out.iter().any(|(x, _)| *x == d) {
            out.push((d, why));
        }
    };
    let Some(mount_list) = sys.ask("mount", &["-p"]).map(|t| mounts::parse_mount_p(&t)) else {
        return any("`mount -p` doesn't say what is mounted on it");
    };
    let mut pools: Option<Vec<(String, Vec<String>)>> = None;
    for m in mount_list
        .iter()
        .filter(|m| crate::report::system_mount(&m.file))
    {
        if m.vfstype == "zfs" {
            let pool = m.spec.split('/').next().unwrap_or_default();
            if pools.is_none() {
                let Some(t) = sys.ask("zpool", &["status", "-P"]) else {
                    return any(&format!(
                        "`zpool status -P` doesn't say where ZFS pool {pool} is, which has {}",
                        m.file
                    ));
                };
                pools = Some(crate::load::target::parse_zpool_status(&t));
            }
            for vdev in pools
                .iter()
                .flatten()
                .filter(|(n, _)| n == pool)
                .flat_map(|(_, v)| v.iter())
            {
                for (d, _) in under(vdev) {
                    add(
                        d,
                        format!("{} is on ZFS pool {pool}, which has its vdev {vdev} there", m.file),
                    );
                }
            }
        } else {
            for (d, p) in under(&m.spec) {
                add(d, format!("{} is mounted from {p}", m.file));
            }
        }
    }
    if swap {
        let Some(list) = super::swapctl(Family::FreeBsd, sys) else {
            return any("`swapctl -l` doesn't say what swap is on it");
        };
        for l in list.lines().skip(1) {
            let Some(f) = l.split_whitespace().next() else {
                continue;
            };
            for (d, p) in under(f) {
                add(d, format!("swap on {p} is active"));
            }
        }
    }
    out
}

/// Whether the pool imported as POOL stands on a disk of ONLY, those of the
/// dump, by STATUS (`zpool status -P`) and the GEOM tree: so also one inside
/// GELI, which the disks' own labels don't show.  Its data devices alone
/// say so: with only a log or the like there, it is another disk's pool.  A
/// disk of neither ONLY nor SEEN (diskinfo has no answer) is no disk of the
/// dump.  Some(false) for a pool that isn't imported; None when it can't be
/// told.
fn on_kept_disk(
    sys: &Sys,
    pool: &str,
    status: Option<&str>,
    seen: &[ReadDisk],
    only: &[String],
) -> Option<bool> {
    let mut aux = false;
    let lines: Vec<&str> = status?
        .lines()
        .filter(|l| {
            match l.trim() {
                "logs" | "special" | "dedup" | "cache" | "spares" => aux = true,
                t if t.starts_with("pool:") => aux = false,
                _ => {}
            }
            !aux
        })
        .collect();
    let pools = crate::load::target::parse_zpool_status(&lines.join("\n"));
    let Some((_, vdevs)) = pools.into_iter().find(|(n, _)| n == pool) else {
        return Some(false);
    };
    let on = disks_of(sys, &vdevs, seen);
    (!on.is_empty()).then(|| on.iter().any(|d| only.contains(d)))
}

/// The disks VDEVS (`zpool status -P`'s paths) stand on, by the GEOM tree,
/// else by the labels of SEEN.
fn disks_of(sys: &Sys, vdevs: &[String], seen: &[ReadDisk]) -> Vec<String> {
    let geom = geom_disks(&sys.ask("sysctl", &["-n", "kern.geom.conftxt"]).unwrap_or_default());
    let mut on: Vec<String> = Vec::new();
    for v in vdevs {
        let v = &real_spec(sys, v);
        let p = v.strip_prefix("/dev/").unwrap_or(v);
        match geom.iter().find(|(n, _)| n == p) {
            Some((_, disks)) => on.extend(disks.iter().cloned()),
            None => on.extend(
                seen.iter()
                    .filter(|d| resolve(v, std::slice::from_ref(*d)).is_some())
                    .map(|d| d.0.name.clone()),
            ),
        }
    }
    on
}

/// Whether a mount of OVER (its source, type and place), made after one of UNDER (its
/// source and place), hides what is on that.  Not a unionfs, which shows what it
/// covers, nor the same source again, nor a nullfs of UNDER's own place on it.
pub(crate) fn covers(over: (&str, &str, &str), under: (&str, &str)) -> bool {
    let ((source, ty, at), (of, below)) = (over, under);
    let itself = ty == "nullfs" && Path::new(source) == Path::new(below) && Path::new(at) == Path::new(below);
    !at.is_empty() && Path::new(below).starts_with(at) && source != of && ty != "unionfs" && !itself
}

/// Whether a later one of MOUNTS (a dump's `storage.mounts`) `covers` the one at I.
pub(crate) fn is_covered(mounts: &[Value], i: usize) -> bool {
    fn is<'a>(m: &'a Value, k: &str) -> &'a str {
        m.get_str(k).unwrap_or_default()
    }
    let (of, at) = (is(&mounts[i], "source"), is(&mounts[i], "target"));
    let over = |m: &Value| covers((is(m, "source"), is(m, "fstype"), is(m, "target")), (of, at));
    !at.is_empty() && mounts[i + 1..].iter().any(over)
}

/// The disks' and pools' mounts of MOUNTS (`storage.mounts`, in `mount -p`'s
/// order, the oldest first) that a later one hides, mounted at the same place
/// or on a directory above it, each with the one that hides it: load doesn't mount
/// these for the restore.  (One under a nullfs it does, and what the backup has there
/// goes into it: `is_covered` says that no backup has its own files.)
pub(crate) fn hidden_mounts(mounts: &[Value]) -> Vec<(&Value, &Value)> {
    let ty = |m: &Value| m.get_str("fstype").unwrap_or_default().to_string();
    let mut out = Vec::new();
    // From the last: the last mount at each path so far.
    let mut later: std::collections::HashMap<&str, usize> = std::collections::HashMap::new();
    for (i, m) in mounts.iter().enumerate().rev() {
        let (ty, source) = (ty(m), m.get_str("source").unwrap_or_default());
        let t = m.get_str("target").unwrap_or_default().trim_end_matches('/');
        if t.is_empty() {
            continue;
        }
        if matches!(ty.as_str(), "zfs" | "ufs" | "msdosfs" | "ext2fs") && !source.contains('@') {
            let above = std::iter::successors(Some(t), |p| p.rsplit_once('/').map(|(up, _)| up));
            let by = above.filter_map(|p| later.get(p)).max();
            out.extend(by.map(|x| (m, &mounts[*x])));
        }
        if !matches!(ty.as_str(), "nullfs" | "unionfs") {
            later.entry(t).or_insert(i);
        }
    }
    out.reverse();
    out
}

/// What the dump warns, and load says, of one of `hidden_mounts`.
pub(crate) fn hidden_text((m, by): (&Value, &Value)) -> String {
    let g = |v: &Value, k: &str| v.get_str(k).unwrap_or_default().to_string();
    format!(
        "{}, mounted at {}, was hidden when the dump was made by {}, mounted at {} after it: the backup has none of its files, and a restore makes it empty (to have them, unmount what hides it, then dump and back up again)",
        g(m, "source"),
        g(m, "target"),
        g(by, "source"),
        g(by, "target")
    )
}

impl crate::load::commands::Builder<'_> {
    /// `FreeBSD`: the notes on the UFS and FAT file systems that another mount hid
    /// (`hidden_mounts`), but one that is made again on a disk, which has a note of
    /// its own (`bsd_unmounted_note`), a dataset (load/zfslost.rs has those) and a
    /// ZFS volume (`zvol_ufs_said`).
    pub(crate) fn hidden_disks_note(&mut self) {
        if self.fam != Some(super::Family::FreeBsd) {
            return;
        }
        let mounts = self.mounts_here();
        let noted = |m: &Value| m.get_str("device").is_some_and(|d| self.not_restored(d));
        let hidden = hidden_mounts(&mounts).into_iter();
        let zfs = |m: &Value| m.get_str("fstype") == Some("zfs") || m.get_str("source").is_some_and(|x| self.zvol_ufs(x).is_some());
        let hidden = hidden.filter(|(m, _)| !zfs(m) && !noted(m));
        let said: Vec<String> = hidden.map(hidden_text).collect();
        self.notes.extend(said);
    }
}

/// The ZFS volume that SPEC is, by /dev/zvol/VOLUME or by the label or the ID
/// of the UFS on it (`glabel status`: `sysctl kern.geom.conftxt` has those of
/// the disks and memory disks alone).
pub(super) fn volume_of(sys: &Sys, spec: &str) -> Option<String> {
    if let Some(n) = spec.strip_prefix("/dev/zvol/") {
        return Some(n.to_string());
    }
    let label = spec.strip_prefix("/dev/").filter(|n| n.starts_with("ufs/") || n.starts_with("ufsid/"))?;
    let on = sys.run("glabel", &["status", "-s"])?.lines().find_map(|l| {
        let mut w = l.split_whitespace();
        (w.next() == Some(label)).then(|| w.nth(1)?.strip_prefix("zvol/").map(str::to_string)).flatten()
    });
    on
}

/// Gives each ZFS volume of ZFS that a line of LINES, the mounts and fstab,
/// has as a UFS, by /dev/zvol/VOLUME or by the UFS's label or ID
/// (/dev/ufs/NAME, /dev/ufsid/ID), its `ufs`: the `newfs` that makes it again
/// and its `tunefs` settings, as a partition's, those `names`, and the ID.
fn add_zvol_ufs<'e>(sys: &Sys, zfs: &mut Value, lines: impl Iterator<Item = &'e mounts::FstabEntry>) {
    let vols: Vec<(String, Option<&str>)> = lines
        .filter(|m| m.vfstype == "ufs")
        .filter_map(|m| {
            let own = m.spec.starts_with("/dev/zvol/");
            Some((volume_of(sys, &m.spec)?, (!own).then_some(m.spec.as_str())))
        })
        .collect();
    let list = zfs.at_mut(&["tools", "datasets"]).and_then(Value::as_array_mut);
    for d in list.into_iter().flatten() {
        let Some(name) = d.get_str("name").filter(|n| vols.iter().any(|(v, _)| v == n)) else {
            continue;
        };
        let mut names: Vec<&str> = vols.iter().filter(|(v, _)| v == name).filter_map(|(_, n)| *n).collect();
        names.sort_unstable();
        names.dedup();
        let id = names.iter().find_map(|n| n.strip_prefix("/dev/ufsid/"));
        let dev = format!("/dev/zvol/{name}");
        let newfs = sys.run("dumpfs", &["-m", &dev]).and_then(|t| newfs_of(&t, &dev));
        if let Some(newfs) = newfs {
            let mut ufs = Obj::new().set("newfs", newfs).set("tunefs", tunefs_of(sys, &dev));
            if !names.is_empty() {
                ufs = ufs.set("names", names.clone());
            }
            if let Some(id) = id {
                ufs = ufs.set("content", Obj::new().set("uuid", id));
            }
            d.put("ufs", ufs);
        }
    }
}

/// Warns of each imported pool of the dump (its OS and STORAGE) with a vdev
/// on a disk of LEFT_OUT that load refuses the dump for, as it has no such
/// device (`unknown_vdevs`, load's own check).  And of what else load
/// refuses of a pool's devices, or makes the pool without: said now, while
/// the pool can still be put right, not when its disks are all that is lost.
fn warn_split_pools(sys: &Sys, os: Value, storage: Value, seen: &[ReadDisk], left_out: &[String]) {
    let v = Obj::new()
        .set("format", crate::report::FORMAT)
        .set("schema", crate::report::SCHEMA)
        .set("os", os)
        .set("storage", storage);
    let Ok(l) = crate::load::layout::Layout::from_json(v.build()) else {
        return;
    };
    for p in l.v.arr_at(&["storage", "zfs", "tools", "imported_pools"]) {
        let (mut vdevs, mut disks) = (Vec::new(), Vec::new());
        for w in crate::load::commands::made_without(&l, p) {
            sys.warn(w);
        }
        let mut refused = crate::load::commands::vdev_refusals(&l, p);
        for x in crate::load::commands::unknown_vdevs(&l, p) {
            let mut on = disks_of(sys, std::slice::from_ref(&x), seen);
            on.retain(|d| left_out.contains(d));
            if !on.is_empty() {
                refused.retain(|r| !r.contains(&x));
                vdevs.push(x);
            }
            disks.extend(on);
        }
        if !refused.is_empty() {
            let n = p.get_str("name").unwrap_or("?");
            sys.warn_refused(format!("ZFS: bko-holt load refuses this layout, before it erases anything, for its pool {n}: {}.  Where a device is missing, replace it (`zpool replace {n}`) or, a log, remove it (`zpool remove {n}`); then dump and back up again.  Or, if the system can do without the pool, export it (`zpool export {n}`) and dump and back up without its disks (--exclude-disk)", refused.join("; ")), None);
        }
        if vdevs.is_empty() {
            continue;
        }
        disks.sort();
        disks.dedup();
        let (n, disks) = (p.get_str("name").unwrap_or("?"), disks.join(" and "));
        sys.warn_refused(format!("ZFS: the pool {n} is in this dump, but its {} is on {disks}, left out of this dump: bko-holt load refuses this layout; dump with {disks} too, or, if the system can do without the pool, export it (`zpool export {n}`) and leave out every disk it is on (it isn't in the backup then); then back up again", vdevs.join(", ")), None);
    }
}

pub fn report(
    sys: &Sys,
    fam: Family,
    os: Option<&crate::osrel::OsRelease>,
    generated: &str,
) -> Value {
    report_only(sys, fam, os, generated, &[])
}

/// The ZFS pools of these disks' partitions and whole-disk contents, by
/// the name their vdev labels give.
fn label_pools<'a>(contents: impl Iterator<Item = &'a Content>) -> Vec<String> {
    let mut v: Vec<String> = contents
        .filter(|c| c.kind == "zfs_member")
        .filter_map(|c| c.extra.as_ref()?.get("name")?.as_str().map(str::to_string))
        .collect();
    v.sort();
    v.dedup();
    v
}

/// Whether ZFS dataset (or pool) `name` is in one of `pools`.
pub(crate) fn in_pools(name: &str, pools: &[String]) -> bool {
    pools.iter().any(|p| {
        name == p
            || name
                .strip_prefix(p.as_str())
                .is_some_and(|r| r.starts_with('/'))
    })
}

/// The zfs section without the pools in `pools` (--only-disk's, of the
/// disks left out): their zpool.cache entries, imported pools and datasets.
/// (`zfs_section`, given them, says nothing of them either.)  Its label
/// pools are the chosen disks' own, also one with such a name inside GELI.
pub fn drop_pools(mut zfs: Value, pools: &[String]) -> Value {
    if pools.is_empty() {
        return zfs;
    }
    let named = |v: &Value| {
        v.get("name")
            .and_then(Value::as_str)
            .is_some_and(|n| in_pools(n, pools))
    };
    let Value::Obj(o) = &mut zfs else {
        return zfs;
    };
    for (k, v) in o.iter_mut() {
        match (k.as_str(), v) {
            ("zpool_cache", Value::Obj(c)) => c.retain(|(n, _)| !in_pools(n, pools)),
            ("tools", Value::Obj(t)) => {
                for (k, v) in t.iter_mut() {
                    if let ("imported_pools" | "datasets", Value::Arr(a)) = (k.as_str(), v) {
                        a.retain(|p| !named(p));
                    }
                }
            }
            _ => {}
        }
    }
    zfs
}

/// `report`, leaving out every whole disk not in `only` (--only-disk; none
/// when it's empty): its entry, its GEOM labels, the mounts, fstab entries
/// and swaps on it (and the mounts below those, nullfs ones from there
/// too), and the ZFS pools only it holds.  The disks left out are still
/// read, to tell which mounts are theirs.
pub fn report_only(
    sys: &Sys,
    fam: Family,
    os: Option<&crate::osrel::OsRelease>,
    generated: &str,
    only: &[String],
) -> Value {
    let hostname = sys
        .run("sysctl", &["-n", "kern.hostname"])
        .map(|s| s.trim().to_string());
    let firmware = match sys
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
    };
    // Each disk with its partitions and their GEOM labels.
    let mut seen: Vec<(RawDisk, Vec<Found>, Vec<(String, String)>)> = Vec::new();
    let mut tables: Vec<Option<Table>> = Vec::new();
    let mut whole: Vec<Vec<Content>> = Vec::new();
    let all = disks(sys);
    let left_out: Vec<String> = all
        .iter()
        .filter(|d| !only.is_empty() && !only.contains(&d.name))
        .map(|d| d.name.clone())
        .collect();
    for d in all {
        let Some(src) = open(sys, &d) else {
            if !left_out.contains(&d.name) {
                sys.warn(format!("{}: can't read the disk", d.path));
            }
            tables.push(None);
            whole.push(Vec::new());
            seen.push((d, Vec::new(), Vec::new()));
            continue;
        };
        let name = d.name.clone();
        let (table, mut found) = read_disk(&src, &d, &|n, t| part_name(&name, n, t));
        let mut labels = Vec::new();
        for f in &mut found {
            let mut part = OffsetSource {
                inner: &src,
                start: f.start,
                len: f.size,
            };
            if let Some(l) = glabel(&part) {
                labels.push((f.name.clone(), l));
                // What is on the label ends before the label's own sector:
                // GELI has its metadata in the last one there.
                if f.contents.is_empty() {
                    part.len = part.len.saturating_sub(d.sector);
                    f.contents = probe::probe_all(&part);
                }
            }
        }
        if let (None, Some(l)) = (&table, glabel(&src)) {
            labels.push((d.name.clone(), l));
        }
        whole.push(if table.is_none() {
            probe::probe_all(&src)
        } else {
            Vec::new()
        });
        if !left_out.contains(&d.name) {
            sys.warn_unread(&d.path, &src);
        }
        tables.push(table);
        seen.push((d, found, labels));
    }
    let mount_list = mounts::parse_mount_p(&super::listed(sys, "mount", &["-p"], super::NO_MOUNTS));
    // The partition a mount, an fstab line or a swap is on.
    let device = |spec: &str| resolve(&real_spec(sys, spec), &seen);
    // What --only-disk leaves out: the devices (disks and partitions) of
    // the disks not chosen, the pools only they hold, and the mounts of
    // those, with what's mounted below them or nullfs-mounted from there.
    let out_devs: Vec<String> = seen
        .iter()
        .filter(|(d, _, _)| left_out.contains(&d.name))
        .flat_map(|(d, f, _)| {
            std::iter::once(d.name.clone()).chain(f.iter().map(|p| p.name.clone()))
        })
        .collect();
    let on_out = |spec: &str| device(spec).is_some_and(|n| out_devs.contains(&n));
    let kept_pools = label_pools(
        seen.iter()
            .enumerate()
            .filter(|(_, (d, _, _))| !left_out.contains(&d.name))
            .flat_map(|(i, (_, f, _))| {
                f.iter()
                    .flat_map(|p| p.contents.iter())
                    .chain(whole[i].iter())
            }),
    );
    let mut out_pools: Vec<String> = label_pools(
        seen.iter()
            .enumerate()
            .filter(|(_, (d, _, _))| left_out.contains(&d.name))
            .flat_map(|(i, (_, f, _))| {
                f.iter()
                    .flat_map(|p| p.contents.iter())
                    .chain(whole[i].iter())
            }),
    )
    .into_iter()
    .filter(|p| !kept_pools.contains(p))
    .collect();
    // The pool imported under such a name may be another one, on a chosen
    // disk inside GELI: it stays.
    let mut elsewhere: Vec<String> = Vec::new();
    if !out_pools.is_empty() {
        let status = sys.ask("zpool", &["status", "-P"]);
        out_pools.retain(|p| {
            let mounted = |m: &mounts::FstabEntry| m.vfstype == "zfs" && in_pools(&m.spec, std::slice::from_ref(p));
            match on_kept_disk(sys, p, status.as_deref(), &seen, only) {
                Some(kept) => !kept,
                None if mount_list.iter().any(mounted) => {
                    sys.warn(format!("ZFS: a disk left out has the labels of a pool {p}, and `zpool status -P` doesn't say whether the pool {p} that is mounted here is that one or another on the disks of this dump: the dump keeps it and its mounts; if it is on the disk left out, export it (`zpool export {p}`), then dump and back up again"));
                    false
                }
                None => true,
            }
        });
        // Those left out that are imported.
        elsewhere = crate::load::target::parse_zpool_status(status.as_deref().unwrap_or_default())
            .into_iter()
            .map(|(n, _)| n)
            .filter(|n| out_pools.contains(n))
            .collect();
    }
    let under = |path: &str, top: &str| {
        path == top
            || path
                .strip_prefix(top)
                .is_some_and(|r| top == "/" || r.starts_with('/'))
    };
    let mut gone: Vec<String> = mount_list
        .iter()
        .filter(|m| on_out(&m.spec) || (m.vfstype == "zfs" && in_pools(&m.spec, &out_pools)))
        .map(|m| m.file.clone())
        .filter(|f| f != "/")
        .collect();
    // (nullfs from below a mount left out, and mounts below those, until
    // there are no more.)
    loop {
        let more: Vec<String> = mount_list
            .iter()
            .filter(|m| !gone.contains(&m.file))
            .filter(|m| {
                gone.iter()
                    .any(|g| under(&m.file, g) || (m.vfstype == "nullfs" && under(&m.spec, g)))
            })
            .map(|m| m.file.clone())
            .collect();
        if more.is_empty() {
            break;
        }
        gone.extend(more);
    }
    let mount_list: Vec<mounts::FstabEntry> = mount_list
        .into_iter()
        .filter(|m| !gone.contains(&m.file))
        .collect();
    let mounted_at = |name: &str| -> Vec<String> {
        let mut t: Vec<String> = mount_list
            .iter()
            .filter(|m| device(&m.spec).as_deref() == Some(name))
            .map(|m| m.file.clone())
            .collect();
        t.sort();
        t
    };
    let mut disks_json = Vec::new();
    let mut members: Vec<(String, Content)> = Vec::new();
    let mut boot_blocks = Vec::new();
    // What newfs and tunefs made the UFS on NAME with, a partition or a whole
    // disk.
    let ufs_facts = |name: &str, c: &Content, extra: &mut Obj| {
        let mut dev = format!("/dev/{name}");
        let mount = mount_list
            .iter()
            .find(|m| device(&m.spec).as_deref() == Some(name));
        // Whether it has /.snap (newfs -U makes one; installers may
        // remove it), where it's mounted.
        if let Some(mp) = mount.map(|m| m.file.clone()) {
            extra.put(
                "snap_dir",
                sys.is_dir(&format!(
                    "{}/.snap",
                    if mp == "/" { "" } else { mp.as_str() }
                )),
            );
        }
        if let Some(w) = mount.and_then(|m| snapshots_warning(c, &m.file)) {
            sys.warn(w);
        }
        // One mounted by its disk's diskid name has no node of its own while
        // it is (GEOM takes da1p1 away once diskid/DISK-Xp1 is open for
        // writing).
        let mut newfs = sys.run("dumpfs", &["-m", &dev]);
        if let (None, Some(m)) = (&newfs, mount) {
            if m.spec != dev {
                newfs = sys.run("dumpfs", &["-m", &m.spec]);
                if newfs.is_some() {
                    dev.clone_from(&m.spec);
                }
            }
        }
        let newfs = newfs.map(|t| newfs_of(&t, &dev));
        if newfs.as_ref().is_none_or(Option::is_none) && sys.runs_commands() {
            sys.warn_refused(format!("{dev}: `dumpfs -m` doesn't say how this UFS was made, so bko-holt load can't make it again and refuses this layout"), None);
        }
        extra.put_some("newfs", newfs);
        extra.put_some("tunefs", tunefs_of(sys, &dev));
    };
    for (i, (d, found, labels)) in seen.iter().enumerate() {
        if left_out.contains(&d.name) {
            continue;
        }
        let src = open(sys, d);
        let mut parts = Vec::new();
        for f in found {
            let mut extra = Obj::new();
            if let Some((_, l)) = labels.iter().find(|(n, _)| *n == f.name) {
                extra.put("glabel", l.as_str());
            }
            // An ESP not mounted (so not in the backup: GhostBSD's
            // pc-sysinstall never puts its ESP in fstab, nor does a
            // mirror's second efiboot1) is kept as its bytes, as the other
            // systems' dumps keep theirs (super::esp_image): load writes it
            // back with the table instead of formatting it empty.  A
            // mounted one (bsdinstall's /boot/efi) is restored from the
            // backup as before.
            if let Some(s) = &src {
                super::esp_image(s, f, &mounted_at(&f.name), &mut extra);
            }
            if f.field("type").and_then(boot_type).is_some() {
                if let Some(s) = &src {
                    let part = OffsetSource {
                        inner: s,
                        start: f.start,
                        len: f.size,
                    };
                    // Its bytes, for load to write back (gpart bootcode
                    // would read the restored /boot instead, moving atimes).
                    let code = super::boot_partition_obj(
                        boot_partition_kind(&part),
                        super::image_b64(&part),
                    )
                    .build();
                    boot_blocks.push(
                        Obj::new()
                            .set("partition", f.name.as_str())
                            .set("kind", code.get("kind").cloned())
                            .build(),
                    );
                    extra.put("boot_code", code);
                }
            }
            if let Some(s) = src.as_ref().filter(|_| f.contents.is_empty()) {
                let part = OffsetSource {
                    inner: s,
                    start: f.start,
                    len: f.size,
                };
                let ty = f.field("type").unwrap_or_default();
                extra.put_some("unrecognised", super::geom::unrecognised(ty, &part));
            }
            if f.contents.first().is_some_and(|c| c.kind == "ufs") {
                ufs_facts(&f.name, &f.contents[0], &mut extra);
            }
            let gl = labels
                .iter()
                .find(|(n, _)| *n == f.name)
                .map(|(_, l)| l.as_str());
            members.extend(super::geli::dump_partition(
                sys,
                f,
                gl,
                &seen,
                &mount_list,
                &mut extra,
            ));
            for c in &f.contents {
                members.push((f.name.clone(), c.clone()));
            }
            parts.push(found_json(f, mounted_at(&f.name), extra));
        }
        let mut o = super::disk_obj(d, "disk", Obj::new())
            .set("model", d.model.clone())
            .set("serial", d.serial.clone())
            .set("partition_table", super::table_json(tables[i].as_ref(), d))
            .set("partitions", parts);
        if let Some(t) = &tables[i] {
            let code = super::boot_code_obj(t.boot_code(), mbr_code_kind(t.boot_code()));
            // Between the disk's signature and the table: boot0 has the time
            // its menu waits there (boot0cfg -t), in ticks.
            let after = src.as_ref().map(|s| s.read_at(444, 2));
            let after = after.filter(|b| matches!(t, Table::Mbr(_)) && !crate::bytes::is_zero(b));
            let after = after.map(|b| crate::bytes::hex(&b));
            o.put("boot_code", code.set_some("bytes_444", after));
        }
        for c in &whole[i] {
            members.push((d.name.clone(), c.clone()));
        }
        o.put("content", probe::content_json(&whole[i]));
        // (A UFS on a disk without a table: `newfs /dev/da1`.)
        if let Some(c) = whole[i].first().filter(|c| c.kind == "ufs") {
            ufs_facts(&d.name, c, &mut o);
        }
        // (`geli init /dev/da1`, as the Handbook has it.)
        let gl = labels.iter().find(|(n, _)| *n == d.name);
        let gl = gl.map(|(_, l)| l.as_str());
        o.put_some("glabel", gl);
        let on_disk = Found {
            name: d.name.clone(),
            number: 0,
            start: 0,
            size: d.size,
            json: Obj::new(),
            contents: whole[i].clone(),
        };
        members.extend(super::geli::dump_partition(
            sys,
            &on_disk,
            gl,
            &seen,
            &mount_list,
            &mut o,
        ));
        o.put("mounted_at", mounted_at(&d.name));
        disks_json.push(o.build());
    }
    // (A UFS on a ZFS volume of a pool here, load makes again: `add_zvol_ufs`.)
    let volume = |spec: &str| volume_of(sys, spec).is_some_and(|v| sys.run("zfs", &["list", "-H", "-o", "name", &v]).is_some());
    let unplaced = super::geom::unplaced(sys, &mount_list, &|spec| device(spec).is_some() || volume(spec));
    let mut mounts_json: Vec<Value> = mount_list
        .iter()
        .map(|m| {
            let mut o = Obj::new()
                .set("target", m.file.as_str())
                .set("source", m.spec.as_str())
                .set("fstype", m.vfstype.as_str())
                .set("options", m.options.as_str())
                .set("device", device(&m.spec));
            let on = unplaced
                .iter()
                .find(|u| u.file == m.file && u.spec == m.spec);
            o.put_some("not_on_disks", on.map(|u| u.what.clone()));
            o.put_some("stands_on", on.map(|u| u.under.clone()));
            super::geli::mark(o.build(), &real_spec(sys, &m.spec))
        })
        .collect();
    // Each mount's size and space used (RT10m).
    super::add_usage(&mut mounts_json, |t| sys.df_usage(t));
    let fstab = match sys.read_or_warn("/etc/fstab", mounts::FSTAB_SAYS) {
        Some(t) => Value::Arr(
            mounts::parse_fstab(&t)
                .iter()
                .filter(|e| !on_out(&e.spec))
                .inspect(|e| {
                    if let Some(w) = super::geom::by_serial(&e.to_json(None)) {
                        sys.warn(w);
                    }
                })
                .map(|e| {
                    let on = device(&e.spec);
                    super::geli::mark(e.to_json(on.as_deref()), &real_spec(sys, &e.spec))
                })
                .collect(),
        ),
        None => Value::Null,
    };
    let swaps: Vec<Value> = super::swaps_listed(Family::FreeBsd, sys)
        .lines()
        .skip(1)
        .filter_map(|l| {
            let f: Vec<&str> = l.split_whitespace().collect();
            let kib: u64 = f.get(1)?.parse().ok()?;
            if on_out(f[0]) {
                return None;
            }
            Some(super::geli::mark_swap(
                Obj::new()
                    .set("file", f[0])
                    .set("size_bytes", kib * 1024)
                    .set("device", device(f[0]))
                    .build(),
                &real_spec(sys, f[0]),
                &seen,
            ))
        })
        .collect();
    // A label inside GELI on a chosen disk with the name of a pool imported
    // from the disks left out is an old pool's, or a log of that one: load
    // refuses no dump for it (as with those disks in the dump too), so it is
    // left out, and said.
    let member_refs: Vec<(String, &Content)> = members
        .iter()
        .filter(|(dev, c)| {
            let label = |k: &str| c.extra.as_ref().filter(|_| c.kind == "zfs_member").and_then(|e| e.get(k));
            let Some(p) = label("name").and_then(Value::as_str).filter(|n| elsewhere.iter().any(|e| e == n)) else {
                return true;
            };
            let guid = label("pool_guid").and_then(Value::as_u64).map_or(String::new(), |g| format!(" (GUID {g})"));
            sys.warn(format!("ZFS: {dev} has the labels of a pool {p}{guid}, and the pool {p} that is imported is on the disks left out: the dump has neither, so what the pool on {dev} holds isn't in the backup, and load makes nothing on {dev}; if it is another pool and holds data, import it under another name without mounting it (`zpool import -N GUID NEWNAME`), see that its datasets would hide no files of this system, mount them, then dump and back up again"));
            false
        })
        .map(|(n, c)| (n.clone(), c))
        .collect();
    let mut zfs = drop_pools(
        crate::report::zfs_section(
            sys,
            &member_refs,
            &["/etc/zfs/zpool.cache", "/boot/zfs/zpool.cache"],
            mount_list.iter().any(|m| m.vfstype == "zfs"),
            &out_pools,
        ),
        &out_pools,
    );
    crate::report::add_zfs_sizes(sys, &mut zfs, false);
    crate::report::add_zfs_rules(sys, &mut zfs);
    let lines = sys.read("/etc/fstab").map(|t| mounts::parse_fstab(&t)).unwrap_or_default();
    add_zvol_ufs(sys, &mut zfs, mount_list.iter().chain(&lines));
    // (Said now, while the source is there to mount them.)
    let root = mount_list.iter().find(|m| m.file == "/" && m.vfstype == "zfs").map(|m| m.spec.as_str());
    for w in crate::report::unmounted_data(zfs.arr_at(&["tools", "datasets"]), root) {
        sys.warn(w);
    }
    super::geom::warn_unplaced(sys, &unplaced, &fstab);
    super::geom::warn_swap(sys, &fstab);
    super::geom::warn_covered(sys, &mount_list);
    let storage = Obj::new()
        .set("disks", disks_json)
        .set("mounts", mounts_json)
        .set("swaps", swaps)
        .set("fstab", fstab)
        .set("zfs", zfs)
        .set(
            "glabels",
            seen.iter()
                .filter(|(d, _, _)| !left_out.contains(&d.name))
                .flat_map(|(_, _, g)| {
                    g.iter().map(|(n, l)| {
                        Obj::new()
                            .set("device", n.as_str())
                            .set("label", l.as_str())
                            .build()
                    })
                })
                .collect::<Vec<_>>(),
        );
    super::geom::warn_unmounted(sys, &storage.clone().build());
    warn_split_pools(sys, super::os_json(sys, fam, os), storage.clone().build(), &seen, &left_out);
    let mut evidence = vec![format!(
        "machdep.bootmethod says {}",
        firmware.to_uppercase()
    )];
    for b in &boot_blocks {
        let part = b.get("partition").and_then(Value::as_str).unwrap_or("?");
        evidence.push(match b.get("kind").and_then(Value::as_str) {
            Some("unread") => format!("{part} couldn't be read"),
            k => format!("{part} holds {}", k.unwrap_or("?")),
        });
    }
    let efi = if firmware == "uefi" {
        sys.run("efibootmgr", &["-v"])
    } else {
        None
    };
    let boot = Obj::new()
        .set(
            "loader",
            Obj::new()
                .set("name", "freebsd")
                .set("firmware", firmware)
                .set("evidence", evidence),
        )
        .set("boot_partitions", boot_blocks)
        .set("loader_conf", sys.read("/boot/loader.conf"))
        .set_some(
            "disk_settings",
            super::geom::disk_settings(sys, seen.iter().map(|(d, _, _)| d.name.as_str())),
        )
        .set("efibootmgr", efi)
        .set(
            "kernel",
            sys.run("sysctl", &["-n", "kern.bootfile"])
                .map(|s| s.trim().to_string()),
        );
    super::frame(sys, fam, os, generated, hostname, firmware, storage, boot)
}

/// The soft-updates journals (`.sujournal`, at the file system's root; newfs
/// and tunefs `-j`) of the UFS file systems mounted at the dump of V, a
/// layout's document, by their paths then.  The restore leaves them out: the
/// new file system has its own, whose blocks the kernel took down when it was
/// mounted.  The backup's copy put over it, when smaller (`tunefs -S`), frees
/// some of those blocks for other files, and the kernel goes on writing its
/// journal there: 343 of 120,000 files had wrong contents, with a restore that
/// ended well and an fsck that found nothing (FreeBSD 15.1, 2026-12-28).
/// A file system that the layout says has no journal keeps its file of that
/// name, an ordinary one (what `tunefs -j disable` leaves).
pub(crate) fn journal_paths(v: &Value) -> Vec<String> {
    /// Where the UFS file systems below X with a journal are mounted, and
    /// those without; whether any has one (GELI's may name no mount).
    fn walk(x: &Value, without: &mut Vec<String>, any: &mut bool) {
        match x {
            Value::Obj(o) => {
                if let Some(newfs) = x.str_at(&["newfs"]) {
                    if newfs.split(' ').any(|a| a == "-j") {
                        *any = true;
                    } else {
                        let at = x.arr_at(&["mounted_at"]).iter();
                        without.extend(at.filter_map(Value::as_str).map(str::to_string));
                    }
                }
                for (_, y) in o {
                    walk(y, without, any);
                }
            }
            Value::Arr(a) => a.iter().for_each(|y| walk(y, without, any)),
            _ => {}
        }
    }
    let (mut without, mut any) = (Vec::new(), false);
    if let Some(s) = v.get("storage") {
        walk(s, &mut without, &mut any);
    }
    if !any {
        return Vec::new();
    }
    let mut out: Vec<String> = v
        .arr_at(&["storage", "mounts"])
        .iter()
        .filter(|m| m.str_at(&["fstype"]) == Some("ufs"))
        .filter_map(|m| m.str_at(&["target"]))
        .filter(|t| !without.iter().any(|w| w == t))
        .map(|t| format!("{}/.sujournal", t.trim_end_matches('/')))
        .collect();
    out.sort();
    out.dedup();
    out
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    /// FreeBSD 15.1's own listing (2026-12-28): a mirror, a GELI provider and
    /// labels, which hold nothing open.
    #[test]
    fn what_keeps_a_disk_open() {
        let t = "0 DISK vtbd6 17179869184 512 hd 16 sc 63\n\
                 1 PART vtbd6p3 15031820288 512 i 3 o 2148028416 ty freebsd-ufs xs GPT xt 516e7cb6-6ecf-11d6-8ff8-00022d09712b\n\
                 2 LABEL gptid/ed0c9af2-d686-11f1-b8e3-a565e46fe720 524288 512 i 0 o 0\n\
                 0 DISK vtbd4 25769803776 512 hd 16 sc 63\n\
                 1 MIRROR mirror/old 25769803264 512\n\
                 2 LABEL ufsid/6b31b2daffc086b0 25769803264 512 i 0 o 0\n\
                 0 DISK vtbd3 1073741824 512 hd 16 sc 63\n\
                 1 ELI vtbd3.eli 1073741312 512\n";
        let one = |n: &str, c: &str| vec![(n.to_string(), c.to_string())];
        assert_eq!(geom_holders(t, "vtbd4"), one("mirror/old", "gmirror stop old; gmirror clear vtbd4"));
        // One on a partition: its metadata is there.
        let p = "0 DISK ada0 17179869184 512 hd 16 sc 63\n\
                 1 PART ada0p2 1073741824 512 i 2 o 20480 ty freebsd-swap xs GPT xt 516e7cb5-6ecf-11d6-8ff8-00022d09712b\n\
                 2 MIRROR mirror/swap 1073741312 512\n";
        assert_eq!(geom_holders(p, "ada0"), one("mirror/swap", "gmirror stop swap; gmirror clear ada0p2"));
        assert_eq!(geom_holders(t, "vtbd3"), one("vtbd3.eli", "geli detach vtbd3.eli"));
        assert_eq!(geom_holders(t, "vtbd6"), []);
        assert_eq!(geom_holders(t, "vtbd"), []);
    }

    /// What a dump with --exclude-disk or --only-disk can't leave out, as
    /// the running system sees it: a ZFS root on GELI (bsdinstall's
    /// encrypted Auto (ZFS): zroot on ada0p4.eli, swap on ada0p2.eli),
    /// /var on a gmirror over ada2 and ada3, /home by its diskid name on
    /// ada4.  ada1 holds a pool also named zroot, not imported: it is no
    /// reason to keep ada1.
    #[test]
    fn needed_through_geom_and_imported_pools() {
        use crate::parttable::build::{GptSpec, write_gpt};
        let t = crate::testutil::Tree::new("fbsd-needed");
        let mut img = vec![0u8; 8 << 20];
        write_gpt(
            &mut img,
            512,
            &GptSpec {
                disk_guid: "11111111-2222-4333-8444-555555555555",
                parts: vec![(
                    "516e7cba-6ecf-11d6-8ff8-00022d09712b",
                    "11111111-2222-4333-8444-000000000001",
                    2048,
                    14335,
                    0,
                    "",
                )],
            },
        );
        let cfg = crate::json::parse(
            r#"{"version": 5000, "name": "zroot", "state": 0, "txg": 4, "pool_guid": 4242, "top_guid": 1, "guid": 1, "vdev_children": 1,
                "vdev_tree": {"type": "disk", "id": 0, "guid": 1, "path": "/dev/ada1p1", "whole_disk": 0, "ashift": 12}}"#,
        )
        .unwrap();
        let label = probe::zfs::pack::vdev(6 << 20, &cfg);
        img[2048 * 512..2048 * 512 + label.len()].copy_from_slice(&label);
        t.file("/dev/ada1", &img);
        let disk = |n: &str, bytes: usize, ident: &str| {
            format!("{n}\n\t512         \t# sectorsize\n\t{bytes}     \t# mediasize in bytes\n\t{ident}  \t# Disk ident.\n")
        };
        let mut r = crate::sys::FakeRunner::default().with("sysctl -n kern.disks", "ada0 ada1 ada2 ada3 ada4");
        for (i, n) in ["ada0", "ada1", "ada2", "ada3", "ada4"].iter().enumerate() {
            r = r.with(&format!("diskinfo -v {n}"), &disk(n, 8 << 20, &format!("S{i}")));
        }
        let r = r
            .with(
                "sysctl -n kern.geom.conftxt",
                concat!(
                    "0 DISK ada0 21474836480 512 hd 16 sc 63\n",
                    "1 PART ada0p4 19327352832 512 i 4 o 2148532224 ty freebsd-zfs xs GPT\n",
                    "2 ELI ada0p4.eli 19327352832 4096\n",
                    "1 PART ada0p2 2147483648 512 i 2 o 1048576 ty freebsd-swap xs GPT\n",
                    "2 ELI ada0p2.eli 2147483648 4096\n",
                    "0 DISK ada1 8388608 512 hd 16 sc 63\n",
                    "1 PART ada1p1 6291456 512 i 1 o 1048576 ty freebsd-zfs xs GPT\n",
                    "0 DISK ada2 8388608 512 hd 16 sc 63\n",
                    "1 MIRROR mirror/gm0 8388096 512\n",
                    "2 PART mirror/gm0p1 7340032 512 i 1 o 1048576 ty freebsd-ufs xs GPT\n",
                    "0 DISK ada3 8388608 512 hd 16 sc 63\n",
                    "1 MIRROR mirror/gm0 8388096 512\n",
                    "2 PART mirror/gm0p1 7340032 512 i 1 o 1048576 ty freebsd-ufs xs GPT\n",
                    "0 DISK ada4 8388608 512 hd 16 sc 63\n",
                    "1 LABEL diskid/DISK-S4 8388608 512 i 0 o 0\n",
                    "2 PART diskid/DISK-S4p1 7340032 512 i 1 o 1048576 ty freebsd-ufs xs GPT\n",
                ),
            )
            .with(
                "mount -p",
                "zroot/ROOT/default\t/\tzfs\trw\t0 0\nzroot/var/log\t/var/log\tzfs\trw\t0 0\n/dev/mirror/gm0p1\t/var\tufs\trw\t2 2\n/dev/diskid/DISK-S4p1\t/home\tufs\trw\t2 2\n",
            )
            .with(
                "zpool status -P",
                "  pool: zroot\n state: ONLINE\nconfig:\n\n\tNAME                STATE\n\tzroot               ONLINE\n\t  /dev/ada0p4.eli   ONLINE\n\nerrors: No known data errors\n",
            )
            .with("swapctl -l", "Device:       1024-blocks      Used:\n/dev/ada0p2.eli     2097152 0\n");
        let sys = Sys::new(t.root(), Box::new(r), true);
        let v = |a: &[&str]| a.iter().map(ToString::to_string).collect::<Vec<_>>();
        assert_eq!(
            needed_by_system(&sys, &v(&["ada0", "ada1", "ada2", "ada3", "ada4"]), true),
            vec![
                ("ada0".to_string(), "/ is on ZFS pool zroot, which has its vdev /dev/ada0p4.eli there".to_string()),
                ("ada2".to_string(), "/var is mounted from mirror/gm0p1".to_string()),
                ("ada3".to_string(), "/var is mounted from mirror/gm0p1".to_string()),
                ("ada4".to_string(), "/home is mounted from diskid/DISK-S4p1".to_string()),
            ]
        );
        // --exclude-disk ada0 is refused; by serial too.
        for x in ["ada0", "S0", "/dev/ada0"] {
            let e = choose_disks(&sys, &[], &v(&[x])).unwrap_err();
            assert!(e.starts_with("--exclude-disk ada0: the system being dumped needs this disk (/ is on ZFS pool zroot"), "{x}: {e}");
        }
        // ada1, its not-imported zroot no matter, can be left out either way.
        assert_eq!(
            choose_disks(&sys, &v(&["ada0", "ada2", "ada3", "ada4"]), &[]),
            Ok((v(&["ada0", "ada2", "ada3", "ada4"]), vec![]))
        );
        assert_eq!(
            choose_disks(&sys, &[], &v(&["ada1"])),
            Ok((v(&["ada0", "ada2", "ada3", "ada4"]), v(&["ada1"])))
        );
        // A gmirror's disk, either of them.
        let e = choose_disks(&sys, &v(&["ada0", "ada2", "ada4"]), &[]).unwrap_err();
        assert!(e.starts_with("--only-disk leaves out ada3, which the system being dumped needs (/var is mounted from mirror/gm0p1)"), "{e}");
        assert_eq!(
            geom_disks("0 DISK ada2 1 512\n1 MIRROR mirror/gm0 1 512\n0 DISK ada3 1 512\n1 MIRROR mirror/gm0 1 512\n0 MD md0 1 512\n1 PART md0p1 1 512\n"),
            vec![
                ("ada2".to_string(), v(&["ada2"])),
                ("mirror/gm0".to_string(), v(&["ada2", "ada3"])),
                ("ada3".to_string(), v(&["ada3"])),
            ]
        );
    }

    #[test]
    fn tunefs_and_newfs() {
        let t = "tunefs: POSIX.1e ACLs: (-a)                                disabled\ntunefs: soft update journaling: (-j)                       enabled\ntunefs: minimum percentage of free space: (-m)             8%\ntunefs: volume label: (-L)                                 \n";
        assert_eq!(
            parse_tunefs_p(t),
            vec![
                ("-a".into(), "disabled".into()),
                ("-j".into(), "enabled".into()),
                ("-m".into(), "8%".into()),
                ("-L".into(), "".into())
            ]
        );
        let d = "# newfs command for /dev/vtbd0p3 (/dev/vtbd0p3)\nnewfs -O 2 -U -a 32 -b 32768 -j -s 29359024 -t /dev/vtbd0p3 \n";
        assert_eq!(
            newfs_of(d, "/dev/vtbd0p3").as_deref(),
            Some("newfs -O 2 -U -a 32 -b 32768 -j -s 29359024 -t DEVICE")
        );
    }

    fn found(name: &str, number: u32, contents: Vec<Content>) -> Found {
        Found {
            name: name.into(),
            number,
            start: 0,
            size: 0,
            json: Obj::new(),
            contents,
        }
    }

    fn raw(name: &str) -> RawDisk {
        RawDisk {
            name: name.into(),
            path: format!("/dev/{name}"),
            size: 1 << 30,
            sector: 512,
            model: None,
            serial: None,
        }
    }

    fn named(name: &str, number: u32, partlabel: &str) -> Found {
        let mut f = found(name, number, vec![]);
        f.json.put("partlabel", partlabel);
        f
    }

    /// Two disks whose GPT names repeat: dup on vtbd0p1, vtbd0p3 and
    /// vtbd1p1, and names with a comma, '$' and a single quote (which
    /// glabel keeps as they are).
    fn dup_disks() -> Vec<(RawDisk, Vec<Found>, Vec<(String, String)>)> {
        vec![
            (
                raw("vtbd0"),
                vec![
                    named("vtbd0p1", 1, "dup"),
                    named("vtbd0p2", 2, "a,b$c'd"),
                    named("vtbd0p3", 3, "dup"),
                ],
                vec![],
            ),
            (
                raw("vtbd1"),
                vec![named("vtbd1p1", 1, "dup"), named("vtbd1p2", 2, "x,y")],
                vec![],
            ),
        ]
    }

    /// A file system's own label: a UFS's, a FAT's (its boot sector's before
    /// its root directory's, as GEOM has it) and an ext4's; never one of
    /// another file system's.
    #[test]
    fn file_system_labels_resolve() {
        let c = |kind: &str, label: &str, boot: Option<&str>| {
            let mut d = Obj::new();
            d.put("boot_sector_label", boot.map(str::to_string));
            vec![Content {
                kind: kind.into(),
                usage: "filesystem",
                uuid: None,
                label: Some(label.into()),
                version: None,
                details: d,
                extra: None,
            }]
        };
        let parts = vec![
            found("da0p1", 1, c("vfat", "EFISYS", None)),
            found("da0p2", 2, c("ufs", "root", None)),
            found("da0p3", 3, c("ext4", "my linux", None)),
            found("da0p4", 4, c("vfat", "NEW", Some("OLD"))),
        ];
        let mut da0 = raw("da0");
        da0.serial = Some("S3 X".into());
        let disks = vec![(da0, parts, vec![])];
        for (spec, part) in [
            ("/dev/msdosfs/EFISYS", Some("da0p1")),
            ("/dev/ufs/root", Some("da0p2")),
            ("/dev/ext2fs/my%20linux", Some("da0p3")),
            ("/dev/msdosfs/OLD", Some("da0p4")),
            ("/dev/msdosfs/NEW", None),
            ("/dev/msdosfs/root", None),
            ("/dev/ufs/EFISYS", None),
            ("/dev/diskid/DISK-S3%20Xp2", Some("da0p2")),
            ("/dev/diskid/DISK-S3%20X", Some("da0")),
            ("/dev/diskid/DISK-S3%20Xp5", None),
            ("/dev/diskid/DISK-S3p2", None),
        ] {
            assert_eq!(resolve(spec, &disks).as_deref(), part, "{spec}");
        }
    }

    /// OG4 C-NAMES: glabel (sys/geom/label/g_label.c, `g_label_create`)
    /// refuses a label whose provider exists ("Label %s(%s) already
    /// exists"): /dev/gpt/NAME is the first partition of that name GEOM
    /// tastes, a disk's in its table's order, disks in the order they
    /// attach (kern.disks' natural order, as `disks` lists them).  So is
    /// resolve's.  A name glabel doesn't mangle resolves as it is.
    #[test]
    fn gpt_names_resolve_to_the_first_of_a_name() {
        let disks = dup_disks();
        assert_eq!(resolve("/dev/gpt/dup", &disks).as_deref(), Some("vtbd0p1"));
        assert_eq!(
            resolve("/dev/gpt/dup.eli", &disks).as_deref(),
            Some("vtbd0p1")
        );
        assert_eq!(
            resolve("/dev/gpt/a,b$c'd", &disks).as_deref(),
            Some("vtbd0p2")
        );
        assert_eq!(resolve("/dev/gpt/x,y", &disks).as_deref(), Some("vtbd1p2"));
        assert_eq!(resolve("/dev/gpt/nope", &disks), None);
    }

    /// OG4 C-NAMES, user item (cnames-3): glabel's `g_label_mangle_name`
    /// trims a GPT name's leading and trailing white space and writes each
    /// byte that isn't printable ASCII, white space, '"' or '%' as %XX:
    /// FreeBSD's node of `my "disk", 1` is /dev/gpt/my%20%22disk%22,%201, of
    /// `naïve` /dev/gpt/na%C3%AFve.  fstab names those, and `resolve`
    /// finds them, not the GPT name as it is (a node FreeBSD never has).
    #[test]
    fn gpt_names_resolve_as_glabel_mangles_them() {
        let disks = vec![(
            raw("vtbd0"),
            vec![
                named("vtbd0p1", 1, "my \"disk\", 1"),
                named("vtbd0p2", 2, "naïve"),
                named("vtbd0p3", 3, " 100% "),
            ],
            vec![],
        )];
        let r = |s: &str| resolve(s, &disks);
        assert_eq!(
            [
                r("/dev/gpt/my%20%22disk%22,%201"),
                r("/dev/gpt/na%C3%AFve"),
                r("/dev/gpt/100%25"),
                r("/dev/gpt/my \"disk\", 1"),
            ],
            [
                Some("vtbd0p1".to_string()),
                Some("vtbd0p2".to_string()),
                Some("vtbd0p3".to_string()),
                None
            ]
        );
    }

    /// The coordinator's review of BSD night Z: a UFS on a ZFS volume that
    /// fstab names by its label or its ID.
    #[test]
    fn a_ufs_on_a_volume_is_found_by_its_label_and_id() {
        let t = crate::testutil::Tree::new("zvol-ufs");
        let labels = "                 ufs/other  N/A  vtbd0p2\n                  ufs/vola  N/A  zvol/vm/a\n    ufsid/68aa00112233aabb  N/A  zvol/vm/a\n";
        let r = crate::sys::FakeRunner::default()
            .with("glabel status -s", labels)
            .with("dumpfs -m /dev/zvol/vm/a", "# newfs command for x\nnewfs -L vola -O 2 -U /dev/zvol/vm/a \n");
        let sys = Sys::new(t.root(), Box::new(r), true);
        let mut zfs = crate::json::parse(r#"{"tools": {"datasets": [{"name": "vm/a"}, {"name": "vm/b"}]}}"#).unwrap();
        let lines = crate::mounts::parse_fstab("/dev/ufs/vola /a ufs rw 2 2\n/dev/ufsid/68aa00112233aabb /a2 ufs ro 0 0\n/dev/ufs/other /o ufs rw 2 2\n");
        add_zvol_ufs(&sys, &mut zfs, lines.iter());
        let of = |i: usize| zfs.arr_at(&["tools", "datasets"])[i].get("ufs").cloned();
        let a = of(0).unwrap();
        assert_eq!(a.get("names").unwrap().compact(), r#"["/dev/ufs/vola","/dev/ufsid/68aa00112233aabb"]"#);
        assert_eq!(a.at(&["content", "uuid"]).and_then(Value::as_str), Some("68aa00112233aabb"));
        assert_eq!(of(1), None);
    }

    /// cnames-3 edges, against `g_label.c`'s `g_label_mangle_name`,
    /// `g_label_is_name_ok` and `g_label_create` (releng/15.0).
    #[test]
    fn glabel_nodes_as_geom_names_them() {
        let g = |n: &str| gpt_node(n);
        let some = |n: &str| Some(n.to_string());
        // Leading and trailing white space (the kernel's isspace: space,
        // tab, LF, VT, FF, CR) trimmed; inside, %XX.
        assert_eq!(g("  a b  "), some("gpt/a%20b"));
        assert_eq!(g("\ta\tb\t"), some("gpt/a%09b"));
        assert_eq!(g("\u{b}\u{c}x\r\n"), some("gpt/x"));
        assert_eq!(g("x\ny"), some("gpt/x%0Ay"));
        // '%' and '"' always, other printable ASCII never.
        assert_eq!(g("100%"), some("gpt/100%25"));
        assert_eq!(g("%20"), some("gpt/%2520"));
        assert_eq!(g("\"q\""), some("gpt/%22q%22"));
        assert_eq!(g("a,b$c'd/e(f)*?[g]~"), some("gpt/a,b$c'd/e(f)*?[g]~"));
        // Control bytes and DEL; every UTF-8 byte of a non-ASCII name,
        // which isn't white space to the kernel (no-break space neither
        // trimmed nor kept).
        assert_eq!(g("a\u{1}\u{7f}"), some("gpt/a%01%7F"));
        assert_eq!(g("naïve"), some("gpt/na%C3%AFve"));
        assert_eq!(g("\u{a0}x\u{a0}"), some("gpt/%C2%A0x%C2%A0"));
        assert_eq!(g("€"), some("gpt/%E2%82%AC"));
        assert_eq!(g("😀"), some("gpt/%F0%9F%98%80"));
        // g_label_gpt.c: a byte-order mark left out, a swapped one swaps
        // the units after it (U+4100 read as U+0041).
        assert_eq!(g("\u{feff}ab\u{feff}"), some("gpt/ab"));
        assert_eq!(g("a\u{fffe}\u{4100}\u{4200}"), some("gpt/aAB"));
        // No node: nothing but white space; a name g_label_is_name_ok
        // refuses (its "/.." check is of the first one only); 64 bytes or
        // more with "gpt/".
        assert_eq!(g(""), None);
        assert_eq!(g(" \t "), None);
        assert_eq!(g("../x"), None);
        assert_eq!(g("a/../b"), None);
        assert_eq!(g("a/.."), None);
        assert_eq!(g("a/..b/.."), some("gpt/a/..b/.."));
        assert_eq!(g(&"x".repeat(59)), some(&format!("gpt/{}", "x".repeat(59))));
        assert_eq!(g(&"x".repeat(60)), None);
        assert_eq!(
            g(&format!("{}é", "x".repeat(53))),
            some(&format!("gpt/{}%C3%A9", "x".repeat(53)))
        );
        assert_eq!(g(&format!("{}é", "x".repeat(54))), None);
        assert_eq!(
            g(&format!("  {}  ", "x".repeat(59))),
            some(&format!("gpt/{}", "x".repeat(59)))
        );
        // label/ (glabel's own metadata) and ufs/ (UFS volume names): the
        // same mangling, their own prefix's length.
        assert_eq!(
            glabel_node("label/", b" my label "),
            some("label/my%20label")
        );
        assert_eq!(
            glabel_node("label/", &[b'x'; 57]).map(|s| s.len()),
            Some(63)
        );
        assert_eq!(glabel_node("label/", &[b'x'; 58]), None);
        assert_eq!(glabel_node("ufs/", b"root\0junk"), some("ufs/root"));
        // Raw bytes, as the kernel has them; `resolve` and geli's
        // `names_of` have a label as `bytes::label` decoded it (lossy
        // UTF-8, 0xFF as U+FFFD), so miss such a node (NOTES, C-NAMES).
        assert_eq!(glabel_node("ufs/", b"\xff"), some("ufs/%FF"));
    }

    /// cnames-3: /dev/label/ and /dev/ufs/ are mangled as /dev/gpt/ is;
    /// two names GEOM mangles alike are the first's node, and a name GEOM
    /// makes no node of resolves to nothing.
    #[test]
    fn label_and_ufs_names_resolve_as_glabel_mangles_them() {
        let ufs = Content {
            kind: "ufs".into(),
            usage: "filesystem",
            uuid: None,
            label: Some("my root".into()),
            version: Some("2".into()),
            details: Obj::new(),
            extra: None,
        };
        let long = "x".repeat(60);
        let disks = vec![(
            raw("vtbd0"),
            vec![
                found("vtbd0p1", 1, vec![]),
                found("vtbd0p2", 2, vec![ufs]),
                named("vtbd0p3", 3, &long),
                named("vtbd0p4", 4, "data"),
                named("vtbd0p5", 5, " data\t"),
            ],
            vec![("vtbd0p1".into(), "50% off".into())],
        )];
        let r = |s: &str| resolve(s, &disks);
        assert_eq!(r("/dev/label/50%25%20off").as_deref(), Some("vtbd0p1"));
        assert_eq!(r("/dev/label/50% off"), None);
        assert_eq!(r("/dev/ufs/my%20root").as_deref(), Some("vtbd0p2"));
        assert_eq!(r("/dev/ufs/my root"), None);
        assert_eq!(r(&format!("/dev/gpt/{long}")), None);
        assert_eq!(r("/dev/gpt/data").as_deref(), Some("vtbd0p4"));
        assert_eq!(r("/dev/gpt/data.eli").as_deref(), Some("vtbd0p4"));
        assert_eq!(r("/dev/gpt/%20data%09"), None);
    }

    #[test]
    fn dragonfly_part_by_label() {
        // DragonFly's rescue image mounts / from part-by-label/BKO_<id>.a:
        // the "a" of the slice whose disklabel64 has that name.
        let disks = vec![
            (
                raw("vbd0"),
                vec![
                    found("vbd0s1", 1, vec![]),
                    found("vbd0s2", 2, vec![]),
                    found("vbd0s3", 3, vec![]),
                ],
                vec![("vbd0s2".to_string(), "BKO_0123abcd".to_string())],
            ),
            (
                raw("vbd1"),
                vec![found("vbd1s1", 1, vec![])],
                vec![("vbd1s1".to_string(), "DragonFly_v6.4.2".to_string())],
            ),
        ];
        assert_eq!(
            resolve("/dev/part-by-label/BKO_0123abcd.a", &disks).as_deref(),
            Some("vbd0s2a")
        );
        assert_eq!(
            resolve("/dev/part-by-label/DragonFly_v6.4.2.d", &disks).as_deref(),
            Some("vbd1s1d")
        );
        assert_eq!(resolve("/dev/part-by-label/BKO_other.a", &disks), None);
        assert_eq!(resolve("/dev/part-by-label/BKO_0123abcd", &disks), None);
        assert_eq!(resolve("/dev/part-by-label/BKO_0123abcd.ab", &disks), None);
        assert_eq!(resolve("/dev/part-by-label/BKO_0123abcd.1", &disks), None);
        // The slice itself is still found by its name.
        assert_eq!(resolve("/dev/vbd0s2", &disks).as_deref(), Some("vbd0s2"));
    }

    /// A slice with a bsdlabel: partitions (letter index, offset, sectors),
    /// c over the slice from `c_off`.
    fn bsd_slice(sectors: u32, c_off: u32, parts: &[(usize, u32, u32)]) -> Vec<u8> {
        let mut img = vec![0u8; sectors as usize * 512];
        let l = &mut img[512..1024];
        l[0..4].copy_from_slice(&0x8256_4557u32.to_le_bytes());
        l[40..44].copy_from_slice(&512u32.to_le_bytes());
        l[132..136].copy_from_slice(&0x8256_4557u32.to_le_bytes());
        l[138..140].copy_from_slice(&8u16.to_le_bytes());
        let mut put = |i: usize, off: u32, size: u32| {
            l[148 + 16 * i..152 + 16 * i].copy_from_slice(&size.to_le_bytes());
            l[152 + 16 * i..156 + 16 * i].copy_from_slice(&off.to_le_bytes());
        };
        put(2, c_off, sectors);
        for &(i, off, size) in parts {
            put(i, off, size);
        }
        img
    }

    #[test]
    fn bsdlabel_in_a_slice() {
        use crate::bytes::MemSource;
        // As mkimg -s bsd lays out FreeBSD's rescue image: "a" 16 sectors in.
        let mut img = bsd_slice(400, 0, &[(0, 16, 384)]);
        let ufs = probe::ufs::sample::image("BACKOTTER-0123abcd");
        img[16 * 512..16 * 512 + ufs.len()].copy_from_slice(&ufs);
        let src = MemSource(img);
        assert_eq!(bsdlabel_parts(&src), vec![('a', 8192, 384 * 512)]);
        // The slice's own probe doesn't see that UFS; the partition's does.
        assert!(probe::probe_all(&src).iter().all(|c| c.kind != "ufs"));
        let a = OffsetSource {
            inner: &src,
            start: 8192,
            len: 384 * 512,
        };
        assert_eq!(
            probe::probe_all(&a)
                .first()
                .and_then(|c| c.label.clone())
                .as_deref(),
            Some("BACKOTTER-0123abcd")
        );
        // Offsets from the disk's start (c's offset is the slice's), and a
        // swap partition; one past the slice's end left out.
        let src = MemSource(bsd_slice(
            400,
            1000,
            &[(0, 1016, 100), (1, 1116, 100), (3, 1300, 200)],
        ));
        assert_eq!(
            bsdlabel_parts(&src),
            vec![('a', 8192, 51200), ('b', 116 * 512, 51200)]
        );
        // No label: nothing.
        assert!(bsdlabel_parts(&MemSource(vec![0u8; 4096])).is_empty());
        // A label whose fields would overflow (a 4 GiB "sector", the
        // largest sizes and offsets) or name a sector size that isn't one:
        // nothing, without a panic.
        for ss in [u32::MAX, 3000, 256] {
            let mut img = bsd_slice(400, 0, &[(0, u32::MAX, u32::MAX)]);
            img[512 + 40..512 + 44].copy_from_slice(&ss.to_le_bytes());
            assert!(bsdlabel_parts(&MemSource(img)).is_empty(), "{ss}");
        }
        let img = bsd_slice(400, 0, &[(0, u32::MAX, u32::MAX), (1, 16, 100)]);
        assert_eq!(bsdlabel_parts(&MemSource(img)), vec![('b', 8192, 51200)]);
    }

    #[test]
    fn ufs_label_of_a_bsdlabel_partition() {
        // FreeBSD's rescue image mounts / from /dev/ufs/BACKOTTER-...: found
        // once the slice's bsdlabel partitions are among the disk's.
        let ufs = Content {
            kind: "ufs".into(),
            usage: "filesystem",
            uuid: None,
            label: Some("BACKOTTER-0123abcd".into()),
            version: Some("2".into()),
            details: Obj::new(),
            extra: None,
        };
        let disks = vec![(
            raw("vtbd0"),
            vec![
                found("vtbd0s1", 1, vec![]),
                found("vtbd0s2", 2, vec![]),
                found("vtbd0s2a", 2, vec![ufs]),
            ],
            vec![],
        )];
        assert_eq!(
            resolve("/dev/ufs/BACKOTTER-0123abcd", &disks).as_deref(),
            Some("vtbd0s2a")
        );
        assert_eq!(resolve("/dev/ufs/BACKOTTER-00000000", &disks), None);
    }

    #[test]
    fn names() {
        let gpt = Table::Mbr(crate::parttable::Mbr {
            disk_signature: 0,
            boot_code: vec![],
            parts: vec![],
            problems: vec![],
        });
        assert_eq!(part_name("ada0", 1, &gpt), "ada0s1");
        assert_eq!(mbr_code_kind(&[0u8; 440]), "none");
        // The end of FreeBSD 15.1's boot0.
        let boot0 = b" PXE\r\nBoot: \xa0\r\x8a\x83\xa5\xa6\xa9\x06\x07\x0b\x0c\x10\x13\x12\x05\x04\x03\x01\xbfWi\xeeLinu\xf8FreeBS\xc4Drive \x00\x01\x80\xcf";
        assert_eq!(mbr_code_kind(boot0), "freebsd-boot0");
    }

    /// Bsd-night U, m01: the boot menu of boot0 waited no more (its time,
    /// `boot0cfg -t 546`, is in the MBR's bytes 444 and 445).
    #[test]
    fn boot0_keeps_its_menus_time() {
        let mut img = vec![0u8; 8192 * 512];
        img[446 + 4] = 0xa5;
        img[446 + 8..446 + 12].copy_from_slice(&40u32.to_le_bytes());
        img[446 + 12..446 + 16].copy_from_slice(&8000u32.to_le_bytes());
        img[..4].copy_from_slice(&[0xfc, 0x31, 0xc0, 0x8e]);
        img[440..446].copy_from_slice(&[0xab, 0xcd, 0x12, 0x34, 0x22, 0x02]);
        img[510..512].copy_from_slice(&[0x55, 0xaa]);
        let sector = img[..512].to_vec();
        let (t, r, _) = uefi_ufs("fbsd-boot0", "/dev/vtbd0p2", Some((img, "")));
        let (v, _, _) = dump_and_plan(&t, r);
        let d = v.at(&["storage", "disks", "1"]).unwrap();
        assert_eq!(d.at(&["boot_code", "bytes_444"]).and_then(Value::as_str), Some("2202"));
        let w = crate::load::writetable::plan(d, 8192 * 512).unwrap();
        assert_eq!(w[0].1[440..446], sector[440..446]);
        // (Nothing else there; the GPT disk has none.)
        assert!(v.at(&["storage", "disks", "0", "boot_code", "bytes_444"]).is_none());
    }

    // ---- dump, then load's plan of it -----------------------------------

    /// A 4 MiB GPT disk with `parts` (type, first LBA, last LBA), their
    /// GUIDs numbered in `disk`'s.
    fn gpt_disk(disk: u32, parts: &[(&str, u64, u64)]) -> Vec<u8> {
        use crate::parttable::build::{GptSpec, write_gpt};
        let guid = |n: usize| format!("bc000000-0000-4000-8000-{disk:08x}{n:04x}");
        let guids: Vec<String> = (0..=parts.len()).map(guid).collect();
        let mut img = vec![0u8; 8192 * 512];
        write_gpt(
            &mut img,
            512,
            &GptSpec {
                disk_guid: &guids[0],
                parts: parts
                    .iter()
                    .zip(&guids[1..])
                    .map(|(&(ty, first, last), g)| (ty, g.as_str(), first, last, 0, ""))
                    .collect(),
            },
        );
        img
    }

    const UFS_T: &str = "516e7cb6-6ecf-11d6-8ff8-00022d09712b";

    /// A UFS at `first` of `img`.
    fn put_ufs(img: &mut [u8], first: usize) {
        let ufs = probe::ufs::sample::image("");
        img[first * 512..first * 512 + ufs.len()].copy_from_slice(&ufs);
    }

    fn diskinfo(n: &str, ident: &str) -> String {
        format!(
            "{n}\n\t512         \t# sectorsize\n\t4194304     \t# mediasize in bytes (4.0M)\n\t{ident}  \t# Disk ident.\n"
        )
    }

    /// A UEFI FreeBSD on vtbd0: an ESP (p1, FAT16 with a loader in it) that
    /// no fstab line or mount names, and a UFS root (p2) that both name by
    /// `root`.  `data`: a second disk (its image), and the fstab and
    /// `mount -p` line of what is on it.  Also the ESP's bytes.
    fn uefi_ufs(
        tag: &str,
        root: &str,
        data: Option<(Vec<u8>, &str)>,
    ) -> (crate::testutil::Tree, crate::sys::FakeRunner, Vec<u8>) {
        let mut img = gpt_disk(0, &[(crate::parttable::ESP, 40, 2087), (UFS_T, 4096, 8150)]);
        let mut esp = probe::fat::sample::fat16(2048, 0x1a2b_3c4d, "EFI");
        esp[1000 * 512..1000 * 512 + 16].copy_from_slice(b"loader.efi bytes");
        img[40 * 512..2088 * 512].copy_from_slice(&esp);
        put_ufs(&mut img, 4096);
        let mut fstab = format!("{root}\t/\tufs\trw\t1\t1\n");
        let mut mount = format!("{root}\t/\tufs\trw\t1 1\n");
        let t = crate::testutil::Tree::new(tag);
        t.file("/dev/vtbd0", img);
        let mut r = crate::sys::FakeRunner::default()
            .with("sysctl -n machdep.bootmethod", "UEFI")
            .with("diskinfo -v vtbd0", &diskinfo("vtbd0", "S0"))
            .with(
                "dumpfs -m /dev/vtbd0p2",
                "# newfs command for /dev/vtbd0p2 (/dev/vtbd0p2)\nnewfs -O 2 -U -j -t /dev/vtbd0p2 \n",
            );
        let mut disks = "vtbd0".to_string();
        if let Some((image, line)) = data {
            t.file("/dev/vtbd1", image);
            disks += " vtbd1";
            r = r.with("diskinfo -v vtbd1", &diskinfo("vtbd1", "S1")).with(
                "dumpfs -m /dev/vtbd1p1",
                "# newfs command for /dev/vtbd1p1 (/dev/vtbd1p1)\nnewfs -O 2 -U -j -t /dev/vtbd1p1 \n",
            );
            fstab += &format!("{line}\t2\t2\n");
            mount += &format!("{line}\t2 2\n");
        }
        t.file("/etc/fstab", fstab);
        let r = r
            .with("sysctl -n kern.disks", &disks)
            .with("mount -p", &mount);
        (t, r, esp)
    }

    /// The dump of that system, load's plan of it onto vtbd4 (and vtbd5),
    /// and the plan's commands, one line each: stage, words, why.
    pub(in crate::other) fn dump_and_plan(
        t: &crate::testutil::Tree,
        r: crate::sys::FakeRunner,
    ) -> (Value, crate::load::commands::Built, Vec<String>) {
        let sys = Sys::new(t.root(), Box::new(r), true);
        let os = crate::osrel::parse("ID=freebsd\nVERSION_ID=\"15.1\"\n");
        let v = report(&sys, Family::FreeBsd, Some(&os), "2026-12-14T00:00:00Z");
        let (b, lines) = plan_of(&v, &[]);
        (v, b, lines)
    }

    /// load's plan of the dump V, as `dump_and_plan` gives it.
    pub(in crate::other) fn plan_of(
        v: &Value,
        more: &[&str],
    ) -> (crate::load::commands::Built, Vec<String>) {
        use crate::load::{Parsed, Stage, commands, layout::Layout, target::Mapping};
        let l = Layout::from_json(v.clone()).unwrap();
        let args: Vec<String> = ["l.json"].iter().chain(more).map(|a| (*a).to_string()).collect();
        let Ok(Parsed::Run(o)) = crate::load::parse_args(&args) else {
            unreachable!()
        };
        let pairs = l
            .disks
            .iter()
            .enumerate()
            .map(|(i, d)| (d.name.clone(), format!("vtbd{}", 4 + i)))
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
        .map(|(s, c)| {
            format!(
                "{s:?}: {} {} # {}",
                c.argv.join(" "),
                c.stdin.as_deref().unwrap_or(""),
                c.why.as_deref().unwrap_or("")
            )
        })
        .collect();
        (b, lines)
    }

    /// Audit other-1: an ESP nothing mounts (no /boot/efi line in fstab) is
    /// kept as its bytes, as holt/README.md says and as the labelled,
    /// illumos and Haiku dumps do, so load writes it back, loader and all,
    /// rather than running newfs_msdos on it.
    #[test]
    fn an_unmounted_freebsd_esp_is_imaged() {
        let (t, r, esp) = uefi_ufs("fbsd-esp", "/dev/vtbd0p2", None);
        let (v, b, lines) = dump_and_plan(&t, r);
        let p = v.at(&["storage", "disks", "0", "partitions", "0"]).unwrap();
        // The fixture: a FAT ESP, mounted nowhere.
        assert_eq!(
            p.at(&["content", "type"]).and_then(Value::as_str),
            Some("vfat")
        );
        assert_eq!(
            p.get("mounted_at"),
            Some(&Value::from(Vec::<String>::new()))
        );
        let on_esp: Vec<&String> = lines.iter().filter(|l| l.contains("vtbd4p1")).collect();
        assert!(
            p.get("esp_image").is_some(),
            "the unmounted ESP isn't in the dump (no esp_image for its {} bytes); dump warnings {:?}; plan problems {:?}, notes {:?}, commands on the new ESP {on_esp:#?}",
            esp.len(),
            v.get("warnings"),
            b.problems,
            b.notes
        );
    }

    /// A listing without an answer isn't "none" (audit 2026-12-22): a dump
    /// that can't list the disks ends, one disk or the mounts that give no
    /// answer are a warning, and a source needs every disk it can't rule
    /// out.
    #[test]
    fn a_dump_says_which_listing_gave_no_answer() {
        let dump = |lost: &str| {
            let (t, r, _) = uefi_ufs("fbsd-lost", "/dev/vtbd0p2", None);
            let mut r = r
                .with("sysctl -n kern.geom.conftxt", "")
                .with("swapctl -l", "");
            t.file("/etc/os-release", "ID=freebsd\nVERSION_ID=\"15.1\"\n");
            r.answers.remove(lost);
            let s = Sys::new(t.root(), Box::new(r), true);
            let v = crate::other::dump(&s, Family::FreeBsd, "2026-12-22T00:00:00Z", &[]);
            let needed = needed_by_system(&s, &["vtbd0".into(), "vtbd9".into()], false);
            (v, s.warnings(), needed.len())
        };
        let (v, w, needed) = dump("");
        assert!(
            v.is_ok() && !w.iter().any(|w| w.contains("gives no answer")),
            "{w:?}"
        );
        assert_eq!(needed, 1);
        let e = dump("sysctl -n kern.disks").0.unwrap_err();
        assert!(
            e.starts_with(
                "`sysctl -n kern.disks` gives no answer, so this system's disks can't be listed, "
            ),
            "{e}"
        );
        for cmd in ["diskinfo -v vtbd0", "mount -p", "swapctl -l"] {
            let (v, w, needed) = dump(cmd);
            let said = format!("`{cmd}` gives no answer: ");
            assert!(v.is_ok() && w.iter().any(|w| w.starts_with(&said)), "{w:?}");
            assert!(cmd != "mount -p" || needed == 2, "{needed}");
        }
        assert_eq!(dump("sysctl -n kern.geom.conftxt").2, 2);
    }

    /// An empty card reader, which can't be opened (ENXIO, as a socket on
    /// Linux), isn't a disk that gives no answer.
    #[cfg(target_os = "linux")]
    #[test]
    fn an_empty_card_reader_is_no_disk() {
        let t = crate::testutil::Tree::new("fbsd-empty");
        t.dir("/dev");
        let _reader = std::os::unix::net::UnixListener::bind(t.p("/dev/da0")).unwrap();
        let r = crate::sys::FakeRunner::default().with("sysctl -n kern.disks", "da0");
        let calls = std::rc::Rc::clone(&r.calls);
        let s = Sys::new(t.root(), Box::new(r), true);
        assert!(disks(&s).is_empty() && s.warnings().is_empty());
        assert_eq!(calls.borrow().len(), 2);
    }

    /// Audit other-2, and bsd-night U's a06: fstab names / by its UFS's
    /// fs_id (/dev/ufsid/ID; the dump resolves it).  newfs draws a new fs_id, so load must set the old
    /// one, rewrite the line or refuse; else the restored system stops at
    /// mountroot.
    #[test]
    fn a_ufsid_root_is_not_restored_under_a_new_id() {
        let id = "6a1b2c3d01020304"; // probe::ufs::sample's fs_id
        let (t, r, _) = uefi_ufs("fbsd-ufsid", &format!("/dev/ufsid/{id}"), None);
        let (v, b, lines) = dump_and_plan(&t, r);
        assert_eq!(
            v.at(&["storage", "fstab", "0", "resolves_to"])
                .and_then(Value::as_str),
            Some("vtbd0p2")
        );
        // Set (the ID, or its halves, in a command), rewritten or refused
        // (either names it).
        assert!(
            lines
                .iter()
                .chain(&b.problems)
                .any(|l| l.contains("ufsid") || l.contains(&id[..8])),
            "fstab names /dev/ufsid/{id}, and nothing in the plan keeps that name or refuses: problems {:?}, notes {:?}, commands {lines:#?}",
            b.problems,
            b.notes
        );
        // This line needs it: a failure stops load (else it is a warning).
        assert!(lines.iter().any(|l| l.contains(" ufs-id /dev/")), "{lines:#?}");
    }

    /// Audit other-4: a data file system fstab mounts from a device the
    /// dump can't resolve (a gmirror, a diskid name, a bsdlabel partition in
    /// an MBR slice) is mounted for the restore, or the plan refuses: else
    /// its files go into the root's file system and fstab names a device
    /// load never made.
    #[test]
    fn a_data_mount_the_dump_cannot_resolve_is_not_dropped() {
        let gpt = || {
            let mut img = gpt_disk(1, &[(UFS_T, 40, 8150)]);
            put_ufs(&mut img, 40);
            img
        };
        let bsdlabel = || {
            let mut img = vec![0u8; 8192 * 512];
            crate::parttable::build::mbr_entry(&mut img[..512], 0, 0, 0xa5, 64, 8000);
            img[510] = 0x55;
            img[511] = 0xaa;
            let mut slice = bsd_slice(8000, 0, &[(0, 16, 7000)]);
            put_ufs(&mut slice, 16);
            img[64 * 512..8064 * 512].copy_from_slice(&slice);
            img
        };
        let mut dropped = Vec::new();
        for (spec, image) in [
            ("/dev/mirror/data", gpt()),
            ("/dev/diskid/DISK-S1p1", gpt()),
            ("/dev/vtbd1s1a", bsdlabel()),
        ] {
            let line = format!("{spec}\t/data\tufs\trw");
            let (t, r, _) = uefi_ufs("fbsd-data", "/dev/vtbd0p2", Some((image, &line)));
            let (v, b, lines) = dump_and_plan(&t, r);
            let mounted = lines
                .iter()
                .any(|l| l.starts_with("Mount: ") && l.contains("/mnt/bko-target/data"));
            let refused = b
                .problems
                .iter()
                .any(|p| p.contains("/data") || p.contains(spec));
            if !mounted && !refused {
                dropped.push(format!(
                    "{spec}: not mounted and not refused; dump warnings {:?}; plan problems {:?}, notes {:?}",
                    v.get("warnings"),
                    b.problems,
                    b.notes
                ));
            }
        }
        assert!(dropped.is_empty(), "{dropped:#?}");
    }

    /// Bsd-night U, b05: `newfs /dev/vtbd1`, a UFS on a disk without a table.
    /// The dump had no newfs command for it, and load refused the layout.
    #[test]
    fn a_ufs_on_a_whole_disk_is_made_again() {
        let mut img = vec![0u8; 8192 * 512];
        put_ufs(&mut img, 0);
        let (t, r, _) = uefi_ufs(
            "fbsd-whole",
            "/dev/vtbd0p2",
            Some((img, "/dev/vtbd1\t/data\tufs\trw")),
        );
        let r = r.with(
            "dumpfs -m /dev/vtbd1",
            "# newfs command for /dev/vtbd1 (/dev/vtbd1)\nnewfs -O 2 -U /dev/vtbd1 \n",
        );
        let (v, b, lines) = dump_and_plan(&t, r);
        assert!(b.problems.is_empty(), "{:?}", b.problems);
        assert_eq!(
            v.at(&["storage", "disks", "1", "newfs"]).and_then(Value::as_str),
            Some("newfs -O 2 -U DEVICE")
        );
        let has = |x: &str| lines.iter().any(|l| l.contains(x));
        assert!(has("newfs -O 2 -U /dev/vtbd5"), "{lines:#?}");
        assert!(has(" ufs-id --may-fail /dev/vtbd5 6a1b2c3d01020304"), "{lines:#?}");
        assert!(has("/mnt/bko-target/data"), "{lines:#?}");
    }

    /// Bsd-night U, b03: a root that fstab mounts `ro` (an appliance's):
    /// load's `mount -o defaults` failed after the wipe ("mount option
    /// <defaults> is unknown").
    #[test]
    fn no_mount_by_defaults() {
        let (t, r, _) = uefi_ufs("fbsd-ro", "/dev/vtbd0p2", None);
        t.file("/etc/fstab", "/dev/vtbd0p2\t/\tufs\tro\t1\t1\n");
        let (_, b, lines) = dump_and_plan(&t, r);
        assert!(b.problems.is_empty(), "{:?}", b.problems);
        let want = "mount -t ufs -o rw /dev/vtbd4p2 /mnt/bko-target";
        assert!(lines.iter().any(|l| l.contains(want)), "{lines:#?}");
    }

    /// The dump of a FreeBSD with content of type TY on a second disk's only
    /// partition, vtbd1p1, and its plan.
    pub(in crate::other) fn beside(ty: &str) -> (Value, crate::load::commands::Built, Vec<String>) {
        let img = gpt_disk(1, &[("0fc63daf-8483-4772-8e79-3d69d8477de4", 40, 8150)]);
        let (t, r, _) = uefi_ufs("fbsd-beside", "/dev/vtbd0p2", Some((img, "")));
        let (mut v, _, _) = dump_and_plan(&t, r);
        let c = crate::json::parse(&format!(r#"{{"type": "{ty}", "label": "theirs"}}"#)).unwrap();
        v.at_mut(&["storage", "disks", "1", "partitions", "0"]).unwrap().put("content", c);
        let (b, lines) = plan_of(&v, &[]);
        (v, b, lines)
    }

    /// Bsd-night U, f03: loader.conf's vfs.root.mountfrom names the root, and
    /// fstab has no line for it: load refused the layout.
    #[test]
    fn a_root_that_fstab_does_not_list() {
        // (And with no fstab at all: a jail host's appliance image.)
        for fstab in [Some("proc\t/proc\tprocfs\trw\t0\t0\n"), Some(""), None] {
            let (t, r, _) = uefi_ufs("fbsd-noroot", "/dev/vtbd0p2", None);
            std::fs::remove_file(t.p("/etc/fstab")).unwrap();
            if let Some(x) = fstab {
                t.file("/etc/fstab", x);
            }
            let (v, b, lines) = dump_and_plan(&t, r);
            assert!(b.problems.is_empty(), "{fstab:?}: {:?}", b.problems);
            let want = "mount -t ufs -o rw /dev/vtbd4p2 /mnt/bko-target ";
            assert!(lines.iter().any(|l| l.contains(want)), "{fstab:?}: {lines:#?}");
            // (What the look into the backup before the wipe asks for, and
            // the look into the tree after the copy: a file it has.)
            let marker = if fstab.is_some_and(|x| !x.is_empty()) { "etc/fstab" } else { "etc/rc" };
            assert_eq!(crate::other::restored_marker(&v), marker);
            let said = "fstab has no line for /: vtbd0p2, ";
            assert!(b.notes.iter().any(|n| n.starts_with(said)), "{:?}", b.notes);
        }
    }

    /// Bsd-night U: a UFS mounted by hand came back empty, its files in the
    /// root's /data, and nothing said so.
    #[test]
    fn a_mount_by_hand_gets_its_files_back() {
        let mut img = gpt_disk(1, &[(UFS_T, 40, 8150)]);
        put_ufs(&mut img, 40);
        let line = "/dev/vtbd1p1\t/data\tufs\trw,acls";
        let (t, r, _) = uefi_ufs("fbsd-hand", "/dev/vtbd0p2", Some((img, line)));
        t.file("/etc/fstab", "/dev/vtbd0p2\t/\tufs\trw\t1\t1\n");
        let (_, b, lines) = dump_and_plan(&t, r);
        assert!(b.problems.is_empty(), "{:?}", b.problems);
        let want = "mount -t ufs -o rw,acls /dev/vtbd5p1 /mnt/bko-target/data";
        assert!(lines.iter().any(|l| l.contains(want)), "{lines:#?}");
        let said = "the ufs on vtbd1p1 was mounted at /data when the dump was made, though fstab has no line for it";
        assert!(b.notes.iter().any(|n| n.starts_with(said)), "{:?}", b.notes);
    }

    /// Bsd-night U, h07: a `noauto` line that wasn't mounted, with files in
    /// its directory: they went into its new file system, and the root lost
    /// them.  One mounted at another place by hand gets its own there.
    #[test]
    fn a_line_not_mounted_at_the_dump() {
        let mut img = gpt_disk(1, &[(UFS_T, 40, 8150)]);
        put_ufs(&mut img, 40);
        let line = "/dev/vtbd1p1\t/usb\tufs\trw,noauto";
        let (t, r, _) = uefi_ufs("fbsd-off", "/dev/vtbd0p2", Some((img, line)));
        let answers = r.answers;
        let root = "/dev/vtbd0p2\t/\tufs\trw\t1 1\n";
        let mounted = |b: &crate::load::commands::Built| -> Vec<String> {
            let all = b.stage(crate::load::Stage::Mount).iter();
            all.filter(|c| c.argv[0] == "mount")
                .map(|c| c.argv.last().unwrap().clone())
                .collect()
        };
        let elsewhere = format!("{root}/dev/vtbd1p1\t/here\tufs\trw\t0 0\n");
        // (g03: /usb mounted, and the ESP over it.)
        let covered = format!("{root}/dev/vtbd1p1\t/usb\tufs\trw\t0 0\n/dev/vtbd0p1\t/usb\tmsdosfs\trw\t0 0\n");
        let off = |then: &str| {
            format!("fstab's /usb (vtbd1p1) wasn't mounted when the dump was made: {then}; ")
        };
        for (mounts, at, said, lost) in [
            (root, None, off("it isn't for the restore either"), "was mounted nowhere"),
            (&elsewhere, Some("/here"), off("its files come back through /here, where it was mounted"), ""),
            (&covered, Some("/usb"), "another file system was mounted over fstab's /usb (vtbd1p1) when the dump was made: ".into(), "was covered by another mount"),
        ] {
            let mut r = crate::sys::FakeRunner::default();
            r.answers.clone_from(&answers);
            let (_, b, _) = dump_and_plan(&t, r.with("mount -p", mounts));
            assert!(b.problems.is_empty(), "{:?}", b.problems);
            let noted = |start: &str| b.notes.iter().any(|n| n.starts_with(start));
            let anew = "vtbd1p1: WARNING: its ufs is made anew, EMPTY: it ";
            assert_eq!(noted(anew), !lost.is_empty(), "{:?}", b.notes);
            assert!(noted(&format!("{anew}{lost}")) || lost.is_empty(), "{:?}", b.notes);
            assert!(noted(&said), "{:?}", b.notes);
            // (Of what another mount hid, one note, not `hidden_text`'s too.)
            assert!(!b.notes.iter().any(|n| n.contains("was hidden when the dump was made")), "{:?}", b.notes);
            let want = ["/mnt/bko-target".to_string()].into_iter();
            let want: Vec<String> = want.chain(at.map(|a| format!("/mnt/bko-target{a}"))).collect();
            assert_eq!(mounted(&b), want);
        }
    }

    /// fstab names its place through a link (/link is one to /), and another file system
    /// was mounted over it by hand: that one's files went onto fstab's, while a note said
    /// that fstab's comes back empty.
    #[test]
    fn a_line_through_a_link_that_another_mount_covered() {
        let mut img = gpt_disk(1, &[(UFS_T, 40, 4000), (UFS_T, 4096, 8150)]);
        put_ufs(&mut img, 40);
        put_ufs(&mut img, 4096);
        for file in ["/data", "/link/data"] {
            let line = format!("/dev/vtbd1p1\t{file}\tufs\trw");
            let (t, r, _) = uefi_ufs("fbsd-link", "/dev/vtbd0p2", Some((img.clone(), &line)));
            let r = r.with(
                "dumpfs -m /dev/vtbd1p2",
                "# newfs command for /dev/vtbd1p2 (/dev/vtbd1p2)\nnewfs -O 2 -U -j -t /dev/vtbd1p2 \n",
            );
            let mounts = "/dev/vtbd0p2\t/\tufs\trw\t1 1\n/dev/vtbd1p1\t/data\tufs\trw\t2 2\n/dev/vtbd1p2\t/data\tufs\trw\t0 0\n";
            let r = r.with("mount -p", mounts);
            let answers = r.answers.clone();
            let (v, b, lines) = dump_and_plan(&t, r);
            assert!(b.problems.is_empty(), "{file}: {:?}", b.problems);
            let on_data: Vec<&String> = lines.iter().filter(|l| l.contains(" /mnt/bko-target/data ") && l.contains("mount -t")).collect();
            let want = "Mount: mount -t ufs -o rw /dev/vtbd5p2 /mnt/bko-target/data  # vtbd1p2: mounted by no fstab line";
            assert_eq!(on_data, [want], "{file}");
            for want in [
                format!("vtbd1p1: WARNING: its ufs is made anew, EMPTY: it was covered by another mount when the dump was made (fstab's line for {file}), "),
                "another file system was mounted over fstab's /data (vtbd1p1) when the dump was made: the backup has that one's files, and they go back onto it; ".into(),
                "the ufs on vtbd1p2 was mounted at /data when the dump was made, though fstab has no line for it: mounted there for the restore, so that its files go back on it; ".into(),
            ] {
                let said = b.notes.iter().filter(|n| n.starts_with(&want)).count();
                assert_eq!(said, 1, "{file}: {want}: {:?}", b.notes);
            }
            // (Onto its own disk: refused, as before.)
            let l = crate::load::layout::Layout::from_json(v).unwrap();
            let p = only_copies(&t, &answers, &l, &img, &[("vtbd1", "vtbd1")], &[]);
            let p: Vec<_> = p.iter().map(|p| (p.str_field("dev"), p.str_field("why"))).collect();
            assert_eq!(p, [(Some("vtbd1p1"), Some("hidden"))], "{file}");
        }
    }

    /// The dump, the plan and the refusal have one rule for what hides a partition
    /// (`is_covered`): a nullfs of its own place doesn't; one on that place, or on a
    /// directory above it, does, though the partition is mounted for the restore.
    #[test]
    fn a_ufs_under_a_nullfs_is_refused_where_the_dump_warns() {
        let mut img = gpt_disk(1, &[(UFS_T, 40, 8150)]);
        put_ufs(&mut img, 40);
        let line = "/dev/vtbd1p1\t/srv/data\tufs\trw";
        for listed in [true, false] {
            let (t, r, _) = uefi_ufs("fbsd-nullfs", "/dev/vtbd0p2", Some((img.clone(), line)));
            let answers = r.answers;
            let fstab = if listed { format!("{line}\t2\t2\n") } else { String::new() };
            t.file("/etc/fstab", format!("/dev/vtbd0p2\t/\tufs\trw\t1\t1\n{fstab}"));
            for (over, hid) in [("/srv/data\t/srv/data", false), ("/home\t/srv/data", true), ("/home\t/srv", true)] {
                let mounts = format!("/dev/vtbd0p2\t/\tufs\trw\t1 1\n{line}\t0 0\n{over}\tnullfs\trw\t0 0\n");
                let mut r = crate::sys::FakeRunner::default();
                r.answers.clone_from(&answers);
                t.file("/dev/vtbd1", img.clone());
                let (v, b, _) = dump_and_plan(&t, r.with("mount -p", &mounts));
                let what = format!("{over:?} {listed}");
                assert!(b.problems.is_empty(), "{what}: {:?}", b.problems);
                let warned = v.arr_at(&["warnings"]).iter().filter_map(Value::as_str).any(|w| w.starts_with("/dev/vtbd1p1 is mounted at /srv/data, and "));
                assert_eq!(warned, hid, "{what}");
                let there = b.stage(crate::load::Stage::Mount).iter().any(|c| c.argv.last().is_some_and(|x| x == "/mnt/bko-target/srv/data"));
                // (As before 2026-12-29: by hand, not with another at the same place.)
                assert_eq!(there, listed || over.ends_with("/srv"), "{what}");

                let of = |s: &str| b.notes.iter().filter(|n| n.contains(s)).count();
                assert_eq!(of("vtbd1p1: WARNING: its ufs is made anew, "), usize::from(hid), "{what}: {:?}", b.notes);
                let into = "made anew, without its files: it was covered by another mount when the dump was made";
                assert_eq!(of(into), usize::from(hid && there), "{what}: {:?}", b.notes);
                assert_eq!(of("what the backup has at /srv/data, the other mount's files, goes into it instead"), usize::from(hid && there), "{what}: {:?}", b.notes);
                assert_eq!(of("its files go back on it"), 0, "{what}: {:?}", b.notes);
                assert_eq!(of("and what the backup has there, another mount's files, goes onto it"), usize::from(hid && there && !listed), "{what}: {:?}", b.notes);
                assert_eq!(of("so it comes back empty, and its files, which the backup has, go into the file system below /srv/data"), usize::from(!hid && !listed), "{what}: {:?}", b.notes);

                let l = crate::load::layout::Layout::from_json(v).unwrap();
                let p = only_copies(&t, &answers, &l, &img, &[("vtbd1", "vtbd1")], &[]);
                assert_eq!(p.len(), usize::from(hid), "{what}: {p:?}");
                if hid {
                    assert_eq!((p[0].str_field("dev"), p[0].str_field("why")), (Some("vtbd1p1"), Some("hidden")), "{what}");
                    assert!(p[0].contains("another mount covered it when the dump was made"), "{what}: {}", p[0].text);
                }
            }
        }
    }

    /// The second review: fstab has `noauto /mnt` for a disk that isn't there,
    /// and a UFS was mounted there by hand: it came back empty, its files in
    /// the root, and nothing said so.
    #[test]
    fn a_disk_mounted_where_fstab_has_an_absent_one() {
        let mut img = gpt_disk(1, &[(UFS_T, 40, 8150)]);
        put_ufs(&mut img, 40);
        for (line, kind) in [("/dev/da9p1", "ufs"), ("/dev/ufs/stick", "ufs"), ("nas:/x", "nfs")] {
            let hand = Some((img.clone(), "/dev/vtbd1p1\t/mnt\tufs\trw"));
            let (t, r, _) = uefi_ufs("fbsd-absent", "/dev/vtbd0p2", hand);
            t.file(
                "/etc/fstab",
                format!("/dev/vtbd0p2\t/\tufs\trw\t1\t1\n{line}\t/mnt\t{kind}\trw,noauto\t0\t0\n"),
            );
            let (_, b, lines) = dump_and_plan(&t, r);
            assert!(b.problems.is_empty(), "{:?}", b.problems);
            let on_mnt: Vec<&String> = lines
                .iter()
                .filter(|l| l.contains("Mount: mount ") && l.contains("/mnt/bko-target/mnt"))
                .collect();
            let want = "Mount: mount -t ufs -o rw /dev/vtbd5p1 /mnt/bko-target/mnt ";
            assert!(on_mnt.len() == 1 && on_mnt[0].starts_with(want), "{line}: {lines:#?}");
        }
    }

    /// The second review: a gmirror mounted by hand at another UFS's noauto
    /// line: its files went onto that UFS.
    #[test]
    fn a_mirror_mounted_at_another_ones_line() {
        let mut img = gpt_disk(1, &[(UFS_T, 40, 4000), (UFS_T, 4096, 8150)]);
        put_ufs(&mut img, 40);
        put_ufs(&mut img, 4096);
        let line = "/dev/vtbd1p1\t/data\tufs\trw,noauto";
        let (t, r, _) = uefi_ufs("fbsd-mirror-off", "/dev/vtbd0p2", Some((img, line)));
        let r = r
            .with(
                "sysctl -n kern.geom.conftxt",
                "0 DISK vtbd1 4194304 512 hd 16 sc 63\n1 PART vtbd1p2 2076160 512 i 2 o 2097152 ty freebsd-ufs xs GPT\n2 MIRROR mirror/data 2075648 512\n",
            )
            .with("mount -p", "/dev/vtbd0p2\t/\tufs\trw\t1 1\n/dev/mirror/data\t/data\tufs\trw\t0 0\n");
        let (_, b, lines) = dump_and_plan(&t, r);
        assert!(!lines.iter().any(|l| l.contains("/dev/vtbd5p1 /mnt/bko-target/data")), "{lines:#?}");
        let said = "something else was mounted over fstab's /data (vtbd1p1) when the dump was made, a gmirror(8) volume, which load doesn't make: ";
        assert!(b.notes.iter().any(|n| n.starts_with(said)), "{:?}", b.notes);
    }

    /// `only_copy_problems` of a restore of L onto the disks of T, mapped as
    /// PAIRS, with IMG on vtbd1 now.
    fn only_copies(
        t: &crate::testutil::Tree,
        answers: &std::collections::HashMap<String, String>,
        l: &crate::load::layout::Layout,
        img: &[u8],
        pairs: &[(&str, &str)],
        more: &[&str],
    ) -> Vec<crate::load::codes::Problem> {
        use crate::load::{Parsed, commands, target::Mapping, unbacked};
        t.file("/dev/vtbd1", img.to_vec());
        t.file("/dev/vtbd1p1", img[40 * 512..8151 * 512].to_vec());
        if img.iter().all(|b| *b == 0) {
            std::fs::remove_file(t.p("/dev/vtbd1p1")).unwrap();
        }
        let mut r = crate::sys::FakeRunner::default();
        r.answers.clone_from(answers);
        let sys = Sys::new(t.root(), Box::new(r.with("mount -p", "")), true);
        let mut args = vec!["l.json".to_string()];
        for (from, to) in pairs {
            args.extend(["--map".into(), format!("{from}={to}"), "--erase".into(), (*to).into()]);
        }
        args.extend(more.iter().map(|a| (*a).to_string()));
        let Ok(Parsed::Run(o)) = crate::load::parse_args(&args) else {
            unreachable!()
        };
        let pairs = pairs.iter().map(|(a, b)| ((*a).to_string(), (*b).to_string())).collect();
        let m = Mapping { pairs, ..Mapping::default() };
        let b = commands::build(l, &o, &m);
        assert!(!b.problems.iter().any(|p| p.contains("--accept-empty")), "{:?}", b.problems);
        let system = crate::other::load::scan(&sys, Family::FreeBsd, &o, &[]);
        unbacked::only_copy_problems(Some(Family::FreeBsd), l, &o, &sys, &system, &m, &b)
    }

    /// The last review: what the dump doesn't recognise (Windows' BitLocker,
    /// Apple's file systems) had no warning, and no refusal onto its own disk.
    /// Not what holds no files by its type, nor a blank partition.
    #[test]
    fn the_only_copy_of_what_the_dump_does_not_know() {
        let head = |at: usize, x: &[u8]| {
            let mut b = vec![0u8; 4096];
            b[at..at + x.len()].copy_from_slice(x);
            b
        };
        const DATA: &str = "ebd0a0a2-b9e5-4433-87c0-68b6b72699c7";
        const APFS: &str = "7c3457ef-0000-11aa-aa11-00306543ecac";
        const MSR: &str = "e3c9e316-0b5c-4db8-817d-f92df00215ae";
        let other = "something that bko-holt doesn't recognise";
        for (ty, on, holds) in [
            (DATA, head(3, b"-FVE-FS-"), Some("BitLocker")),
            (APFS, head(32, b"NXSB"), Some("APFS")),
            (APFS, head(1024, b"H+\0\x04"), Some("HFS+")),
            (UFS_T, vec![0x5a; 8192], Some(other)),
            (UFS_T, vec![0; 512], None),
            (MSR, vec![0x5a; 8192], None),
            (FREEBSD_BOOT, vec![0x5a; 8192], None),
            ("516e7cb5-6ecf-11d6-8ff8-00022d09712b", vec![0x5a; 8192], None),
        ] {
            let mut img = gpt_disk(1, &[(ty, 40, 8150)]);
            img[40 * 512..40 * 512 + on.len()].copy_from_slice(&on);
            let (t, r, _) = uefi_ufs("fbsd-unknown", "/dev/vtbd0p2", Some((img.clone(), "")));
            t.file("/etc/fstab", "/dev/vtbd0p2\t/\tufs\trw\t1\t1\n");
            let r = r.with("mount -p", "/dev/vtbd0p2\t/\tufs\trw\t1 1\n");
            let answers = r.answers.clone();
            let (v, b, _) = dump_and_plan(&t, r);
            let of = |all: &[Value]| -> Vec<String> {
                let all = all.iter().filter_map(Value::as_str);
                all.filter(|w| w.starts_with("vtbd1p1: ")).map(str::to_string).collect()
            };
            let w = of(v.arr_at(&["warnings"]));
            let n: Vec<_> = b.notes.iter().filter(|n| n.starts_with("vtbd1p1: WARNING: ")).collect();
            let l = crate::load::layout::Layout::from_json(v).unwrap();
            let said = |img: &[u8], pairs: &[(&str, &str)], more: &[&str]| {
                only_copies(&t, &answers, &l, img, pairs, more)
            };
            let own = [("vtbd1", "vtbd1")];
            let p = said(&img, &own, &[]);
            let Some(holds) = holds else {
                assert!(p.is_empty() && w.is_empty() && n.is_empty(), "{ty}: {p:?} {w:?} {n:?}");
                // Something is there since the dump: it isn't what that held.
                let mut later = img.clone();
                later[40 * 512..8151 * 512].fill(0x5a);
                let p = said(&later, &own, &[]);
                if ty != UFS_T {
                    assert!(p.is_empty(), "{ty}: {p:?}");
                    continue;
                }
                let starts = "vtbd1p1: the dump names nothing on it, but something is on /dev/vtbd1p1, its place, now; ";
                assert!(p.len() == 1 && p[0].starts_with(starts) && !p[0].contains("held"), "{p:?}");
                assert!(said(&later, &own, &["--accept-empty", "vtbd1p1"]).is_empty());
                continue;
            };
            assert!(w.len() == 1 && w[0].starts_with(&format!("vtbd1p1: it holds {holds}: ")), "{w:?}");
            assert!(n.len() == 1 && n[0].contains(&format!("it holds {holds}, and comes back EMPTY")), "{n:?}");
            assert_eq!(p.len(), 1, "{holds}: {p:?}");
            let starts = format!("vtbd1p1: it held {holds}, and /dev/vtbd1p1, its place, isn't blank right now, but ");
            assert!(p[0].starts_with(&starts) && p[0].contains("--accept-empty vtbd1p1"), "{p:?}");
            assert!(said(&img, &own, &["--accept-empty", "vtbd1p1"]).is_empty());
            // An earlier restore's, whose partition is empty; a new disk; and
            // another disk (by its serial number) with something there.
            let mut empty = img.clone();
            empty[40 * 512..8151 * 512].fill(0);
            assert!(said(&empty, &own, &[]).is_empty());
            assert!(said(&vec![0; img.len()], &own, &[]).is_empty());
            assert!(said(&img, &[("vtbd1", "vtbd0")], &[]).is_empty());
            // The two disks swapped.
            assert_eq!(said(&img, &[("vtbd0", "vtbd1"), ("vtbd1", "vtbd0")], &[]).len(), 1);
        }
    }

    /// The last review: a GELI provider that nothing had attached, on a disk
    /// that --map gives to another one of the source, went with only a warning:
    /// it has no UUID, and was looked for on its own disk's target alone.
    #[test]
    fn the_only_copy_of_a_geli_provider_on_swapped_disks() {
        let mut img = gpt_disk(1, &[(UFS_T, 40, 8150)]);
        let geli = probe::geli::sample::guest((8150 - 40 + 1) * 512);
        img[40 * 512..8151 * 512].copy_from_slice(&geli);
        let (t, r, _) = uefi_ufs("fbsd-swapped", "/dev/vtbd0p2", Some((img.clone(), "")));
        t.file("/etc/fstab", "/dev/vtbd0p2\t/\tufs\trw\t1\t1\n");
        let r = r.with("mount -p", "/dev/vtbd0p2\t/\tufs\trw\t1 1\n");
        let answers = r.answers.clone();
        let (v, _, _) = dump_and_plan(&t, r);
        let l = crate::load::layout::Layout::from_json(v).unwrap();
        let said = |pairs: &[(&str, &str)]| only_copies(&t, &answers, &l, &img, pairs, &[]);
        let p = said(&[("vtbd0", "vtbd1"), ("vtbd1", "vtbd0")]);
        assert!(p.len() == 1 && p[0].starts_with("vtbd1p1: its GELI provider is on /dev/vtbd1p1 right now"), "{p:?}");
        assert_eq!(said(&[("vtbd1", "vtbd1")]).len(), 1);
        assert!(said(&[("vtbd1", "vtbd0")]).is_empty());
    }

    /// The saved dumps of healthy FreeBSD, GhostBSD and HardenedBSD systems
    /// have nothing of that kind.
    #[test]
    fn saved_dumps_hold_nothing_unknown() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/corpus");
        let mut n = 0;
        for e in std::fs::read_dir(dir).unwrap() {
            let p = e.unwrap().path().join("src.json");
            let Some(v) = std::fs::read_to_string(&p).ok().and_then(|t| crate::json::parse(&t).ok()) else {
                continue;
            };
            if Family::of_layout(&v) == Some(Family::FreeBsd) {
                n += 1;
                let unknown = crate::other::geom::unknown(&v);
                let unknown: Vec<_> = unknown.iter().map(|(x, ..)| &x.dev).collect();
                let lost = crate::other::geom::lost(&v);
                let lost: Vec<_> = lost.iter().map(|(x, ..)| &x.dev).collect();
                assert!(unknown.is_empty() && lost.is_empty(), "{}: {unknown:?} {lost:?}", p.display());
            }
        }
        assert!(n >= 8, "{n}");
    }

    /// The second review: a FreeBSD beside a Linux, restored onto its own disk
    /// with --erase: the only copy of the Linux went with only a warning.  And a
    /// UFS, a FAT or a GELI provider that nothing had mounted.  Onto a new disk
    /// that has nothing of it the plan only warns.
    #[test]
    fn the_only_copy_on_the_sources_own_disk() {
        use crate::load::layout::Layout;
        const ID: &str = "11111111-2222-4333-8444-555555555555";
        let mut ntfs = vec![0u8; 65536];
        ntfs[3..11].copy_from_slice(b"NTFS    ");
        ntfs[11..13].copy_from_slice(&512u16.to_le_bytes());
        ntfs[13] = 8;
        ntfs[0x28..0x30].copy_from_slice(&8000u64.to_le_bytes());
        ntfs[0x48..0x50].copy_from_slice(&0x0123_4567_89ab_cdefu64.to_le_bytes());
        ntfs[510..512].copy_from_slice(&[0x55, 0xaa]);
        let size = (8150 - 40 + 1) * 512;
        for (what, on, refused) in [
            ("ext4", probe::ext::sample::image(4, 0x40, 0, "linux"), true),
            ("xfs", probe::xfs::sample::image("linux"), true),
            ("btrfs", probe::btrfs::sample::image("linux", 1), true),
            ("ntfs", ntfs, true),
            ("crypto_LUKS", probe::luks::sample::luks2_plain(ID, ""), true),
            ("linux_raid_member", probe::md::sample::v1(1 << 20, 4096, "pc:0", 1, 0, 0), true),
            ("LVM2_member", probe::lvm::sample::pv(4096, 1 << 20), true),
            ("ufs", probe::ufs::sample::image("old"), true),
            ("geli", probe::geli::sample::guest(size), true),
            ("swap", probe::misc::sample::swap(256, ""), false),
        ] {
            let mut img = gpt_disk(1, &[("0fc63daf-8483-4772-8e79-3d69d8477de4", 40, 8150)]);
            let n = on.len().min(size);
            img[40 * 512..40 * 512 + n].copy_from_slice(&on[..n]);
            let part = img[40 * 512..8151 * 512].to_vec();
            let (t, r, _) = uefi_ufs("fbsd-own", "/dev/vtbd0p2", Some((img.clone(), "")));
            t.file("/etc/fstab", "/dev/vtbd0p2\t/\tufs\trw\t1\t1\n");
            t.file("/dev/vtbd1p1", part);
            let r = r.with("mount -p", "/dev/vtbd0p2\t/\tufs\trw\t1 1\n");
            let answers = r.answers.clone();
            let (v, _, _) = dump_and_plan(&t, r);
            let its = v.at(&["storage", "disks", "1", "partitions", "0", "content", "type"]);
            assert_eq!(its.and_then(Value::as_str), Some(what));
            let l = Layout::from_json(v).unwrap();
            // The disk now: as it was, or new and empty.
            let said = |img: &[u8], more: &[&str]| {
                only_copies(&t, &answers, &l, img, &[("vtbd1", "vtbd1")], more)
            };
            let p = said(&img, &[]);
            assert_eq!(p.len(), usize::from(refused), "{what}: {p:?}");
            for p in &p {
                assert!(p.starts_with("vtbd1p1: ") && p.contains("/dev/vtbd1p1 right now"), "{what}: {p}");
                assert!(p.contains("only copy") && p.contains("--accept-empty vtbd1p1"), "{what}: {p}");
            }
            if refused {
                assert!(said(&img, &["--accept-empty", "vtbd1p1"]).is_empty(), "{what}");
            }
            assert!(said(&vec![0; img.len()], &[]).is_empty(), "{what}");

            // With something mounted by FUSE, from a device that the dump can't
            // say: refused all the same, but not as what no backup has.
            let mut r = crate::sys::FakeRunner::default();
            r.answers.clone_from(&answers);
            t.file("/dev/vtbd1", img.clone());
            let mounts = "/dev/vtbd0p2\t/\tufs\trw\t1 1\n/dev/fuse\t/mnt/win\tfusefs\trw\t0 0\n";
            let (v, b, _) = dump_and_plan(&t, r.with("mount -p", mounts));
            let maybe = ["ext4", "xfs", "btrfs", "ntfs"].contains(&what);
            let fuse = "something was mounted by FUSE when the dump was made, and the dump can't say from which device";
            let w: Vec<&str> = v.arr_at(&["warnings"]).iter().filter_map(Value::as_str).filter(|w| w.starts_with("vtbd1p1: its ")).collect();
            let n: Vec<&String> = b.notes.iter().filter(|n| n.starts_with("vtbd1p1: WARNING: its ")).collect();
            let l = Layout::from_json(v.clone()).unwrap();
            let after = only_copies(&t, &answers, &l, &img, &[("vtbd1", "vtbd1")], &[]);
            assert_eq!(after.len(), p.len(), "{what}: {after:?}");
            if maybe {
                assert!(w.len() == 1 && w[0].contains(&format!("is another system's, and {fuse}: this may be the only copy")), "{what}: {w:?}");
                assert!(n.len() == 1 && n[0].contains(&format!("comes back EMPTY: {fuse}, so this may be the only copy of what was on it; FreeBSD can't make one")), "{what}: {n:?}");
                assert!(after[0].contains(&format!("right now, as the dump found it, but {fuse}: this may be its only copy, and the restore would erase it")), "{what}: {}", after[0].text);
                assert_eq!((after[0].str_field("why"), after[0].field("undated")), (Some("fuse"), Some(&Value::Bool(true))), "{what}");
                assert!(!after[0].contains("no backup"), "{what}: {}", after[0].text);
            } else {
                assert!(!w.iter().any(|w| w.contains("FUSE")) && !n.iter().any(|n| n.contains("FUSE")), "{what}: {w:?} {n:?}");
                let texts = |p: &[crate::load::codes::Problem]| p.iter().map(|p| p.text.clone()).collect::<Vec<_>>();
                assert_eq!(texts(&after), texts(&p), "{what}");
            }
        }
    }

    /// What hides a mount: another one at its place or above it, a nullfs too; but
    /// neither a unionfs, nor the same file system again, nor a nullfs of the place
    /// itself, which show its files.
    #[test]
    fn a_mount_is_covered_by_another_over_it() {
        for (source, ty, at, hid) in [
            ("/usr", "nullfs", "/a/srv", true),
            ("/usr", "nullfs", "/a", true),
            ("/a/srv/part", "nullfs", "/a/srv", true),
            ("/a/srv", "nullfs", "/a/srv", false),
            ("/a/srv", "nullfs", "/a/srv/below", false),
            ("/a", "nullfs", "/a", true),
            ("/dev/ufs/x", "ufs", "/a", true),
            ("/dev/ufs/x", "ufs", "/a/sr", false),
            ("<above>:/x", "unionfs", "/a/srv", false),
            ("tank/srv", "zfs", "/a/srv", false),
        ] {
            assert_eq!(covers((source, ty, at), ("tank/srv", "/a/srv")), hid, "{source} {at}");
        }
    }

    /// A data disk mounted by hand where fstab has a noauto line for the ESP:
    /// its files went onto the ESP.  With nothing mounted there, the ESP is
    /// (the boot stage needs it).
    #[test]
    fn a_disk_mounted_where_fstab_has_the_esp() {
        let mut img = gpt_disk(1, &[(UFS_T, 40, 8150)]);
        put_ufs(&mut img, 40);
        let line = "/dev/vtbd0p1\t/boot/efi\tmsdosfs\trw,noauto";
        let (t, r, _) = uefi_ufs("fbsd-espline", "/dev/vtbd0p2", Some((img, line)));
        let answers = r.answers;
        let root = "/dev/vtbd0p2\t/\tufs\trw\t1 1\n";
        for there in [None, Some("/dev/vtbd1p1\t/boot/efi\tufs\trw\t0 0\n")] {
            let mut r = crate::sys::FakeRunner::default();
            r.answers.clone_from(&answers);
            let mounts = format!("{root}{}", there.unwrap_or_default());
            let (_, b, _) = dump_and_plan(&t, r.with("mount -p", &mounts));
            assert!(b.problems.is_empty(), "{:?}", b.problems);
            let at: Vec<&str> = b
                .stage(crate::load::Stage::Mount)
                .iter()
                .filter(|c| c.argv[0] == "mount" && c.argv.last().unwrap().ends_with("/boot/efi"))
                .map(|c| c.argv[2].as_str())
                .collect();
            let want = if there.is_some() { "ufs" } else { "msdosfs" };
            assert_eq!(at, [want], "{:?}", b.notes);
            // (The other disk is no EFI partition without a loader.)
            let looks = b.stage(crate::load::Stage::Boot).iter();
            let looks = looks.filter(|c| c.argv.iter().any(|a| a.contains("has no loader on it")));
            assert_eq!(looks.count(), usize::from(there.is_none()));
        }
    }

    /// The join of BSD night's Z and U: a UFS on a ZFS volume that fstab names
    /// by its label is made again, so it isn't refused as one on none of the
    /// disks.  One on a partition of a volume, which isn't made, still is.
    #[test]
    fn a_ufs_on_a_volume_by_its_label_is_no_unplaced_mount() {
        let (t, r, _) = uefi_ufs("fbsd-zvol-label", "/dev/vtbd0p2", None);
        let lines = "/dev/vtbd0p2\t/\tufs\trw\t1 1\n/dev/ufs/vola\t/a\tufs\trw\t2 2\n/dev/ufs/inner\t/b\tufs\trw\t2 2\n";
        t.file("/etc/fstab", lines);
        let r = r
            .with("mount -p", lines)
            .with("glabel status -s", "  ufs/vola  N/A  zvol/vm/a\n  ufs/inner  N/A  zvol/vm/bp1\n")
            .with("zfs list -H -o name vm/a", "vm/a\n");
        let (v, _, _) = dump_and_plan(&t, r);
        let unplaced: Vec<&str> = v
            .arr_at(&["storage", "mounts"])
            .iter()
            .filter(|m| m.get_str("not_on_disks").is_some())
            .filter_map(|m| m.get_str("target"))
            .collect();
        assert_eq!(unplaced, ["/b"]);
    }

    /// Bsd-night U, b07: a FAT mounted by hand too; its root takes no mode
    /// or times, which must not fail the restore.
    #[test]
    fn a_fat_mounted_by_hand_gets_its_files_back() {
        let mut img = gpt_disk(1, &[(UFS_T, 40, 8150)]);
        put_ufs(&mut img, 40);
        let line = "/dev/vtbd0p1\t/fat\tmsdosfs\trw,noatime";
        let (t, r, _) = uefi_ufs("fbsd-handfat", "/dev/vtbd0p2", Some((img, line)));
        t.file("/etc/fstab", "/dev/vtbd0p2\t/\tufs\trw\t1\t1\n");
        let more = ["--snapshot", "latest", "--repo", "/r"];
        let (v, ..) = dump_and_plan(&t, r);
        let (b, lines) = plan_of(&v, &more);
        assert!(b.problems.is_empty(), "{:?}", b.problems);
        let want = "mount -t msdosfs -o rw /dev/vtbd4p1 /mnt/bko-target/fat";
        assert!(lines.iter().any(|l| l.contains(want)), "{lines:#?}");
        let restore = b.stage(crate::load::Stage::Restore);
        let spared = "[WARN] restore fat: chmod failed.\n";
        assert!(
            restore
                .iter()
                .any(|c| c.stdin.as_deref().is_some_and(|i| i.contains(spared))),
            "{restore:#?}"
        );
    }

    /// Bsd-night U, b02: `mksnap_ffs`'s snapshots came back as files as big as
    /// the file system's content, and nothing said so.
    #[test]
    fn ufs_snapshots_are_said() {
        let mut img = gpt_disk(1, &[(UFS_T, 40, 8150)]);
        put_ufs(&mut img, 40);
        let at = 40 * 512 + 65536 + 1116;
        img[at..at + 4].copy_from_slice(&7u32.to_le_bytes());
        img[at + 4..at + 8].copy_from_slice(&9u32.to_le_bytes());
        let line = "/dev/vtbd1p1\t/data\tufs\trw";
        let (t, r, _) = uefi_ufs("fbsd-snap", "/dev/vtbd0p2", Some((img, line)));
        let (v, b, _) = dump_and_plan(&t, r);
        let w: Vec<&str> = v.arr_at(&["warnings"]).iter().filter_map(Value::as_str).collect();
        assert!(w.iter().any(|w| w.starts_with("/data has 2 UFS snapshots. ")), "{w:?}");
        assert!(!w.iter().any(|w| w.starts_with("/ has ")), "{w:?}");
        assert!(b.problems.is_empty(), "{:?}", b.problems);
        assert!(b.notes.iter().any(|n| n.starts_with("WARNING: /data has 2 UFS snapshots. ")), "{:?}", b.notes);
    }

    /// Bsd-night U, a13: /data on a gmirror.  The dump says that load refuses
    /// it, and how to go on; `--accept-empty` leaves it out with a note.
    #[test]
    fn a_mount_on_a_mirror_is_refused_or_left_out() {
        let mut img = gpt_disk(1, &[(UFS_T, 40, 8150)]);
        put_ufs(&mut img, 40);
        let line = "/dev/mirror/data\t/data\tufs\trw";
        let (t, r, _) = uefi_ufs("fbsd-mirror", "/dev/vtbd0p2", Some((img, line)));
        let r = r.with(
            "sysctl -n kern.geom.conftxt",
            "0 DISK vtbd1 4194304 512 hd 16 sc 63\n1 PART vtbd1p1 4152832 512 i 1 o 20480 ty freebsd-ufs xs GPT\n2 MIRROR mirror/data 4152320 512\n",
        );
        let (v, b, _) = dump_and_plan(&t, r);
        let marks = v.arr_at(&["restore_refused"]);
        assert_eq!(marks.len(), 1, "{marks:?}");
        assert_eq!(marks[0].get_str("accept"), Some("--accept-empty"), "{marks:?}");
        assert!(b.problems.iter().any(|p| p.starts_with("/data was mounted from /dev/mirror/data, a gmirror(8) volume, which load can't make again") && p.contains("--accept-empty mirror/data")), "{:?}", b.problems);
        let (b, lines) = plan_of(&v, &["--accept-empty", "mirror/data"]);
        assert!(b.problems.is_empty(), "{:?}", b.problems);
        assert!(b.notes.iter().any(|n| n.starts_with("--accept-empty: /dev/mirror/data isn't made again: ")), "{:?}", b.notes);
        assert!(!lines.iter().any(|l| l.contains("/mnt/bko-target/data")), "{lines:#?}");
    }

    /// `uefi_ufs` on NVMe disks, nda0 and nda1 (/data), whose fstab and
    /// mounts have their other names; LINKS: with /dev's links from those.
    fn nda_ufs(tag: &str, links: bool) -> (crate::testutil::Tree, crate::sys::FakeRunner) {
        let mut data = gpt_disk(1, &[(UFS_T, 2048, 6000)]);
        put_ufs(&mut data, 2048);
        let data = Some((data, "/dev/nvd1p1\t/data\tufs\trw"));
        let (t, r, _) = uefi_ufs(tag, "/dev/nvd0p2", data);
        let mut answers = crate::sys::FakeRunner::default();
        for (k, v) in &r.answers {
            let own = |s: &str| s.replace("vtbd", "nda");
            answers = answers.with(&own(k), &own(v));
        }
        for (n, old) in [("nda0", "vtbd0"), ("nda1", "vtbd1")] {
            let dev = t.root().join("dev");
            std::fs::rename(dev.join(old), dev.join(n)).unwrap();
        }
        if links {
            t.symlink("/dev/nvd0p2", "nda0p2").symlink("/dev/nvd1p1", "nda1p1");
        }
        (t, answers)
    }

    /// FreeBSD 14 and later call an NVMe disk nda0; an fstab from before has
    /// /dev/nvd0p2, which the kernel makes a link to nda0p2.  The dump gives
    /// those lines and mounts the partition, so load mounts / from it; the
    /// second disk is the other number's.
    #[test]
    fn an_nvme_disks_older_name_is_its_partition() {
        let devices = |v: &Value, list: &str, k: &str| -> Vec<Option<String>> {
            let of = |e: &Value| e.get(k).and_then(Value::as_str).map(str::to_string);
            v.arr_at(&["storage", list]).iter().map(of).collect()
        };
        let both = [Some("nda0p2".to_string()), Some("nda1p1".to_string())];
        let (t, r) = nda_ufs("fbsd-nvd", true);
        let (v, b, lines) = dump_and_plan(&t, r);
        assert_eq!(devices(&v, "mounts", "device"), both);
        assert_eq!(devices(&v, "fstab", "resolves_to"), both);
        // The names stay as the source had them.
        assert_eq!(
            devices(&v, "fstab", "spec"),
            [Some("/dev/nvd0p2".to_string()), Some("/dev/nvd1p1".to_string())]
        );
        let at = |d: &str| {
            let p = ["storage", "disks", d, "partitions", if d == "0" { "1" } else { "0" }, "mounted_at"];
            v.at(&p).map(Value::compact)
        };
        assert_eq!([at("0"), at("1")], [Some("[\"/\"]".into()), Some("[\"/data\"]".into())]);
        assert!(!b.problems.iter().any(|p| p.contains("mounts /")), "{:?}", b.problems);
        assert!(
            lines.iter().any(|l| l.starts_with("Mount:") && l.contains("/dev/vtbd4p2")),
            "{lines:#?}"
        );
        // A name that is no link here is no disk's: the dump doesn't guess.
        let (t, r) = nda_ufs("fbsd-nvd-none", false);
        let (v, _, _) = dump_and_plan(&t, r);
        assert_eq!(devices(&v, "mounts", "device"), [None, None]);
    }

    /// The older dump of that system: no device for its lines, and nothing
    /// said of /.snap.  load restores it all the same, and its plan says
    /// what it can't know of the source.
    #[test]
    fn an_older_dump_without_snap_dir_is_told_of() {
        let (t, r) = nda_ufs("fbsd-nvd-older", true);
        let (mut v, b, _) = dump_and_plan(&t, r);
        let told = |b: &crate::load::commands::Built| -> Vec<String> {
            let of = |n: &&String| n.contains(".snap");
            b.notes.iter().filter(of).cloned().collect()
        };
        assert_eq!(told(&b), [""; 0]);
        for (list, dev) in [("mounts", "device"), ("fstab", "resolves_to")] {
            let l = v.at_mut(&["storage", list]).and_then(Value::as_array_mut);
            for e in l.unwrap() {
                e.put(dev, Value::Null);
            }
        }
        for (d, p) in [("0", "1"), ("1", "0")] {
            let p = v.at_mut(&["storage", "disks", d, "partitions", p]).unwrap();
            assert_eq!(p.get("snap_dir"), Some(&Value::Bool(false)));
            p.put("snap_dir", Value::Null);
        }
        let (b, _) = plan_of(&v, &[]);
        assert!(!b.problems.iter().any(|p| p.contains("mounts /")), "{:?}", b.problems);
        let n = told(&b);
        assert_eq!(n.len(), 2, "{n:?}");
        assert!(n[0].starts_with("/ (nda0p2): this older dump doesn't say whether the source had /.snap;"), "{n:?}");
        assert!(n[1].starts_with("/data (nda1p1): this older dump doesn't say whether the source had /data/.snap;"), "{n:?}");
    }

    /// The disk under a / mounted as /dev/nvd0p2 is needed: --exclude-disk
    /// nda0 is refused, by the GEOM tree or by the disk's own partitions.
    /// And a pool's vdev by such a name is on that disk.
    #[test]
    fn a_disk_the_system_has_by_its_other_name_is_needed() {
        let s = |a: &[&str]| a.iter().map(ToString::to_string).collect::<Vec<_>>();
        let geom = "0 DISK nda0 4194304 512 hd 16 sc 63\n1 PART nda0p2 2076160 512 i 2 o 2097152 ty freebsd-ufs xs GPT\n0 DISK nda1 4194304 512 hd 16 sc 63\n1 PART nda1p1 2023936 512 i 1 o 1048576 ty freebsd-ufs xs GPT\n";
        for conftxt in [geom, ""] {
            let (t, r) = nda_ufs("fbsd-nvd-needed", true);
            let r = r
                .with("sysctl -n kern.geom.conftxt", conftxt)
                .with("swapctl -l", "");
            let sys = Sys::new(t.root(), Box::new(r), true);
            let e = choose_disks(&sys, &[], &s(&["nda0"])).unwrap_err();
            assert!(
                e.starts_with("--exclude-disk nda0: the system being dumped needs this disk (/ is mounted from nda0p2"),
                "{e}"
            );
            // /data's disk can go, by either option.
            let kept = s(&["nda0"]);
            assert_eq!(choose_disks(&sys, &[], &s(&["nda1"])).unwrap().0, kept);
            assert_eq!(choose_disks(&sys, &kept, &[]).unwrap().0, kept);
            let seen = read_named(&sys, &s(&["nda0", "nda1"]));
            let on = |v: &str| disks_of(&sys, &s(&[v]), &seen);
            assert_eq!(on("/dev/nvd1p1"), ["nda1"], "{conftxt}");
            assert_eq!(on("/dev/nvd0p2"), ["nda0"], "{conftxt}");
            assert_eq!(on("/dev/nvd7p1"), [""; 0]);
        }
    }

    /// `MidnightBSD` 4.1 calls the disk itself nvd0 (kern.disks), a node and
    /// no link: its lines are that disk's, as before.
    #[test]
    fn a_disk_that_is_nvd0_itself_keeps_its_name() {
        let t = crate::testutil::Tree::new("fbsd-nvd-own");
        t.file("/dev/nvd0p2", "").file("/dev/nda1p2", "");
        t.symlink("/dev/nvd1p2", "nda1p2").symlink("/dev/nvd2p2", "nda1p2");
        t.symlink("/dev/mmcsd0s1a", "sdda0s1a");
        let sys = Sys::new(t.root(), Box::new(crate::sys::FakeRunner::default()), true);
        for (spec, is) in [
            ("/dev/nvd0p2", "/dev/nvd0p2"),
            ("/dev/nvd1p2", "/dev/nda1p2"),
            ("/dev/nvd1p2.eli", "/dev/nda1p2.eli"),
            // A link that leads elsewhere isn't the kernel's.
            ("/dev/nvd2p2", "/dev/nvd2p2"),
            ("/dev/mmcsd0s1a", "/dev/sdda0s1a"),
            ("/dev/gpt/root", "/dev/gpt/root"),
            ("zroot/ROOT/default", "zroot/ROOT/default"),
        ] {
            assert_eq!(real_spec(&sys, spec), is);
        }
    }
}
