//! What GEOM (`FreeBSD`) stacks on the disks and `bko-holt` can't make again:
//! a mirror or stripe of gmirror(8), gstripe(8), graid(8) and the like, a
//! journal of gjournal(8), a BSD disklabel's partitions in an MBR slice or on
//! a bare disk.  `load` finds nothing of them in the layout, so whoever backs
//! such a system up has to hear of it from `dump`, not at the restore.

use crate::json::Value;
use crate::load::codes::{Note, NoteCode, Problem, ProblemCode};
use crate::load::commands::Cmd;
use crate::load::unbacked::{Lack, Unbacked};
use crate::mounts::FstabEntry;
use crate::sys::Sys;

/// One provider of `sysctl kern.geom.conftxt`: its class, its name, and the
/// scheme of the table it is a partition of (GPT, MBR, EBR, BSD).
#[derive(Debug, Clone, PartialEq, Eq)]
struct Provider<'a> {
    class: &'a str,
    name: &'a str,
    scheme: Option<&'a str>,
}

/// The provider NAME and what it stands on, down to the disk; empty when
/// CONFTXT has no such provider.  (A mirror is there under each of its disks:
/// the first.)
fn stack<'a>(conftxt: &'a str, name: &str) -> Vec<Provider<'a>> {
    stacks(conftxt, name).into_iter().next().unwrap_or_default()
}

/// `stack`, under each of the disks.
fn stacks<'a>(conftxt: &'a str, name: &str) -> Vec<Vec<Provider<'a>>> {
    // autorewritten
    // The providers from the disk up to the line's own.  Each line starts
    // with its depth, 0 for a disk, and stands on the last one a level up.
    let mut path: Vec<Provider<'a>> = Vec::new();
    let mut found = Vec::new();
    for line in conftxt.lines() {
        // Depth, class and name, then what the class has to say, a partition's
        // scheme after "xs": 2 PART vtbd2s1e 2415886848 512 i 5 ... xs BSD xt 7
        let words: Vec<&str> = line.split_whitespace().collect();
        let [depth, class, this, ..] = words[..] else {
            continue;
        };
        let Ok(depth) = depth.parse::<usize>() else {
            continue;
        };
        path.truncate(depth);
        path.push(Provider {
            class,
            name: this,
            scheme: words.iter().skip_while(|w| **w != "xs").nth(1).copied(),
        });
        if this == name {
            found.push(path.iter().rev().cloned().collect());
        }
    }
    found
}

/// The provider that SPEC, a label (/dev/ufs/X, /dev/ufsid/X, /dev/label/X),
/// is of, when that is a GELI one or a whole disk, whose contents the
/// partitions' names (`freebsd::resolve`) don't show: /dev/ada1p4.eli.
pub(super) fn labelled(sys: &Sys, spec: &str) -> Option<String> {
    // autorewritten
    let name = spec.strip_prefix("/dev/")?;
    let of_content = ["ufs/", "ufsid/", "msdosfs/", "ext2fs/"];
    if !of_content.iter().any(|dir| name.starts_with(dir)) {
        return None;
    }
    let conftxt = sys.run("sysctl", &["-n", "kern.geom.conftxt"])?;
    let on = stack(&conftxt, name);
    let under = on.iter().find(|p| p.class != "LABEL")?;
    matches!(under.class, "ELI" | "DISK").then(|| format!("/dev/{}", under.name))
}

/// What of STACK (`stack`'s) `load` doesn't make, for a message: "on
/// mirror/gm0, a gmirror(8) volume".
fn unmade(stack: &[Provider<'_>]) -> Option<String> {
    // autorewritten
    stack.iter().enumerate().find_map(|(i, p)| {
        if p.class == "PART" {
            let table = match p.scheme {
                None | Some("GPT" | "MBR" | "EBR") => return None,
                Some("BSD") => "BSD disklabel".to_string(),
                // (Tables that load doesn't write: APPLE, BSD64.)
                Some(scheme) => format!("{scheme} partition table"),
            };
            let on = stack.get(i + 1).map_or("the disk", |under| under.name);
            return Some(format!("a partition of the {table} on {on}"));
        }
        let tool = tool_of(p.class)?;
        Some(if i == 0 {
            format!("a {tool} volume")
        } else {
            format!("on {}, a {tool} volume", p.name)
        })
    })
}

/// What makes the volumes of the GEOM class CLASS, where `load` doesn't.
fn tool_of(class: &str) -> Option<&'static str> {
    // autorewritten
    Some(match class {
        "MIRROR" => "gmirror(8)",
        "STRIPE" => "gstripe(8)",
        "CONCAT" => "gconcat(8)",
        "RAID" => "graid(8)",
        "RAID3" => "graid3(8)",
        "JOURNAL" => "gjournal(8)",
        "VIRSTOR" => "gvirstor(8)",
        "SHSEC" => "gshsec(8)",
        "MULTIPATH" => "gmultipath(8)",
        "CACHE" => "gcache(8)",
        "VINUM" => "gvinum(8)",
        "BDE" => "gbde(8)",
        "LINUX_LVM" => "geom_linux_lvm(4)",
        _ => return None,
    })
}

/// The file systems of a CD or DVD.
const CD_TYPES: [&str; 2] = ["cd9660", "udf"];

/// The /dev name of the device spec SPEC, where a disk may hold it: not a
/// memory disk's, a CD's or a FUSE file system's.
fn provider(spec: &str) -> Option<&str> {
    let name = spec.strip_prefix("/dev/")?;
    // (A unit's number follows md and cd.)
    let unit_of = |driver: &str| {
        name.strip_prefix(driver)
            .is_some_and(|unit| unit.starts_with(|c: char| c.is_ascii_digit()))
    };
    let on_no_disk = name.starts_with("fuse") || unit_of("md") || unit_of("cd");
    (!on_no_disk).then_some(name)
}

/// What `dump` found of a mount whose device it has on none of its disks:
/// `load` can't make that device again.
pub(super) struct Unplaced {
    /// Where it is mounted.
    pub file: String,
    pub spec: String,
    /// What the device is: "a gmirror(8) volume".
    pub what: String,
    /// The providers under it, on every disk of it: ada0p3, ada0, ada1p3...
    pub under: Vec<String>,
}

/// Each of MOUNTS (`mount -p`'s) that stands on something the dump has on no
/// disk (KNOWN says which it has).
pub(super) fn unplaced(
    sys: &Sys,
    mounts: &[FstabEntry],
    known: &dyn Fn(&str) -> bool,
) -> Vec<Unplaced> {
    // autorewritten
    let left: Vec<(&FstabEntry, &str)> = mounts
        .iter()
        .filter(|m| !known(&m.spec) && !CD_TYPES.contains(&m.vfstype.as_str()))
        .filter_map(|m| Some((m, provider(&m.spec)?)))
        .collect();
    if left.is_empty() {
        return Vec::new();
    }
    let conftxt = sys
        .ask("sysctl", &["-n", "kern.geom.conftxt"])
        .unwrap_or_default();
    left.into_iter()
        .filter_map(|(m, name)| {
            let on_each_disk = stacks(&conftxt, name);
            let on = on_each_disk.first().map_or(&[][..], Vec::as_slice);
            // (A UFS on a ZFS volume itself is the ZFS part's matter.  A volume
            // is GEOM's only with `volmode=geom`.)
            let on_a_volume = m.vfstype == "ufs"
                && name.starts_with("zvol/")
                && on.first().is_none_or(|p| p.class == "ZFS::ZVOL");
            // (A memory disk, or a CD, by its label too.)
            let on_no_disk = on.last().is_some_and(|bottom| {
                bottom.class == "MD" || provider(&format!("/dev/{}", bottom.name)).is_none()
            });
            if on_a_volume || on_no_disk {
                return None;
            }
            let under = on_each_disk.iter().flat_map(|s| s.iter().skip(1));
            Some(Unplaced {
                file: m.file.clone(),
                spec: m.spec.clone(),
                what: unmade(on)
                    .unwrap_or_else(|| "which the dump finds on none of its disks".into()),
                under: under.map(|p| p.name.to_string()).collect(),
            })
        })
        .collect()
}

/// `dump`'s warning of each file system of MOUNTS (`mount -p`'s, in the order
/// they were mounted) that a later one covers: no backup of files reads it.
pub(super) fn warn_covered(sys: &Sys, mounts: &[FstabEntry]) {
    // autorewritten
    for (i, m) in mounts.iter().enumerate() {
        let restored = matches!(m.vfstype.as_str(), "ufs" | "zfs" | "msdosfs" | "ext2fs");
        // (A mounted snapshot, tank/data@old, is no file system to restore.)
        if !restored || m.spec.contains('@') {
            continue;
        }
        let under = (m.spec.as_str(), m.file.as_str());
        let over = mounts[i + 1..]
            .iter()
            .find(|o| super::freebsd::covers((&o.spec, &o.vfstype, &o.file), under));
        if let Some(o) = over {
            sys.warn(format!("{} is mounted at {}, and {} was mounted over it at {} later: a backup doesn't have what is on {}. Unmount what covers it, then dump and back up again", m.spec, m.file, o.spec, o.file, m.spec));
        }
    }
}

/// Whether TY, a content's type, is another system's: neither `FreeBSD` nor
/// its rescue image has what makes it (`mke2fs`, `mkfs.xfs`, `cryptsetup`).
fn foreign(ty: &str) -> bool {
    let own = ["ufs", "vfat", "msdos", "swap", "geli", "zfs_member"];
    !own.contains(&ty)
}

/// What the dump, the plan and `only_copy` say where `by_fuse` has it that it isn't
/// known whether a partition was mounted.
const FUSE: &str = "something was mounted by FUSE when the dump was made, and the dump can't say from which device";

/// Whether something of STORAGE was mounted by FUSE (as ntfs-3g does), from a device
/// that `mount -p` doesn't name: it may be any that holds files and that
/// `FreeBSD` itself doesn't mount.
fn by_fuse(storage: &Value) -> bool {
    let is_fuse = |m: &Value| matches!(m.get_str("source"), Some("/dev/fuse" | "fusefs"));
    storage.arr_at(&["mounts"]).iter().any(is_fuse)
}

/// Whether the content C, of a dump of the family FAM, is another system's
/// beside `FreeBSD`: load makes nothing on it.
pub(crate) fn is_foreign(fam: Option<super::Family>, c: &Value) -> bool {
    fam == Some(super::Family::FreeBsd) && c.get_str("type").is_some_and(foreign)
}

/// The type of what another system has on D, a disk or partition of V, a
/// `FreeBSD` dump; None on any other's.
pub(crate) fn foreign_on<'a>(v: &Value, d: &'a Value) -> Option<&'a str> {
    let content = d.get("content")?;
    let ty = content.get_str("type")?;
    is_foreign(super::Family::of_layout(v), content).then_some(ty)
}

/// The mount of MOUNTS (a dump's) that is seen at FILE: the last one there.
fn top<'a>(mounts: &'a [Value], file: &str) -> Option<&'a Value> {
    mounts.iter().rfind(|m| m.get_str("target") == Some(file))
}

/// A UFS or FAT that load makes again and that was mounted nowhere when the
/// dump was made, or was covered by another at its place or above (`warn_covered`
/// warns of that), or a GELI provider that wasn't attached, or what another
/// system has beside `FreeBSD`: no backup of files has what is on it.
#[allow(
    clippy::struct_excessive_bools,
    reason = "each is asked about by itself, and several may hold"
)]
pub(super) struct Unmounted {
    pub dev: String,
    /// Its type, and its label where it has one.
    is: String,
    /// A GELI provider that wasn't attached.
    shut: bool,
    /// Another system's: load makes nothing on it.
    foreign: bool,
    /// Something was mounted by FUSE, and it may be this (`by_fuse`).
    fuse: bool,
    covered: bool,
    /// Its line of fstab: the mount point, and ", noauto" where it is that.
    line: Option<(String, &'static str)>,
}

impl Unmounted {
    /// " (fstab's line for /data, noauto)".
    fn line_said(&self) -> String {
        self.line
            .as_ref()
            .map_or_else(String::new, |(file, noauto)| {
                format!(" (fstab's line for {file}{noauto})")
            })
    }
}

/// The `Unmounted` of STORAGE, a dump's; no file systems where it doesn't
/// know the mounts.  Not an ESP: the boot stage sees to it.
pub(super) fn unmounted(storage: &Value) -> Vec<Unmounted> {
    // autorewritten
    let mounts = storage.arr_at(&["mounts"]);
    let mounts_known = mounts.iter().any(|m| m.get_str("target") == Some("/"));
    let fuse = by_fuse(storage);
    let disks_and_partitions = storage.arr_at(&["disks"]).iter().flat_map(|disk| {
        let name = disk.get_str("name").unwrap_or_default();
        let all = std::iter::once(disk).chain(disk.arr_at(&["partitions"]));
        all.map(move |d| (name, d))
    });
    disks_and_partitions
        .filter_map(|(disk, d)| {
            let dev = d.get_str("name")?;
            let (content, shut) = content_seen(d)?;
            let ty = content.get_str("type")?;
            // (On a whole disk with partitions: a leftover.)
            let foreign = foreign(ty) && d.arr_at(&["partitions"]).is_empty();
            let holds_files = match ty {
                "ufs" => true,
                "vfat" => !crate::load::unbacked::is_esp(d),
                _ => foreign,
            };
            let ours = shut || (mounts_known && holds_files);
            if !ours || mounts.iter().any(|m| stands_on(m, disk, dev)) {
                return None;
            }
            let is_its = |i: &usize| mounts[*i].get_str("device") == Some(dev);
            let mut its_mounts = (0..mounts.len()).filter(is_its).peekable();
            let covered = its_mounts.peek().is_some();
            if its_mounts.any(|i| !super::freebsd::is_covered(mounts, i)) {
                return None;
            }
            let is = match content.get_str("label") {
                _ if shut => "GELI provider".to_string(),
                None | Some("") => ty.to_string(),
                Some(label) => format!("{ty} \"{label}\""),
            };
            // (These hold no files themselves.)
            let container = matches!(ty, "crypto_LUKS" | "LVM2_member" | "linux_raid_member");
            Some(Unmounted {
                dev: dev.to_string(),
                is,
                shut,
                foreign,
                fuse: fuse && foreign && !container,
                covered,
                line: fstab_line(storage, dev),
            })
        })
        .collect()
}

/// The content of D, a disk or partition, as far as the dump could see into
/// it: what is inside a GELI provider, or the provider itself where it wasn't
/// attached, and then true.
fn content_seen(d: &Value) -> Option<(&Value, bool)> {
    // autorewritten
    let content = d.get("content")?;
    let Some(geli) = d
        .get("geli")
        .filter(|_| content.get_str("type") == Some("geli"))
    else {
        return Some((content, false));
    };
    if geli.get_bool("attached") == Some(false) {
        return Some((content, true));
    }
    Some((geli.get("content").unwrap_or(content), false))
}

/// Whether M, a mount of a mirror or the like, is of what is on DEV, the disk DISK or
/// a partition of it.  (On a mirror's disk, its UFS is the mirror's: `unplaced`.  A
/// mirror of whole disks has the table in it: gm0p1 is the p1 of each.  One of
/// partitions stands on those and on their disks.)
fn stands_on(m: &Value, disk: &str, dev: &str) -> bool {
    // autorewritten
    let under = || m.arr_at(&["stands_on"]).iter().filter_map(Value::as_str);
    if under().any(|x| x == dev) {
        return true;
    }
    let part_of_disk = |x: &str| {
        x.strip_prefix(disk)
            .is_some_and(|rest| rest.starts_with(['p', 's']))
    };
    let on_whole_disk = under().any(|x| x == disk) && !under().any(part_of_disk);
    // (Only a mirror's own name shows which partition: a label's doesn't.)
    let source = m.get_str("source").unwrap_or_default();
    let part = dev.strip_prefix(disk).unwrap_or_default();
    on_whole_disk && (!source.starts_with("/dev/mirror/") || source.ends_with(part))
}

/// `Unmounted`'s `line` for DEV: STORAGE's first line of fstab that is of it.
fn fstab_line(storage: &Value, dev: &str) -> Option<(String, &'static str)> {
    let mut fstab = storage.arr_at(&["fstab"]).iter();
    let line = fstab.find(|e| e.get_str("resolves_to") == Some(dev))?;
    let noauto = if has_option(line, "noauto") {
        ", noauto"
    } else {
        ""
    };
    Some((line.get_str("file")?.to_string(), noauto))
}

/// Whether a partition of type PTYPE holds no files, whatever is in it: one
/// with nothing to back up, or the boot code of `FreeBSD` or `MidnightBSD`.
fn no_files(ptype: &str) -> bool {
    super::freebsd::boot_type(ptype).is_some()
        || crate::parttable::NOTHING_TO_BACK_UP
            .iter()
            .any(|t| t.eq_ignore_ascii_case(ptype))
}

/// What HEAD, the start of a partition no probe knows, says it is: Windows'
/// `BitLocker` and `ReFS`, Apple's APFS and HFS+.
fn known_by_head(head: &[u8]) -> Option<&'static str> {
    // autorewritten
    let signatures: [(usize, &[u8], &str); 5] = [
        (3, b"-FVE-FS-", "BitLocker"),
        (3, b"ReFS\0", "ReFS"),
        (32, b"NXSB", "APFS"),
        (1024, b"H+\0\x04", "HFS+"),
        // (HFSX, its other version.)
        (1024, b"HX\0\x05", "HFS+"),
    ];
    signatures.into_iter().find_map(|(at, signature, name)| {
        let there = head.get(at..)?.starts_with(signature);
        there.then_some(name)
    })
}

/// The dump's `unrecognised` for a partition of type PTYPE whose bytes SRC are,
/// and in which no probe knows anything: what it is, if its first bytes say,
/// and null where they don't.  None where it is blank, or holds no files.
pub(super) fn unrecognised(ptype: &str, src: &dyn crate::bytes::ByteSource) -> Option<Value> {
    if no_files(ptype) || crate::load::apart::blank(src) {
        return None;
    }
    let ty = known_by_head(&src.read_at(0, 2048));
    Some(crate::json::Obj::new().set("type", ty).build())
}

/// The partitions of V, a `FreeBSD` dump, on which it recognised nothing and
/// that nothing in it uses, whose type is one that may hold files: each for
/// `only_copy`, with what it is said to hold, and whether the dump saw
/// something there (an older one doesn't say).
pub(crate) fn unknown(v: &Value) -> Vec<(Unbacked, String, bool)> {
    // autorewritten
    if super::Family::of_layout(v) != Some(super::Family::FreeBsd) {
        return vec![];
    }
    let (lack, why) = if v.get("storage").is_some_and(by_fuse) {
        (Lack::Fuse, FUSE)
    } else {
        (
            Lack::Unmounted,
            "nothing had it mounted when the dump was made, so no backup of files has what is on it",
        )
    };
    let mut all = Vec::new();
    for disk in v.arr_at(&["storage", "disks"]) {
        for p in disk.arr_at(&["partitions"]) {
            if !unexplained(p) {
                continue;
            }
            let Some(dev) = p.get_str("name").filter(|dev| !in_use(v, dev)) else {
                continue;
            };
            let lost = Unbacked {
                dev: dev.to_string(),
                mount: String::new(),
                lack,
                why: why.into(),
                copy: "its only copy",
                then: "erase it and leave its place EMPTY".into(),
                way: None,
                accepted: "with its place left empty",
            };
            let is = p
                .str_at(&["unrecognised", "type"])
                .unwrap_or("something that bko-holt doesn't recognise");
            all.push((lost, is.to_string(), is_set(p, "unrecognised")));
        }
    }
    all
}

/// Whether V has the key KEY, and not as null.
fn is_set(v: &Value, key: &str) -> bool {
    v.get(key).is_some_and(|x| !x.is_null())
}

/// Whether the dump looked into the partition P, knew nothing in it and has
/// nothing else to say of it, though its type is one that may hold files.
fn unexplained(p: &Value) -> bool {
    // autorewritten
    let explained = [
        "boot_code",
        "esp_image",
        "raw_partition",
        "geli",
        "label_partitions",
    ];
    p.get("content").is_some_and(Value::is_null)
        && !explained.iter().any(|key| is_set(p, key))
        && !no_files(p.get_str("type").unwrap_or_default())
}

/// Whether a mount, a line of fstab or a swap of the dump V is of the device DEV, or
/// of a mirror or the like that stands on it.
fn in_use(v: &Value, dev: &str) -> bool {
    // autorewritten
    let is_dev = |x: &Value, key: &str| x.get_str(key) == Some(dev);
    let mounted = |m: &Value| {
        let mut under = m.arr_at(&["stands_on"]).iter();
        is_dev(m, "device") || under.any(|x| x.as_str() == Some(dev))
    };
    let listed = |e: &Value| is_dev(e, "resolves_to") || is_dev(e, "device");
    v.arr_at(&["storage", "mounts"]).iter().any(mounted)
        || v.arr_at(&["storage", "fstab"]).iter().any(listed)
        || v.arr_at(&["storage", "swaps"]).iter().any(listed)
}

/// The `unmounted` of V, a `FreeBSD` dump, for `only_copy`: each with what it
/// is ("ufs \"old\""), and whether it is another system's.  None of any other's.
pub(crate) fn lost(v: &Value) -> Vec<(Unbacked, String, bool)> {
    if super::Family::of_layout(v) != Some(super::Family::FreeBsd) {
        return vec![];
    }
    let all = v.get("storage").map(unmounted).unwrap_or_default();
    all.into_iter().map(as_lost).collect()
}

/// U as `lost` has it.
fn as_lost(u: Unmounted) -> (Unbacked, String, bool) {
    // autorewritten
    let (was, way) = if u.foreign {
        ("it is another system's", None)
    } else if u.shut {
        (
            "it wasn't attached when the dump was made",
            Some("attach and mount it"),
        )
    } else if u.covered {
        (
            "another mount covered it when the dump was made",
            Some("unmount what covers it"),
        )
    } else {
        (
            "it was mounted nowhere when the dump was made",
            Some("mount it"),
        )
    };
    let line = u.line_said();
    let why = if u.fuse {
        // (It may have been mounted, and then a backup may have it.)
        format!("{FUSE}{line}")
    } else {
        format!("{was}{line}, so no backup of files has what is on it")
    };
    let lack = if u.fuse {
        Lack::Fuse
    } else if u.covered {
        Lack::Hidden
    } else {
        Lack::Unmounted
    };
    // (Load makes nothing on another system's.)
    let (then, accepted) = if u.foreign {
        (
            "erase it and leave its place EMPTY",
            "with its place left empty",
        )
    } else {
        (
            "erase it and make it anew, EMPTY",
            "with it made anew empty",
        )
    };
    let lost = Unbacked {
        dev: u.dev,
        mount: u.line.map(|(file, _)| file).unwrap_or_default(),
        lack,
        why,
        copy: "its only copy",
        then: then.into(),
        way: way.map(str::to_string),
        accepted,
    };
    (lost, u.is, u.foreign)
}

/// `dump`'s warning of the `unknown` of V, the whole dump.
pub(super) fn warn_unknown(sys: &Sys, v: &Value) {
    for (x, is, seen) in unknown(v) {
        if seen {
            let what = format!("it holds {is}");
            warn_left_empty(sys, &x.dev, &what, x.lack == Lack::Fuse);
        }
    }
}

/// `dump`'s warning of the `unmounted` of STORAGE: at the restore it is too
/// late.
pub(super) fn warn_unmounted(sys: &Sys, storage: &Value) {
    // autorewritten
    // (Of the covered ones `warn_covered` warns.)
    for u in unmounted(storage).into_iter().filter(|u| !u.covered) {
        if u.foreign {
            let what = format!("its {} is another system's", u.is);
            warn_left_empty(sys, &u.dev, &what, u.fuse);
            continue;
        }
        let (isnt, then) = if u.shut {
            ("attached", "attach and mount it")
        } else {
            ("mounted", "mount it")
        };
        sys.warn(format!("{}: its {} isn't {isnt}{}: a backup doesn't have what is on it, and bko-holt load makes it anew, empty. If it holds data, {then}, then dump and back up again (or back it up another way)", u.dev, u.is, u.line_said()));
    }
}

/// The warning of DEV, on which load makes nothing: WHAT says what is on it.
/// UNSURE: it may have been mounted, by FUSE.
fn warn_left_empty(sys: &Sys, dev: &str, what: &str, unsure: bool) {
    let lacks = if unsure {
        format!(", and {FUSE}: this may be the only copy of what is on it")
    } else {
        ": a backup made here doesn't have what is on it".into()
    };
    sys.warn(format!("{dev}: {what}{lacks}, and bko-holt load leaves it empty. If it holds data, back it up from its own system too"));
}

/// Whether E, a line of fstab, has the option NAME.
fn has_option(e: &Value, name: &str) -> bool {
    let options = e.get_str("options").unwrap_or_default();
    options.split(',').any(|o| o == name)
}

/// Whether FILE is mounted at every start (an fstab line without noauto), and
/// then whether the start stops where that fails (no failok).
fn at_start(fstab: &[Value], file: &str) -> Option<bool> {
    let mut lines = fstab.iter().filter(|e| e.get_str("file") == Some(file));
    let line = lines.find(|e| !has_option(e, "noauto"))?;
    Some(!has_option(line, "failok"))
}

/// `dump`'s warnings of the `unplaced`, with FSTAB as the dump has it.
pub(super) fn warn_unplaced(sys: &Sys, unplaced: &[Unplaced], fstab: &Value) {
    // autorewritten
    let fstab = fstab.as_array().map_or(&[][..], Vec::as_slice);
    for u in unplaced {
        let what = format!("{} is mounted from {}, {}", u.file, u.spec, u.what);
        if u.file == "/" {
            sys.warn_refused(format!("{what}: bko-holt load can't make that again and refuses this layout, so this backup can't bring the system back onto new disks (its files can be restored by hand)"), None);
        } else if at_start(fstab, &u.file).is_some() {
            let name = u.spec.trim_start_matches("/dev/");
            sys.warn_refused(format!("{what}: bko-holt load can't make that again and refuses this layout unless given --accept-empty {name}, which restores the files of {} into the file system above it", u.file), Some("--accept-empty"));
        } else {
            sys.warn(format!("{what}: bko-holt load doesn't make that again; what the backup has of {} goes into the file system above it", u.file));
        }
    }
}

impl crate::load::commands::Builder<'_> {
    /// The plan's problem for each mount the dump found on a device that load
    /// can't make (`not_on_disks`) and that the system mounts at each start:
    /// its files would go into the file system above, and rc(8) would stop in
    /// single-user mode at the line in fstab.  With `--accept-empty` a note.
    /// The names of all of them.
    pub(crate) fn unplaced_problems(&mut self) -> Vec<String> {
        // autorewritten
        let layout = self.layout;
        let fstab = layout.arr(&["storage", "fstab"]);
        let mut names = Vec::new();
        for m in layout.arr(&["storage", "mounts"]) {
            let (Some(file), Some(spec), Some(what)) = (
                m.get_str("target"),
                m.get_str("source"),
                m.get_str("not_on_disks"),
            ) else {
                continue;
            };
            let name = spec.trim_start_matches("/dev/");
            names.push(name.to_string());
            let accepted = self.opts.accept_empty.iter().any(|a| a == name);
            let (by, way) = match at_start(fstab, file) {
                // (/ comes first, whatever fstab says of it.)
                _ if file == "/" => (
                    "mounted",
                    "/ can't be left out, so no flag allows this".to_string(),
                ),
                None => {
                    self.notes.push(format!("WARNING: {file} was mounted from {spec}, {what}: load doesn't make that again, and what the backup has of {file} goes into the file system above it"));
                    continue;
                }
                Some(stops) if accepted => {
                    self.accepted.insert(name.to_string());
                    let otherwise = if stops {
                        "stops in single-user mode otherwise"
                    } else {
                        "starts without it otherwise (failok)"
                    };
                    self.notes.push(format!("--accept-empty: {spec} isn't made again: what the backup has under {file} is restored into the filesystem above; the restored fstab still names it, so make it (or take the line out) before booting the restored system, which {otherwise}"));
                    continue;
                }
                Some(stops) => {
                    let then = if stops {
                        "stop at that line of its fstab"
                    } else {
                        "start without that mount (failok)"
                    };
                    (
                        "fstab",
                        format!(
                            "its files would go into the filesystem above, and the restored system would {then}. Move those files to a filesystem on a partition of a GPT or an MBR, then dump and back up again, or give --accept-empty {name} to restore without that mount"
                        ),
                    )
                }
            };
            let text = format!(
                "{file} was mounted from {spec}, {what}, which load can't make again; {way}"
            );
            self.coded(
                Problem::new(ProblemCode::FsUnrecognised, text)
                    .with("dev", name)
                    .with("mount", file)
                    .with("type", m.get_str("fstype").unwrap_or_default())
                    .with("by", by),
            );
        }
        names
    }
}

/// A mount of the dump's, on a partition that load makes again, that no line of
/// fstab makes (`Builder::unlisted`).
struct Unlisted<'a> {
    /// Its mount point.
    at: &'a str,
    /// Its type: ufs or msdosfs.
    kind: &'a str,
    /// The source's name of what it is on.
    src: String,
    /// The target's name of that.
    dev: String,
    /// The dump's record of it.
    mount: &'a Value,
}

/// Within a sentence, of a partition that load leaves empty: that no backup has its
/// files.  UNSURE: it may have been mounted, by FUSE, and a backup may have them.
fn not_in_backup(unsure: bool) -> String {
    if unsure {
        format!("{FUSE}, so this may be the only copy of what was on it")
    } else {
        "a backup made on FreeBSD doesn't have what was on it".into()
    }
}

/// The note TEXT, that what was on SRC isn't restored.
fn not_restored_note(src: &str, text: String) -> Note {
    Note::new(NoteCode::NotRestored, text)
        .with("device", src)
        .with("what", "unmounted_fs")
}

impl<'a> crate::load::commands::Builder<'a> {
    /// `FreeBSD`: the mount stage's mounts of what the source had mounted
    /// where no fstab line mounts anything (by hand, by a script), on a
    /// partition whose file system load makes again; added to MS.  Without
    /// them that file system comes back empty, its files in the one above.
    /// (Linux's: load/unlisted.rs.)
    pub(crate) fn by_hand_mounts(&mut self, ms: &mut Vec<(String, Cmd)>) {
        // autorewritten
        self.doubled_notes();
        for x in self.no_fstab_line() {
            let Unlisted {
                at,
                kind,
                src,
                dev,
                mount,
            } = x;
            if ms.iter().any(|(p, c)| p == at || c.argv.contains(&dev)) {
                continue;
            }
            let dir = if at == "/" {
                self.notes.push(format!("fstab has no line for /: {src}, which it was mounted from when the dump was made, is mounted there for the restore; the restored system has to find it as the source did (by vfs.root.mountfrom in its loader.conf, as a rule)"));
                self.opts.target.clone()
            } else {
                let so = if self.its_files_were_hidden(mount) {
                    "and what the backup has there, another mount's files, goes onto it"
                } else {
                    "so that its files go back on it"
                };
                self.notes.push(format!("the {kind} on {src} was mounted at {at} when the dump was made, though fstab has no line for it: mounted there for the restore, {so}; the restored fstab doesn't list it, as the source's didn't"));
                format!("{}{at}", self.opts.target)
            };
            // (ACLs that only its mount turned on: files' can't be set
            // without.)
            let had = mount.get_str("options").unwrap_or_default().split(',');
            let acls = had.filter(|o| matches!(*o, "acls" | "nfsv4acls"));
            let options: Vec<&str> = std::iter::once("rw").chain(acls).collect();
            ms.push((
                at.to_string(),
                Cmd::new(&["mount", "-t", kind, "-o", &options.join(","), &dev, &dir])
                    .why(format!("{src}: mounted by no fstab line")),
            ));
        }
    }

    /// Whether another mount covered M, one of the dump's.  (`bsd_unmounted_note`
    /// says that no backup has its files.)
    fn its_files_were_hidden(&self, m: &Value) -> bool {
        let mounts = self.layout.arr(&["storage", "mounts"]);
        // (By its record: of several that are the same, the first is asked of.)
        let i = mounts.iter().position(|x| x == m);
        i.is_some_and(|i| super::freebsd::is_covered(mounts, i))
    }

    /// The notes on those that `by_hand_mounts` passes over, though the backup has their
    /// files: a mount at the same place showed them (a nullfs of the place itself, a
    /// unionfs).
    fn doubled_notes(&mut self) {
        // autorewritten
        let mounts = self.layout.arr(&["storage", "mounts"]);
        for (i, m) in mounts.iter().enumerate() {
            let Some(dev) = m.get_str("device") else {
                continue;
            };
            if super::freebsd::is_covered(mounts, i) {
                continue;
            }
            let same_place = |x: &Value| x.get_str("target") == m.get_str("target");
            if !mounts[i + 1..].iter().any(same_place) {
                continue;
            }
            // (Of one that is mounted twice, another mount may bring them back.)
            let of_dev = |x: &&Value| x.get_str("device") == Some(dev);
            if mounts.iter().filter(of_dev).count() > 1 {
                continue;
            }
            if let Some(Unlisted { at, kind, src, .. }) = self.unlisted(m) {
                self.notes.push(format!("the {kind} on {src} was mounted at {at} when the dump was made, with another mount of the same files over it, and fstab has no line for it: it isn't mounted for the restore, so it comes back empty, and its files, which the backup has, go into the file system below {at}"));
            }
        }
    }

    /// `by_hand_mounts`'s mounts.
    fn no_fstab_line(&self) -> Vec<Unlisted<'a>> {
        // autorewritten
        let mounts = self.layout.arr(&["storage", "mounts"]);
        let mut out = Vec::new();
        for (i, m) in mounts.iter().enumerate() {
            // (One that a later one covers has no files in the backup.)
            let at = m.get_str("target");
            let source = m.get_str("source").unwrap_or_default();
            if mounts[i + 1..].iter().any(|x| x.get_str("target") == at)
                || self.was_hidden(source, at.unwrap_or_default())
            {
                continue;
            }
            out.extend(self.unlisted(m));
        }
        out
    }

    /// M, one of the dump's mounts, if it is of a partition that load makes again
    /// and no line of fstab mounts it.
    fn unlisted(&self, m: &'a Value) -> Option<Unlisted<'a>> {
        // autorewritten
        if self.fam != Some(super::Family::FreeBsd) {
            return None;
        }
        let (at, kind) = (m.get_str("target")?, m.get_str("fstype")?);
        let device = m.get_str("device")?;
        let src = super::geli::fstab_src(self.layout, m, device.to_string());
        let dev = self.names.dev(&src)?;
        // (Its line may name the place through a link.)
        let mounts_it = |e: &Value| {
            let same = e.get_str("file") == Some(at) || e.get_str("resolves_to") == Some(device);
            same && !self.line_off(e)
        };
        let fstab = self.layout.arr(&["storage", "fstab"]);
        let ours = matches!(kind, "ufs" | "msdosfs")
            && !fstab.iter().any(mounts_it)
            && self.filesystems.iter().any(|(d, ..)| *d == dev)
            && crate::load::commands::safe_target_subpath(at);
        ours.then_some(Unlisted {
            at,
            kind,
            src,
            dev,
            mount: m,
        })
    }

    /// Whether nothing was mounted by E, a line of fstab, when the dump was
    /// made: nothing at its place (which it may name through a link), or another
    /// file system over it there (whose files the backup has), though the dump
    /// knows the mounts.  E may be of a disk that wasn't there.  Not said of /,
    /// nor, where nothing else was there, of an ESP or what is below /boot,
    /// which the restore needs.
    pub(super) fn line_off(&self, e: &Value) -> bool {
        // autorewritten
        let Some(file) = e.get_str("file") else {
            return false;
        };
        if self.fam != Some(super::Family::FreeBsd) || !file.starts_with('/') || file == "/" {
            return false;
        }
        let mounts = self.layout.arr(&["storage", "mounts"]);
        let mounts_known = mounts.iter().any(|m| m.get_str("target") == Some("/"));
        if !mounts_known {
            return false;
        }
        let on = e.get_str("resolves_to");
        // (A mount's place has no link in it: where FILE has one, the mount is at the
        // real place.  There a mount of a disk left out doesn't count, as in
        // `mounts_here`; at FILE itself it does.)
        let real = self.fstab_real_mount_point(e, file);
        let seen_at_real = |at: &str| {
            let here = |m: &&Value| m.get_str("target") == Some(at) && self.is_here(m);
            mounts.iter().rfind(here)
        };
        let seen = top(mounts, file).or_else(|| seen_at_real(real.as_deref()?));
        if let Some(m) = seen {
            return match m.get_str("device") {
                Some(device) => on != Some(device),
                // (One on a mirror has no device in the dump.)
                None => m.get_str("not_on_disks").is_some(),
            };
        }
        let mut esps = self.layout.arr(&["boot", "esps"]).iter();
        let needed = file == "/boot"
            || file.starts_with("/boot/")
            || esps.any(|esp| esp.get_str("device") == on);
        on.is_some() && !needed && real.is_none()
    }

    /// Notes of the `unknown` partitions that the dump saw something on; their
    /// names.
    pub(crate) fn unknown_beside_freebsd(&mut self) -> Vec<String> {
        // autorewritten
        let mut names = Vec::new();
        for (x, is, seen) in unknown(&self.layout.v) {
            if !seen || self.names.dev(&x.dev).is_none() {
                continue;
            }
            let lacks = not_in_backup(x.lack == Lack::Fuse);
            self.comes_back_empty_note(&x.dev, &format!("it holds {is}"), &lacks);
            names.push(x.dev);
        }
        names
    }

    /// Whether SRC, with content of type TY, is another system's on a
    /// `FreeBSD` disk, which `format` makes nothing on; says so (of a mounted
    /// one, load/unrecognised.rs does).
    pub(crate) fn beside_freebsd(&mut self, src: &str, ty: &str) -> bool {
        // autorewritten
        if self.fam != Some(super::Family::FreeBsd) || !foreign(ty) {
            return false;
        }
        // (For `only_copy`, as `format` has them.)
        if self.closed_container(src) && !self.closed.iter().any(|x| x == src) {
            self.closed.push(src.to_string());
        }
        if let Some(u) = self.unmounted_at(src).filter(|u| u.foreign) {
            let lacks = not_in_backup(u.fuse);
            // (FUSE has a comma in it: after it, a semicolon.)
            let stop = if u.fuse { ';' } else { ',' };
            self.comes_back_empty_note(
                src,
                &format!("its {} is another system's", u.is),
                &format!("{lacks}{stop} FreeBSD can't make one"),
            );
        }
        true
    }

    /// The first of the `unmounted` that is SRC.
    fn unmounted_at(&self, src: &str) -> Option<Unmounted> {
        let all = unmounted(self.layout.v.get("storage")?);
        all.into_iter().find(|u| u.dev == src)
    }

    /// The note that SRC, of which WHAT says what is on it, comes back empty; LACKS
    /// says that its files are in no backup.
    fn comes_back_empty_note(&mut self, src: &str, what: &str, lacks: &str) {
        let text = format!(
            "{src}: WARNING: {what}, and comes back EMPTY: {lacks}, and whatever the target holds there is erased. If it holds data, back it up from its own system before restoring onto that disk"
        );
        self.coded_note(not_restored_note(src, text));
    }

    /// `FreeBSD`'s `unbacked_note` (load/unbacked.rs, whose words these are) for
    /// SRC, if it is one of the `unmounted`.
    pub(crate) fn bsd_unmounted_note(&mut self, src: &str) {
        // autorewritten
        let Some(u) = self.unmounted_at(src) else {
            return;
        };
        if self.not_restored(src) {
            return;
        }
        let (was, then) = if u.shut {
            ("wasn't attached", "attach and mount it")
        } else if u.covered {
            ("was covered by another mount", "unmount what covers it")
        } else {
            ("was mounted nowhere", "mount it")
        };
        // (It finds one only of what is covered: of any other of the `unmounted`
        // the dump has no mount.)
        let (anew, instead) = match self.nullfs_over(src) {
            Some(at) => (
                "without its files",
                format!(
                    ", what the backup has at {at}, the other mount's files, goes into it instead"
                ),
            ),
            None => ("EMPTY", String::new()),
        };
        let (is, line) = (&u.is, u.line_said());
        let text = format!(
            "{src}: WARNING: its {is} is made anew, {anew}: it {was} when the dump was made{line}, so no backup of files has what was on it{instead}, and whatever the target holds there is erased; if it holds data, {then} and back up again (or back it up another way) before restoring onto that disk"
        );
        let mut note = not_restored_note(src, text);
        if let Some((file, _)) = &u.line {
            note = note.with("mount", file.as_str());
        }
        self.coded_note(note);
    }

    /// Where SRC, a partition that another mount hid, is mounted for the restore all the
    /// same: only a nullfs hid it (`hidden_mounts` has none of those).  None where the
    /// dump has no mount of it.
    fn nullfs_over(&self, src: &str) -> Option<String> {
        // autorewritten
        let mounts = self.layout.arr(&["storage", "mounts"]);
        let i = mounts
            .iter()
            .rposition(|m| m.get_str("device") == Some(src))?;
        let at = mounts[i].get_str("target")?;
        if self.was_hidden(mounts[i].get_str("source")?, at) {
            return None;
        }
        let mut fstab = self.layout.arr(&["storage", "fstab"]).iter();
        let mounted = match fstab.find(|e| e.get_str("resolves_to") == Some(src)) {
            Some(line) => !self.line_off(line),
            // (By `by_hand_mounts`, then, which takes the last one at a place.)
            None => mounts[i + 1..]
                .iter()
                .all(|m| m.get_str("target") != Some(at)),
        };
        mounted.then(|| at.to_string())
    }

    /// `FreeBSD`: whether fstab's line E (at FILE, on SRC) isn't mounted for the
    /// restore, since it wasn't when the dump was made (`line_off`): what the
    /// backup has at FILE is the file system's below, whose files would go into
    /// this one.  Says so.  (Linux's: load/unlisted.rs `line_unmounted`.)
    pub(crate) fn bsd_line_unmounted(&mut self, e: &Value, file: &str, src: &str) -> bool {
        // autorewritten
        if !self.line_off(e) {
            return false;
        }
        let mounts = self.layout.arr(&["storage", "mounts"]);
        let note = if let Some(over) = top(mounts, file) {
            match over.get_str("not_on_disks") {
                Some(what) => format!(
                    "something else was mounted over fstab's {file} ({src}) when the dump was made, {what}, which load doesn't make: its files go into the file system below {file}, not onto {src}; the restored system mounts {file} as its fstab says, over them"
                ),
                None => format!(
                    "another file system was mounted over fstab's {file} ({src}) when the dump was made: the backup has that one's files, and they go back onto it; the restored system mounts {file} as its fstab says"
                ),
            }
        } else {
            let on = e.get_str("resolves_to");
            let elsewhere = mounts.iter().find(|m| m.get_str("device") == on);
            let files = match elsewhere.and_then(|m| m.get_str("target")) {
                Some(at) => format!("its files come back through {at}, where it was mounted"),
                None => "it isn't for the restore either".into(),
            };
            format!(
                "fstab's {file} ({src}) wasn't mounted when the dump was made: {files}; what the backup has at {file} goes back into the file system below it"
            )
        };
        self.notes.push(note);
        true
    }

    /// The mount points of those of `by_hand_mounts` that are FATs
    /// (`msdosfs_roots_spared`).
    pub(crate) fn by_hand_fats(&self) -> Vec<String> {
        let all = self.no_fstab_line().into_iter();
        all.filter(|x| x.kind == "msdosfs")
            .map(|x| x.at.to_string())
            .collect()
    }
}

/// The driver a disk's name is of: "ada" of ada0; nvd is `NVMe`'s nda.
fn driver(disk: &str) -> &str {
    match disk.trim_end_matches(|c: char| c.is_ascii_digit()) {
        "nvd" => "nda",
        name => name,
    }
}

/// Whether NAME, without its /dev/, is the disk DISK or something on it: ada1p2
/// and ada1 are of ada1, ada10 isn't.
fn is_of_disk(name: &str, disk: &str) -> bool {
    name.strip_prefix(disk)
        .is_some_and(|rest| !rest.starts_with(|c: char| c.is_ascii_digit()))
}

/// Whether FreeBSD's rc(8) stops in single-user mode where E, a line of fstab,
/// can't be mounted.
fn start_needs(e: &Value) -> bool {
    !has_option(e, "noauto") && !has_option(e, "failok")
}

/// `load`'s warning of the lines of FSTAB that name a partition by a disk of
/// another driver than the new one's (PAIRS, source and target): /dev/ada0p2
/// on what is nda0 now.  FreeBSD's installer writes such lines, and nothing
/// finds the root by them after a change from SATA to `NVMe`.
pub(super) fn renamed_disks(fstab: &[Value], pairs: &[(String, String)]) -> Option<String> {
    // autorewritten
    let lines: Vec<_> = fstab.iter().filter_map(|e| renamed(e, pairs)).collect();
    // (Of several such disks, the first line's is named.)
    let (_, old, new) = lines.first()?;
    let files: Vec<String> = lines.iter().map(|(file, ..)| (*file).to_string()).collect();
    let stop = if files.iter().any(|f| f == "/") {
        "stops at a `mountroot>` prompt"
    } else {
        "stops in single-user mode"
    };
    Some(format!(
        "/etc/fstab names {} by the old disk's name, {old}, and the new disk is another kind of disk, {new} here: the restored system finds no {old} and {stop}. Before its first start, mount its root and put the new names in its /etc/fstab, and in its /etc/rc.conf and /boot/loader.conf where they name {old}. (A line by GPT label, /dev/gpt/..., in the source's fstab holds on any disk.)",
        crate::load::plan::and_list(&files)
    ))
}

/// The mount point of E, a line of fstab, its old disk and the new one, if
/// `renamed_disks` warns of it: not of a line that the start doesn't need.
fn renamed<'a>(e: &'a Value, pairs: &'a [(String, String)]) -> Option<(&'a str, &'a str, &'a str)> {
    // autorewritten
    let file = e.get_str("file")?;
    let name = e.get_str("spec")?.strip_prefix("/dev/")?;
    let on = e.get_str("resolves_to")?;
    let (old, new) = pairs.iter().find(|(old, new)| {
        is_of_disk(on, old) && driver(old) != driver(new.trim_start_matches("/dev/"))
    })?;
    // (By the disk's own name, or its other one, /dev/nvd0 for nda0.)
    let by_disk = is_of_disk(name, old)
        || super::freebsd::own_name(name).is_some_and(|own| is_of_disk(&own, old));
    (by_disk && start_needs(e) && file.starts_with('/'))
        .then(|| (file, old.as_str(), new.trim_start_matches("/dev/")))
}

/// Whether TEXT names the disk DISK or a partition of it: ada1p1 and
/// `geli_ada1_flags` name ada1, ada10 and vtbda1 don't.
fn names_disk(text: &str, disk: &str) -> bool {
    text.match_indices(disk).any(|(i, _)| {
        let (before, after) = (&text[..i], &text[i + disk.len()..]);
        // (A p or an s after it begins a partition's name: ada1p1, da0s1.)
        let in_a_word = before.ends_with(|c: char| c.is_ascii_alphanumeric())
            || after.starts_with(|c: char| c.is_ascii_alphanumeric() && !matches!(c, 'p' | 's'));
        let in_a_host_name = after.starts_with('.') && !after.starts_with(".eli");
        !in_a_word && !in_a_host_name
    })
}

/// The files that the loader reads its settings from, in its order, so that the
/// last one with a setting wins (loader.conf(5): `loader_conf_files`,
/// `loader_conf_dirs`, then `local_loader_conf_files`, as they are by default).
/// Within loader.conf.d it has no fixed order: it takes the files as the
/// directory gives them.  Theirs here, by name, is only a steady one.
pub(super) fn loader_conf_files(sys: &Sys) -> Vec<String> {
    let mut files = vec!["/boot/loader.conf".to_string()];
    let of_dir = files_in(sys, "/boot/loader.conf.d").into_iter();
    files.extend(of_dir.filter(|file| file.ends_with(".conf")));
    files.push("/boot/loader.conf.local".into());
    files
}

/// The files that rc.d/geli reads its settings from, in rc.subr's order, as
/// `loader_conf_files`: /etc's, then those beside `local_startup`'s default.
/// An rc.conf.d/geli can be a directory of them, less the hidden ones.
pub(super) fn rc_conf_files(sys: &Sys) -> Vec<String> {
    let mut files = ["/etc/rc.conf", "/etc/rc.conf.local"]
        .map(String::from)
        .to_vec();
    for own in ["/etc/rc.conf.d/geli", "/usr/local/etc/rc.conf.d/geli"] {
        if sys.is_dir(own) {
            let hidden = format!("{own}/.");
            let of_dir = files_in(sys, own).into_iter();
            files.extend(of_dir.filter(|file| !file.starts_with(&hidden)));
        } else {
            files.push(own.into());
        }
    }
    files
}

/// The paths in the directory DIR, in the order of their bytes (`Sys::list` has
/// 2 before 10).
fn files_in(sys: &Sys, dir: &str) -> Vec<String> {
    let mut names = sys.list(dir);
    names.sort();
    names.iter().map(|name| format!("{dir}/{name}")).collect()
}

/// The settings of loader.conf and rc.conf that name one of DISKS, for `load`
/// to warn where a new disk has another name; None where there are none.
pub(super) fn disk_settings<'a>(
    sys: &Sys,
    disks: impl Iterator<Item = &'a str>,
) -> Option<Vec<Value>> {
    // autorewritten
    let paths = loader_conf_files(sys).into_iter().chain(rc_conf_files(sys));
    let texts = paths.filter_map(|path| {
        let text = sys.read(&path)?;
        Some((path, text))
    });
    let texts: Vec<(String, String)> = texts.collect();
    let files: Vec<(&str, Vec<(&str, &str)>)> = texts
        .iter()
        .map(|(path, text)| (path.as_str(), settings_in(text)))
        .collect();

    let mut out = Vec::new();
    for disk in disks {
        for (file, settings) in &files {
            let its: Vec<&str> = settings
                .iter()
                .filter(|(name, value)| names_disk(name, disk) || names_disk(value, disk))
                .map(|(name, _)| *name)
                .collect();
            if !its.is_empty() {
                let found = crate::json::Obj::new()
                    .set("disk", disk)
                    .set("file", *file)
                    .set("settings", its);
                out.push(found.build());
            }
        }
    }
    (!out.is_empty()).then_some(out)
}

/// The settings of TEXT, a loader.conf or rc.conf: name and value.
/// (vfs.root.mountfrom has points: no name for `parse_conf`.)
fn settings_in(text: &str) -> Vec<(&str, &str)> {
    text.lines()
        .map(str::trim)
        .filter(|line| !line.starts_with('#'))
        .filter_map(|line| line.split_once('='))
        .map(|(name, value)| (name.trim(), value))
        .collect()
}

/// `load`'s warnings of SETTINGS (`disk_settings`') that name a disk whose new
/// one is of another driver (PAIRS, source and target).
pub(super) fn settings_of_old_disks(settings: &[Value], pairs: &[(String, String)]) -> Vec<String> {
    // autorewritten
    let warning = |s: &Value| {
        let (old, file) = (s.get_str("disk")?, s.get_str("file")?);
        let (_, new) = pairs.iter().find(|(source, _)| source == old)?;
        let new = new.trim_start_matches("/dev/");
        if driver(old) == driver(new) {
            return None;
        }
        let names = s.arr_at(&["settings"]).iter().filter_map(Value::as_str);
        let names: Vec<String> = names.map(String::from).collect();
        let names = crate::load::plan::and_list(&names);
        Some(format!(
            "{file} names the old disk, {old} ({names}), and the new disk is another kind of disk, {new} here: that does nothing on the restored system until it names the new disk. Where it unlocks a GELI provider or says where / is, change it before the first start, which stops otherwise"
        ))
    };
    settings.iter().filter_map(warning).collect()
}

/// What `load` says of E, an fstab line whose device the dump found on none
/// of its disks: FreeBSD's rc(8) stops in single-user mode when such a line
/// can't be mounted, unless it is noauto or failok, and goes on without a
/// swap.  None for a line that asks for no disk.
pub(super) fn nowhere(e: &Value) -> Option<String> {
    // autorewritten
    let (file, spec, ty) = (e.get_str("file")?, e.get_str("spec")?, e.get_str("type")?);
    provider(spec)?;
    let none = format!(
        "{spec}, which the backup has on none of its disks (a gmirror(8) or gstripe(8) volume, or a BSD disklabel's partition, perhaps): bko-holt load doesn't make it"
    );
    if ty == "swap" {
        // (A ZFS volume is made with its pool.)
        let made = spec.starts_with("/dev/zvol/");
        return (!made).then(|| format!("/etc/fstab has swap on {none}. The restored system starts without that swap until you make it or change that line"));
    }
    let below_root = file.starts_with('/') && file != "/";
    let of_a_disk = !CD_TYPES.contains(&ty);
    (below_root && of_a_disk && start_needs(e)).then(|| format!("/etc/fstab mounts {file} from {none}. What the backup has of {file} goes into the file system above it, and the restored system stops in single-user mode at its first start until you change that line"))
}

/// `dump`'s warnings of the swap that FSTAB, as the dump has it, names on what
/// load doesn't make (a gmirror).  A line for nothing that is there says
/// nothing.
pub(super) fn warn_swap(sys: &Sys, fstab: &Value) {
    // autorewritten
    let lines = fstab.as_array().map_or(&[][..], Vec::as_slice).iter();
    let names: Vec<&str> = lines
        .filter(|e| e.get_str("type") == Some("swap") && e.get_str("resolves_to").is_none())
        .filter_map(|e| provider(e.get_str("spec")?))
        .collect();
    if names.is_empty() {
        return;
    }
    let conftxt = sys
        .ask("sysctl", &["-n", "kern.geom.conftxt"])
        .unwrap_or_default();
    for name in names {
        // (A onetime provider is there while the swap is in use.)
        let plain = name.strip_suffix(".eli").unwrap_or(name);
        if let Some(what) = unmade(&stack(&conftxt, plain)) {
            sys.warn(format!("/etc/fstab has swap on /dev/{name}, {what}: bko-holt load doesn't make that again, and the restored system starts without that swap until you make it or change that line"));
        }
    }
}

/// E, an fstab line that names its disk by the serial number (GEOM's diskid/):
/// what to say of it, None for any other line.
pub(super) fn by_serial(e: &Value) -> Option<String> {
    // autorewritten
    let (file, spec) = (e.get_str("file")?, e.get_str("spec")?);
    if !spec.starts_with("/dev/diskid/") {
        return None;
    }
    let swap = e.get_str("type") == Some("swap");
    let place = if swap { "swap" } else { file };
    let then = if swap {
        "the restored system starts without that swap"
    } else if file == "/" {
        "the restored system stops at a `mountroot>` prompt"
    } else if has_option(e, "noauto") {
        "nothing can be mounted by it"
    } else if has_option(e, "failok") {
        "the restored system starts without that mount (failok)"
    } else {
        "the restored system stops in single-user mode at its first start"
    };
    Some(format!(
        "/etc/fstab names {place}'s disk by its serial number ({spec}). On a disk with another serial number that line finds nothing, and {then}, until the line is changed: name the partition by a GPT label (/dev/gpt/...) instead"
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::load::commands::{self, Built};
    use crate::load::layout::Layout;
    use crate::load::target::Mapping;
    use crate::load::{Parsed, Stage, parse_args};
    use crate::other::freebsd::tests::{beside, plan_of};
    use crate::sys::FakeRunner;
    use crate::testutil::Tree;

    /// `kern.geom.conftxt` as FreeBSD 15.1 printed it (2026-12-28): two disks
    /// with a mirror per partition, a disk with an MBR and a BSD disklabel in
    /// its slice, a disklabel on a bare disk, and a memory disk.
    const GEOM: &str = "\
0 MD md0 67108864 512 u 0 s 512 f 0 fs 0 l 67108864 t vnode file /usr/swap0
0 DISK vtbd1 3221225472 512 hd 16 sc 63
1 PART vtbd1p3 2952224768 512 i 3 o 268980224 ty freebsd-ufs xs GPT xt 516e7cb6-6ecf-11d6-8ff8-00022d09712b
2 MIRROR mirror/root 2952224256 512
0 DISK vtbd0 3221225472 512 hd 16 sc 63
1 PART vtbd0p3 2952224768 512 i 3 o 268980224 ty freebsd-ufs xs GPT xt 516e7cb6-6ecf-11d6-8ff8-00022d09712b
2 MIRROR mirror/root 2952224256 512
1 PART vtbd0p1 524288 512 i 1 o 20480 ty freebsd-boot xs GPT xt 83bd6b9d-7f41-11dc-be0b-001560b84f0f
2 LABEL gptid/3b279c19-025b-11f2-afe8-d3d0da32385d 524288 512 i 0 o 0
0 DISK vtbd2 4294967296 512 hd 16 sc 63
1 PART vtbd2s1 4294935040 512 i 1 o 32256 ty freebsd xs MBR xt 165
2 PART vtbd2s1e 2415886848 512 i 5 o 1879048192 ty freebsd-ufs xs BSD xt 7
0 DISK vtbd3 3221225472 512 hd 16 sc 63
1 PART vtbd3a 2147483648 512 i 1 o 0 ty freebsd-ufs xs BSD xt 7
";
    const ASKS: &str = "sysctl -n kern.geom.conftxt";

    /// A system whose GEOM tree is GEOM (None: sysctl gives no answer), and
    /// the commands it is asked.
    fn system(geom: Option<&str>) -> (Sys, std::rc::Rc<std::cell::RefCell<Vec<String>>>) {
        let mut runner = FakeRunner::default();
        if let Some(tree) = geom {
            runner = runner.with(ASKS, tree);
        }
        let calls = runner.calls.clone();
        (Sys::new("/nonexistent", Box::new(runner), true), calls)
    }

    fn json(text: &str) -> Value {
        crate::json::parse(text).unwrap_or_else(|e| panic!("{e}: {text}"))
    }

    /// A line of fstab as a dump has it, of a device on none of its disks.
    fn line(spec: &str, file: &str, ty: &str, options: &str) -> Value {
        let l = format!("{spec} {file} {ty} {options} 0 0\n");
        crate::mounts::parse_fstab(&l)[0].to_json(None)
    }

    /// `line`, of the partition DEV by its own name.
    fn line_of(dev: &str, file: &str, ty: &str, options: &str) -> Value {
        let mut e = line(&format!("/dev/{dev}"), file, ty, options);
        e.put("resolves_to", dev);
        e
    }

    /// A mount as a dump has it, of a device on none of its disks.
    fn mount(source: &str, target: &str, ty: &str, options: &str) -> Value {
        let mut m = json("{}");
        m.put("target", target);
        m.put("source", source);
        m.put("fstype", ty);
        m.put("options", options);
        m.put("device", Value::Null);
        m
    }

    /// `mount`, of the partition DEV.
    fn mount_of(dev: &str, target: &str, ty: &str, options: &str) -> Value {
        let mut m = mount(&format!("/dev/{dev}"), target, ty, options);
        m.put("device", dev);
        m
    }

    /// `mount`, of a UFS on the mirror mirror/data.
    fn mirror_at(target: &str) -> Value {
        let mut m = mount("/dev/mirror/data", target, "ufs", "rw");
        m.put("not_on_disks", "a gmirror(8) volume");
        m
    }

    fn with(mut v: Value, key: &str, x: impl Into<Value>) -> Value {
        v.put(key, x);
        v
    }

    // ---- What GEOM stacks ----

    #[test]
    fn a_stack_goes_from_the_provider_down_to_the_disk() {
        let of = |tree: &str, name: &str| -> Vec<String> {
            let all = stack(tree, name).into_iter();
            all.map(|p| format!("{} {} {}", p.class, p.name, p.scheme.unwrap_or("-")))
                .collect()
        };
        // (A mirror is there under each of its disks: the first.)
        let mirror = ["MIRROR mirror/root -", "PART vtbd1p3 GPT", "DISK vtbd1 -"];
        assert_eq!(of(GEOM, "mirror/root"), mirror);
        let slice = ["PART vtbd2s1e BSD", "PART vtbd2s1 MBR", "DISK vtbd2 -"];
        assert_eq!(of(GEOM, "vtbd2s1e"), slice);
        assert_eq!(of(GEOM, "vtbd3"), ["DISK vtbd3 -"]);
        assert!(of(GEOM, "vtbd").is_empty() && of("", "vtbd0").is_empty());
        // Lines that aren't a provider's are passed over; a scheme left out.
        let odd = "0 DISK ada0 1\n\nx PART ada0p9 1\n1 PART\n-1 DISK ada9 1\n1 PART ada0p1 1 xs\n";
        assert_eq!(of(odd, "ada0p1"), ["PART ada0p1 -", "DISK ada0 -"]);
        assert!(of(odd, "ada0p9").is_empty() && of(odd, "ada9").is_empty());
    }

    /// Each class that load doesn't make, itself and under a label; and each table.
    #[test]
    fn what_load_does_not_make_of_a_stack() {
        let said = |tree: &str, name: &str| unmade(&stack(tree, name));
        for (class, tool) in [
            ("MIRROR", "gmirror(8)"),
            ("STRIPE", "gstripe(8)"),
            ("CONCAT", "gconcat(8)"),
            ("RAID", "graid(8)"),
            ("RAID3", "graid3(8)"),
            ("JOURNAL", "gjournal(8)"),
            ("VIRSTOR", "gvirstor(8)"),
            ("SHSEC", "gshsec(8)"),
            ("MULTIPATH", "gmultipath(8)"),
            ("CACHE", "gcache(8)"),
            ("VINUM", "gvinum(8)"),
            ("BDE", "gbde(8)"),
            ("LINUX_LVM", "geom_linux_lvm(4)"),
        ] {
            let tree = format!("0 DISK ada0 1\n1 {class} x/y 1\n2 LABEL ufs/z 1\n");
            assert_eq!(said(&tree, "x/y"), Some(format!("a {tool} volume")));
            let on_it = Some(format!("on x/y, a {tool} volume"));
            assert_eq!(said(&tree, "ufs/z"), on_it);
        }
        for (table, want) in [
            ("xs BSD", Some("a partition of the BSD disklabel on ")),
            (
                "xs APPLE",
                Some("a partition of the APPLE partition table on "),
            ),
            (
                "xs BSD64",
                Some("a partition of the BSD64 partition table on "),
            ),
            ("xs GPT", None),
            ("xs MBR", None),
            ("xs EBR", None),
            ("", None),
        ] {
            let on = |under: &str| want.map(|w| format!("{w}{under}"));
            let tree = format!("0 DISK ada0 1\n1 PART ada0x 1 {table}\n2 LABEL ufs/z 1\n");
            assert_eq!(said(&tree, "ada0x"), on("ada0"), "{table}");
            assert_eq!(said(&tree, "ufs/z"), on("ada0"), "{table}, by a label");
            let alone = format!("0 PART ada0x 1 {table}\n");
            assert_eq!(said(&alone, "ada0x"), on("the disk"), "{table}, alone");
        }
        // The first from above is said; nothing of what load makes, or doesn't know.
        let both = "0 DISK ada0 1\n1 MIRROR mirror/gm0 1\n2 PART mirror/gm0a 1 xs BSD\n3 ELI mirror/gm0a.eli 1\n";
        let first = "a partition of the BSD disklabel on mirror/gm0";
        assert_eq!(said(both, "mirror/gm0a.eli").as_deref(), Some(first));
        let new = "0 DISK ada0 1\n1 NEW x 1\n2 ELI x.eli 1\n";
        assert_eq!(said(new, "x.eli"), None);
    }

    #[test]
    fn the_names_of_what_a_disk_may_hold() {
        for (spec, name) in [
            ("/dev/ada0p2", Some("ada0p2")),
            ("/dev/mirror/gm0", Some("mirror/gm0")),
            ("/dev/ufs/data", Some("ufs/data")),
            // Memory disks and CDs have a number; these are other names.
            ("/dev/md0", None),
            ("/dev/md12p1", None),
            ("/dev/md0a", None),
            ("/dev/cd0", None),
            ("/dev/mdata1", Some("mdata1")),
            ("/dev/md", Some("md")),
            ("/dev/cdrom", Some("cdrom")),
            ("/dev/fuse", None),
            ("/dev/fuse0", None),
            ("/dev/gpt/fuse", Some("gpt/fuse")),
            ("tank/data", None),
            ("md99", None),
            ("", None),
        ] {
            assert_eq!(provider(spec), name, "{spec}");
        }
    }

    /// Bsd-night U: newfs -L on a whole disk, or inside GELI: the label is
    /// that provider's.
    #[test]
    fn a_label_of_a_whole_disk_or_inside_geli() {
        let tree = "\
0 DISK vtbd1 1048576 512 hd 16 sc 63
1 LABEL ufs/backup 1048576 512 i 0 o 0
1 LABEL label/other 1048576 512 i 0 o 0
2 LABEL msdosfs/STICK 1048576 512 i 0 o 0
0 DISK vtbd0 4194304 512 hd 16 sc 63
1 PART vtbd0p2 1048576 512 i 2 o 20480 ty freebsd-ufs xs GPT xt 516e7cb6
2 LABEL ufsid/6b31c18a36fb7b6b 1048576 512 i 0 o 0
1 PART vtbd0p4 1048576 512 i 4 o 1069056 ty freebsd-ufs xs GPT xt 516e7cb6
2 ELI vtbd0p4.eli 1044480 4096
3 LABEL ufs/homefs 1044480 4096 i 0 o 0
3 LABEL ext2fs/linux 1044480 4096 i 0 o 0
3 LABEL ufsid/7c42 1044480 4096 i 0 o 0
";
        for (spec, on) in [
            ("/dev/ufs/backup", Some("/dev/vtbd1")),
            // (A label on a label.)
            ("/dev/msdosfs/STICK", Some("/dev/vtbd1")),
            ("/dev/ufs/homefs", Some("/dev/vtbd0p4.eli")),
            ("/dev/ext2fs/linux", Some("/dev/vtbd0p4.eli")),
            ("/dev/ufsid/7c42", Some("/dev/vtbd0p4.eli")),
            // (A partition's: `resolve` finds it.)
            ("/dev/ufsid/6b31c18a36fb7b6b", None),
            ("/dev/ufs/none", None),
        ] {
            let (sys, calls) = system(Some(tree));
            assert_eq!(labelled(&sys, spec).as_deref(), on, "{spec}");
            assert_eq!(*calls.borrow(), [ASKS], "{spec}");
        }
        // Not a content's label: GEOM isn't even asked.
        for spec in [
            "/dev/vtbd1",
            "/dev/label/other",
            "ufs/backup",
            "/dev/ufs",
            "/dev/zvol/tank/ufs/x",
        ] {
            let (sys, calls) = system(Some(tree));
            assert_eq!(labelled(&sys, spec), None, "{spec}");
            assert!(calls.borrow().is_empty(), "{spec}");
        }
        // (`run`: no answer, not once more.)
        let (sys, calls) = system(None);
        assert_eq!(labelled(&sys, "/dev/ufs/backup"), None);
        assert_eq!(*calls.borrow(), [ASKS]);
    }

    /// The `unplaced` of MOUNTS (lines of fstab's kind) with the tree GEOM, where the
    /// dump has /dev/vtbd0p9: "FILE SPEC: WHAT [UNDER]".
    fn found(mounts: &str, geom: Option<&str>) -> Vec<String> {
        let mounts = crate::mounts::parse_fstab(mounts);
        let all = unplaced(&system(geom).0, &mounts, &|spec| spec == "/dev/vtbd0p9");
        all.iter()
            .map(|u| format!("{} {}: {} [{}]", u.file, u.spec, u.what, u.under.join(" ")))
            .collect()
    }

    /// Bsd-night U, a02 to a04: a root on a BSD disklabel's partition or a
    /// gmirror gave a dump without a word, which load then refused.
    #[test]
    fn mounts_of_what_is_on_no_disk_of_the_dump() {
        let mounts = "\
/dev/vtbd0p9 / ufs rw 1 1
/dev/mirror/root /m ufs rw 2 2
/dev/vtbd2s1e /usr ufs rw 2 2
/dev/vtbd3a /old ufs rw 2 2
/dev/vtbd7p1 /gone ufs rw 2 2
";
        let nowhere = "which the dump finds on none of its disks";
        let want = [
            // Under each of the mirror's disks.
            "/m /dev/mirror/root: a gmirror(8) volume [vtbd1p3 vtbd1 vtbd0p3 vtbd0]",
            "/usr /dev/vtbd2s1e: a partition of the BSD disklabel on vtbd2s1 [vtbd2s1 vtbd2]",
            "/old /dev/vtbd3a: a partition of the BSD disklabel on vtbd3 [vtbd3]",
            &format!("/gone /dev/vtbd7p1: {nowhere} []"),
        ];
        assert_eq!(found(mounts, Some(GEOM)), want);
        // No answer from GEOM.
        let none = format!("/ /dev/mirror/root: {nowhere} []");
        assert_eq!(found("/dev/mirror/root / ufs rw 1 1\n", None), [none]);
        let apm = "0 DISK vtbd1 314572800 512 hd 16 sc 63\n1 PART vtbd1s2 314563584 512 i 1 o 9216 ty freebsd-ufs xs APPLE xt FreeBSD-UFS\n";
        let want = "/a /dev/vtbd1s2: a partition of the APPLE partition table on vtbd1 [vtbd1]";
        assert_eq!(found("/dev/vtbd1s2 /a ufs rw 2 2\n", Some(apm)), [want]);
        // A mirror of a disk and a memory disk: the first of them counts.
        let (disk, md) = (
            "0 DISK ada0 1\n1 MIRROR mirror/m 1\n",
            "0 MD md1 1\n1 MIRROR mirror/m 1\n",
        );
        let mirror = "/dev/mirror/m /m ufs rw 2 2\n";
        let want = "/m /dev/mirror/m: a gmirror(8) volume [ada0 md1]";
        assert_eq!(found(mirror, Some(&format!("{disk}{md}"))), [want]);
        assert_eq!(found(mirror, Some(&format!("{md}{disk}"))), [""; 0]);
    }

    /// GEOM is asked once for all, and only where a mount is left to look for.
    #[test]
    fn geom_is_asked_only_where_it_has_to_be() {
        let known = "/dev/vtbd0p9 / ufs rw 1 1\n/dev/md0 /ram ufs rw 0 0\nzroot/x /x zfs rw 0 0\n";
        let two = "/dev/mirror/a /a ufs rw 0 0\n/dev/mirror/b /b ufs rw 0 0\n";
        for (mounts, geom, asked) in [
            ("", Some(GEOM), 0),
            (known, Some(GEOM), 0),
            (two, Some(GEOM), 1),
            // (`ask`: no answer, once more.)
            (two, None, 2),
        ] {
            let (sys, calls) = system(geom);
            let all = crate::mounts::parse_fstab(mounts);
            unplaced(&sys, &all, &|spec| spec == "/dev/vtbd0p9");
            assert_eq!(*calls.borrow(), vec![ASKS; asked], "{mounts}");
        }
    }

    #[test]
    fn what_no_disk_of_a_dump_holds_isnt_missed() {
        let all = "/dev/vtbd0p9 / ufs rw 1 1\n/dev/md0 /ram ufs rw 0 0\n/dev/cd0 /cd cd9660 ro 0 0\n/dev/fuse /mnt fusefs rw 0 0\nzroot/x /x zfs rw 0 0\ntmpfs /tmp tmpfs rw 0 0\n/home/a /b nullfs rw 0 0\n";
        assert!(found(all, Some(GEOM)).is_empty());
        // A label on a memory disk; and the review: a mounted CD, by its
        // label, made load refuse a healthy PC.
        let md = "0 MD md0 1 512 u 0\n1 LABEL ufs/ram 1 512 i 0 o 0\n";
        // (Its class says it, whatever its name is.)
        let named = "0 MD ramdisk 1 512 u 0\n1 LABEL ufs/ram 1 512 i 0 o 0\n";
        let cd = "0 DISK cd0 700000000 2048 hd 0 sc 0\n1 LABEL iso9660/FREEBSD 700000000 2048 i 0 o 0\n1 LABEL ufs/ONCD 1 2048 i 0 o 0\n";
        for (mounts, tree) in [
            ("/dev/ufs/ram /ram ufs rw 0 0\n", md),
            ("/dev/ufs/ram /ram ufs rw 0 0\n", named),
            ("/dev/iso9660/FREEBSD /cdrom cd9660 ro,failok 0 0\n", cd),
            ("/dev/iso9660/DVD /dvd udf ro 0 0\n", cd),
            ("/dev/ufs/ONCD /cd ufs ro 0 0\n", cd),
        ] {
            assert_eq!(found(mounts, Some(tree)), [""; 0], "{mounts}");
        }
    }

    /// Bsd-night U, j18: a UFS on a ZFS volume isn't refused here; one on a
    /// partition of a volume is.
    #[test]
    fn a_ufs_on_a_zfs_volume_is_left_to_zfs() {
        let volume = "/dev/zvol/tank/vol /vol ufs rw 0 0\n";
        // (With `volmode=geom` GEOM has the volume, else it doesn't.)
        let geom = "0 ZFS::ZVOL zvol/tank/vol 419430400 512\n1 PART zvol/tank/volp1 419389440 512 i 1 o 20480 ty freebsd-ufs xs GPT\n";
        for tree in [GEOM, geom] {
            assert_eq!(found(volume, Some(tree)), [""; 0]);
        }
        let nowhere = "which the dump finds on none of its disks";
        let on_part = "/dev/zvol/tank/volp1 /vol ufs rw 0 0\n";
        let want = format!("/vol /dev/zvol/tank/volp1: {nowhere} [zvol/tank/vol]");
        assert_eq!(found(on_part, Some(geom)), [want]);
        let fat = "/dev/zvol/tank/vol /vol msdosfs rw 0 0\n";
        let want = format!("/vol /dev/zvol/tank/vol: {nowhere} []");
        assert_eq!(found(fat, Some(geom)), [want]);
    }

    /// Bsd-night U: what a later mount covers is in no backup.
    #[test]
    fn a_covered_mount_is_said() {
        let said = |table: &str| {
            let (sys, _) = system(None);
            warn_covered(&sys, &crate::mounts::parse_fstab(table));
            sys.warnings()
        };
        let table = "\
/dev/vtbd0p2 / ufs rw 1 1
devfs /dev devfs rw 0 0
/dev/vtbd0p4 /data ufs rw 2 2
/dev/vtbd0p5 /data/sub ufs rw 2 2
/dev/vtbd0p6 /data2 ufs rw 2 2
/home /data2 unionfs rw 0 0
/dev/vtbd1p1 /data ufs rw 2 2
";
        let text = |spec: &str, at: &str| {
            format!(
                "{spec} is mounted at {at}, and /dev/vtbd1p1 was mounted over it at /data later: a backup doesn't have what is on {spec}. Unmount what covers it, then dump and back up again"
            )
        };
        let want = [
            text("/dev/vtbd0p4", "/data"),
            text("/dev/vtbd0p5", "/data/sub"),
        ];
        assert_eq!(said(table), want);
        // What is a file system to restore, and what isn't.
        for (first, warned) in [
            ("/dev/ada0p1 /x ufs", 1),
            ("/dev/ada0p1 /x msdosfs", 1),
            ("/dev/ada0p1 /x ext2fs", 1),
            ("tank/data /x zfs", 1),
            ("tank/data@old /x zfs", 0),
            ("tmpfs /x tmpfs", 0),
            ("/dev/cd0 /x cd9660", 0),
        ] {
            let table = format!("{first} rw 0 0\n/dev/vtbd1p1 /x ufs rw 0 0\n");
            assert_eq!(said(&table).len(), warned, "{first}");
        }
        // The first that covers it is named; an earlier mount covers nothing.
        let table =
            "/dev/a /x ufs rw\n/dev/ada0p1 /x/y ufs rw\n/dev/b /x ufs rw\n/dev/c /x ufs rw\n";
        let w = said(table);
        assert_eq!(w.len(), 3, "{w:?}");
        assert!(
            w[1].starts_with("/dev/ada0p1 is mounted at /x/y, and /dev/b was "),
            "{w:?}"
        );
    }

    // ---- What another system has, and what nothing had mounted ----

    #[test]
    fn what_is_another_systems() {
        use crate::other::Family;
        let on = |ty: &str| json(&format!(r#"{{"content": {{"type": "{ty}"}}}}"#));
        let freebsd = json(r#"{"os": {"family": "freebsd"}}"#);
        for (ty, its) in [
            ("ufs", false),
            ("vfat", false),
            ("msdos", false),
            ("swap", false),
            ("geli", false),
            ("zfs_member", false),
            ("ext4", true),
            ("ntfs", true),
            ("crypto_LUKS", true),
        ] {
            assert_eq!(foreign(ty), its, "{ty}");
            let d = on(ty);
            assert_eq!(foreign_on(&freebsd, &d), its.then_some(ty), "{ty}");
            let c = d.get("content").unwrap();
            assert_eq!(is_foreign(Some(Family::FreeBsd), c), its, "{ty}");
            assert!(
                !is_foreign(Some(Family::NetBsd), c) && !is_foreign(None, c),
                "{ty}"
            );
        }
        let linux = json(r#"{"os": {}}"#);
        assert_eq!(foreign_on(&linux, &on("ext4")), None);
        for damaged in ["{}", r#"{"content": null}"#, r#"{"content": {"type": 7}}"#] {
            assert_eq!(foreign_on(&freebsd, &json(damaged)), None, "{damaged}");
        }
    }

    #[test]
    fn the_last_mount_at_a_place_is_the_one_seen() {
        let mounts = [
            mount("a", "/x", "ufs", ""),
            mount("b", "/x", "ufs", ""),
            mount("c", "/x/y", "ufs", ""),
        ];
        let seen = |at| top(&mounts, at).and_then(|m| m.get_str("source"));
        assert_eq!(
            [seen("/x"), seen("/x/y"), seen("/")],
            [Some("b"), Some("c"), None]
        );
    }

    /// The `unmounted` of STORAGE, each "DEV: IS (fstab's line...)" with its marks.
    fn left(storage: &Value) -> Vec<String> {
        let all = unmounted(storage).into_iter();
        all.map(|u| {
            let marks = [
                (u.shut, " shut"),
                (u.foreign, " foreign"),
                (u.fuse, " fuse"),
                (u.covered, " covered"),
            ];
            let marks = marks
                .into_iter()
                .filter_map(|(is, mark)| is.then_some(mark));
            let marks: String = marks.collect();
            format!("{}: {}{}{marks}", u.dev, u.is, u.line_said())
        })
        .collect()
    }

    /// The storage of a dump of disk ada0 with PARTITIONS, and of MOUNTS, FSTAB.
    fn storage(partitions: &str, mounts: &[Value], fstab: &[Value]) -> Value {
        let disks =
            format!(r#"[{{"name": "ada0", "content": null, "partitions": [{partitions}]}}]"#);
        let v = with(json("{}"), "disks", json(&disks));
        let v = with(v, "mounts", mounts.to_vec());
        with(v, "fstab", fstab.to_vec())
    }

    /// Bsd-night U, h06, h07: what nothing had mounted is in no backup, and
    /// neither dump nor load said so.
    #[test]
    fn what_nothing_had_mounted() {
        let partitions = r#"
            {"name": "ada0p1", "type": "c12a7328-f81f-11d2-ba4b-00a0c93ec93b", "content": {"type": "vfat"}},
            {"name": "ada0p2", "type": "x", "content": {"type": "ufs", "label": null}},
            {"name": "ada0p3", "type": "x", "content": {"type": "ufs", "label": "old"}},
            {"name": "ada0p4", "type": "x", "content": {"type": "ufs", "label": ""}},
            {"name": "ada0p5", "type": "x", "content": {"type": "ntfs"}},
            {"name": "ada0p6", "type": "x", "content": {"type": "geli", "label": "x"}, "geli": {"attached": false, "content": {"type": "ufs"}}},
            {"name": "ada0p7", "type": "x", "content": {"type": "geli"}, "geli": {"attached": true, "content": {"type": "ufs"}}},
            {"name": "ada0p8", "type": "x", "content": {"type": "geli"}, "geli": {"attached": true, "content": null}},
            {"name": "ada0p9", "type": "x", "content": {"type": "swap"}},
            {"name": "ada0p10", "type": "x", "content": {"type": "vfat", "label": "DOS"}},
            {"name": "ada0p11", "type": "x", "content": {"type": "geli"}},
            {"name": "ada0p12", "type": "x", "content": {"type": "ufs"}, "geli": {"attached": false}}"#;
        let fstab = [
            with(
                line("/dev/ada0p4", "/usb", "ufs", "rw,noauto"),
                "resolves_to",
                "ada0p4",
            ),
            // (The first of its lines.)
            line_of("ada0p4", "/usb2", "ufs", "rw"),
            line_of("ada0p3", "/old", "ufs", "rw,noautomatic"),
            // (The first, though it is damaged.)
            with(
                line_of("ada0p10", "/dos", "msdosfs", "rw"),
                "file",
                Value::Null,
            ),
            line_of("ada0p10", "/dos", "msdosfs", "rw"),
        ];
        let root = mount_of("ada0p2", "/", "ufs", "rw");
        let v = storage(partitions, std::slice::from_ref(&root), &fstab);
        let want = [
            "ada0p3: ufs \"old\" (fstab's line for /old)",
            "ada0p4: ufs (fstab's line for /usb, noauto)",
            "ada0p5: ntfs foreign",
            "ada0p6: GELI provider shut",
            "ada0p7: ufs",
            "ada0p10: vfat \"DOS\"",
            "ada0p12: ufs",
        ];
        assert_eq!(left(&v), want);
        // Where the dump doesn't know the mounts: what was shut, it knows.
        for mounts in [&[][..], &[mount_of("ada0p2", "/mnt", "ufs", "rw")]] {
            assert_eq!(
                left(&storage(partitions, mounts, &[])),
                ["ada0p6: GELI provider shut"]
            );
        }
        // Hidden by a mount on the directory above its own; and one that is
        // seen in another place.
        let hid = [
            root,
            mount_of("ada0p3", "/a/b", "ufs", "rw"),
            mount_of("ada0p4", "/a/c", "ufs", "rw"),
            mount_of("ada0p4", "/c", "ufs", "rw"),
            mount_of("ada0p10", "/a", "msdosfs", "rw"),
        ];
        let want = [
            "ada0p3: ufs \"old\" covered",
            "ada0p5: ntfs foreign",
            "ada0p6: GELI provider shut",
            "ada0p7: ufs",
            "ada0p12: ufs",
        ];
        assert_eq!(left(&storage(partitions, &hid, &[])), want);
    }

    /// A whole disk's own content; and an ESP by each of its types.
    #[test]
    fn what_nothing_had_mounted_on_a_whole_disk() {
        let root = r#""mounts": [{"target": "/", "device": "ada0p2"}]"#;
        let disk = |content: &str, partitions: &str| {
            let disk = format!(
                r#"{{"name": "da0", "content": {{{content}}}, "partitions": [{partitions}]}}"#
            );
            left(&json(&format!(r#"{{"disks": [{disk}], {root}}}"#)))
        };
        let part = r#"{"name": "da0s1", "content": null}"#;
        assert_eq!(
            disk(r#""type": "vfat", "label": "STICK""#, ""),
            ["da0: vfat \"STICK\""]
        );
        assert_eq!(disk(r#""type": "ext4""#, ""), ["da0: ext4 foreign"]);
        // (Of another system's under a table: a leftover.)
        assert_eq!(disk(r#""type": "ext4""#, part), [""; 0]);
        assert_eq!(disk(r#""type": "ufs""#, part), ["da0: ufs"]);
        for (ty, esp) in [("0xef", true), ("ef", true), ("0x0c", false)] {
            let part =
                format!(r#"{{"name": "da0s1", "type": "{ty}", "content": {{"type": "vfat"}}}}"#);
            assert_eq!(disk("", &part).is_empty(), esp, "{ty}");
        }
        // Without a name, a content or its type there is nothing to say; and what else
        // a damaged dump, or an older one, may have.
        for (part, said) in [
            (r#"{"content": {"type": "ufs"}}"#, None),
            (r#"{"name": "da0s1"}"#, None),
            (r#"{"name": "da0s1", "content": {"type": null}}"#, None),
            (r#"{"name": 1, "content": {"type": "ufs"}}"#, None),
            (
                r#"{"name": "da0s1", "content": {"type": "ufs", "label": 7}, "partitions": 1}"#,
                Some("da0s1: ufs"),
            ),
            // (Only `attached: false` is shut.)
            (
                r#"{"name": "da0s1", "content": {"type": "geli"}, "geli": {}}"#,
                None,
            ),
            (
                r#"{"name": "da0s1", "content": {"type": "geli"}, "geli": {"attached": "false", "content": {"type": "ufs"}}}"#,
                Some("da0s1: ufs"),
            ),
        ] {
            assert_eq!(disk("", part), Vec::from_iter(said), "{part}");
        }
        // (A disk without a name.)
        let part = r#"{"name": "da0s1", "content": {"type": "ufs"}}"#;
        let v = format!(r#"{{"disks": [{{"partitions": [{part}]}}], {root}}}"#);
        assert_eq!(left(&json(&v)), ["da0s1: ufs"]);
        assert!(unmounted(&json("{}")).is_empty() && unmounted(&Value::Null).is_empty());
    }

    /// Something mounted by FUSE may be what another system has, if that holds
    /// files itself; `FreeBSD`'s own it mounts by itself.
    #[test]
    fn what_fuse_may_have_mounted() {
        let partitions = r#"
            {"name": "ada0p2", "content": {"type": "ufs"}},
            {"name": "ada0p3", "content": {"type": "ntfs"}},
            {"name": "ada0p4", "content": {"type": "crypto_LUKS"}},
            {"name": "ada0p5", "content": {"type": "LVM2_member"}},
            {"name": "ada0p6", "content": {"type": "linux_raid_member"}}"#;
        let containers = [
            "ada0p4: crypto_LUKS foreign",
            "ada0p5: LVM2_member foreign",
            "ada0p6: linux_raid_member foreign",
        ];
        for (source, fuse) in [
            ("/dev/fuse", true),
            ("fusefs", true),
            ("/dev/fuse0", false),
            ("tmpfs", false),
        ] {
            let mounts = [
                mount("/dev/ada1p1", "/", "ufs", "rw"),
                mount(source, "/mnt", "fusefs", "rw"),
            ];
            let ntfs = if fuse {
                "ada0p3: ntfs foreign fuse"
            } else {
                "ada0p3: ntfs foreign"
            };
            let want: Vec<&str> = ["ada0p2: ufs", ntfs]
                .into_iter()
                .chain(containers)
                .collect();
            assert_eq!(left(&storage(partitions, &mounts, &[])), want, "{source}");
        }
    }

    /// The review: the UFS that dump sees on a gmirror's disks is the mirror's,
    /// which is mounted.
    #[test]
    fn a_mirrors_disks_hold_no_unmounted_ufs() {
        let parts = r#"{"name": "ada0p3", "content": {"type": "ufs"}}"#;
        let on = |source: Option<&str>, stands_on: &str| {
            let root = with(mount("", "/", "ufs", "rw"), "source", source);
            let root = with(root, "stands_on", json(stands_on));
            left(&storage(parts, &[root], &[])).is_empty()
        };
        let whole = r#"["ada1", "ada0"]"#;
        for (source, stands_on, its) in [
            (Some("/dev/mirror/root"), "[]", false),
            (None, "null", false),
            (
                Some("/dev/mirror/root"),
                r#"["ada1p3", "ada1", "ada0p3", "ada0"]"#,
                true,
            ),
            // One of whole disks, with the GPT in it: its partition's.
            (Some("/dev/mirror/gm0p3"), whole, true),
            (Some("/dev/mirror/gm0p2"), whole, false),
            (Some("/dev/mirror/gm0p30"), whole, false),
            (Some("/dev/mirror/gm0p3"), r#"["ada1", "ada2"]"#, false),
            // (A label doesn't say which one it is.)
            (Some("/dev/ufs/root"), whole, true),
            (None, whole, true),
            // Another partition's mirror stands on that disk too.
            (Some("/dev/ufs/root"), r#"["ada0p2", "ada0"]"#, false),
            (Some("/dev/ufs/root"), r#"["ada0s2", "ada0"]"#, false),
            // (ada01 is no partition of ada0.)
            (Some("/dev/ufs/root"), r#"["ada01", "ada0"]"#, true),
            (Some("/dev/ufs/root"), r#"["ada1", 5]"#, false),
        ] {
            assert_eq!(on(source, stands_on), its, "{source:?} {stands_on}");
        }
    }

    /// The dump of a FreeBSD with one partition, da0p1, of TYPE, on which it
    /// recognised nothing; MORE of the partition, REST of the storage.
    fn unknown_dump(ty: &str, more: &str, rest: &str) -> Value {
        json(&format!(
            r#"{{"os": {{"family": "freebsd"}}, "storage": {{"disks": [{{"name": "da0", "partitions": [
                {{"name": "da0p1", "type": "{ty}", "content": null{more}}}]}}]{rest}}}}}"#
        ))
    }

    /// Leftovers in a partition whose type holds no files aren't an only copy,
    /// neither for `dump` nor for `load`: each GPT and MBR type of them.
    #[test]
    fn types_that_hold_no_files_are_never_unknown() {
        let junk = crate::bytes::MemSource(vec![0x5a; 8192]);
        let plan =
            |ty: &str| unknown(&unknown_dump(ty, r#", "unrecognised": {"type": null}"#, "")).len();
        for ty in [
            // MidnightBSD's data; ZFS on Solaris (/usr); an MBR's NTFS.
            "85d5e45a-237c-11e1-b4b3-e89a8f7fc3a7",
            "6a898cc3-1dd2-11b2-99a6-080020736631",
            "0x07",
        ] {
            assert!(unrecognised(ty, &junk).is_some() && plan(ty) == 1, "{ty}");
        }
        for ty in [
            // BIOS boot, PReP (GPT, MBR), Microsoft's reserved, ZFS's reserved.
            "21686148-6449-6e6f-744e-656564454649",
            "9e1a2d38-c612-4316-aa26-8b49521e5a8b",
            "0x41",
            "e3c9e316-0b5c-4db8-817d-f92df00215ae",
            "6a945a3b-1dd2-11b2-99a6-080020736631",
            // Swap: Linux (GPT, MBR), FreeBSD, MidnightBSD, NetBSD, Solaris.
            "0657fd6d-a4ab-43c4-84e5-0933c84b4f4f",
            "0x82",
            "516e7cb5-6ecf-11d6-8ff8-00022d09712b",
            "85d5e45b-237c-11e1-b4b3-e89a8f7fc3a7",
            "49f48d32-b10e-11dc-b99b-0019d1879648",
            "6a87c46f-1dd2-11b2-99a6-080020736631",
            // An MBR's extended ones; FreeBSD's and MidnightBSD's boot.
            "0x05",
            "0x0f",
            "0x85",
            "83bd6b9d-7f41-11dc-be0b-001560b84f0f",
            "85d5e45e-237c-11e1-b4b3-e89a8f7fc3a7",
        ] {
            let upper = ty.to_uppercase().replace("0X", "0x");
            for ty in [ty, &upper] {
                assert!(unrecognised(ty, &junk).is_none() && plan(ty) == 0, "{ty}");
            }
        }
    }

    #[test]
    fn what_the_first_bytes_of_a_partition_say() {
        let of = |at: usize, magic: &[u8], size: usize| {
            let mut bytes = vec![0; size];
            bytes[at..at + magic.len()].copy_from_slice(magic);
            unrecognised("0x07", &crate::bytes::MemSource(bytes)).map(|u| u.compact())
        };
        for (at, magic, is) in [
            (3, &b"-FVE-FS-"[..], "\"BitLocker\""),
            (3, b"ReFS\0", "\"ReFS\""),
            (32, b"NXSB", "\"APFS\""),
            (1024, b"H+\0\x04", "\"HFS+\""),
            (1024, b"HX\0\x05", "\"HFS+\""),
            // HFS+'s name without its version; a name in another place, or not whole.
            (1024, b"H+\0\x05", "null"),
            (0, b"NXSB", "null"),
            (3, b"-FVE-FS", "null"),
            (3, b"ReFSx", "null"),
        ] {
            let want = format!(r#"{{"type":{is}}}"#);
            assert_eq!(of(at, magic, 8192), Some(want), "{at} {magic:?}");
        }
        // One that ends before the last of them.
        assert_eq!(of(32, b"NXSB", 36).as_deref(), Some(r#"{"type":"APFS"}"#));
        assert_eq!(of(3, b"-FVE", 7).as_deref(), Some(r#"{"type":null}"#));
        // Blank: nothing is there.
        for blank in [&[][..], &[0; 8192], &[0xff; 8192]] {
            assert_eq!(of(0, blank, blank.len()), None);
        }
    }

    #[test]
    fn a_partition_with_something_unknown_on_it() {
        let ty = "0x07";
        let of = |more: &str, rest: &str| -> Vec<(String, bool)> {
            let all = unknown(&unknown_dump(ty, more, rest)).into_iter();
            all.map(|(_, is, seen)| (is, seen)).collect()
        };
        let unsaid = "something that bko-holt doesn't recognise";
        for (more, is, seen) in [
            // An older dump doesn't say whether it saw something.
            ("", unsaid, false),
            (r#", "unrecognised": null"#, unsaid, false),
            (r#", "unrecognised": {"type": null}"#, unsaid, true),
            (r#", "unrecognised": {"type": "APFS"}"#, "APFS", true),
            (r#", "geli": null, "boot_code": null"#, unsaid, false),
        ] {
            assert_eq!(of(more, ""), [(is.to_string(), seen)], "{more}");
        }
        // What the dump has of it under another key.
        for key in [
            "boot_code",
            "esp_image",
            "raw_partition",
            "geli",
            "label_partitions",
        ] {
            assert_eq!(of(&format!(r#", "{key}": {{}}"#), ""), [], "{key}");
        }
        // What uses it.
        for rest in [
            r#""mounts": [{"device": "da0p1"}]"#,
            r#""mounts": [{"device": null, "stands_on": ["da0p2", "da0p1"]}]"#,
            r#""fstab": [{"resolves_to": "da0p1"}]"#,
            r#""fstab": [{"device": "da0p1"}]"#,
            r#""swaps": [{"device": "da0p1"}]"#,
            r#""swaps": [{"resolves_to": "da0p1"}]"#,
        ] {
            assert_eq!(of("", &format!(", {rest}")), [], "{rest}");
            let others = rest.replace("da0p1", "da0p12");
            assert_eq!(of("", &format!(", {others}")).len(), 1, "{others}");
        }
        // It has a content, or none that the dump looked for; no name; and
        // another family's dump.
        let v = unknown_dump(ty, "", "").compact();
        for (from, to) in [
            (r#""content":null"#, r#""content":{"type":"ufs"}"#),
            (r#""content":null"#, r#""x":null"#),
            (r#""name":"da0p1""#, r#""name":null"#),
            ("freebsd", "netbsd"),
        ] {
            let other = v.replace(from, to);
            assert_ne!(other, v, "{from}");
            assert!(unknown(&json(&other)).is_empty(), "{other}");
        }
    }

    const FUSE_MOUNT: &str = r#", "mounts": [{"source": "/dev/fuse", "target": "/mnt"}]"#;

    /// Every field of X, with what it is and the mark that goes with it.
    fn whole((x, is, mark): &(Unbacked, String, bool)) -> String {
        let Unbacked {
            dev,
            mount,
            lack,
            why,
            copy,
            then,
            way,
            accepted,
        } = x;
        format!("{dev}|{mount}|{lack:?}|{why}|{copy}|{then}|{way:?}|{accepted}|{is}|{mark}")
    }

    /// `whole`'s middle for what load leaves empty.
    const LEFT: &str =
        "its only copy|erase it and leave its place EMPTY|None|with its place left empty";

    #[test]
    fn what_only_copy_is_told_of_the_unknown() {
        let mounted = "nothing had it mounted when the dump was made, so no backup of files has what is on it";
        for (rest, lack, why) in [("", "Unmounted", mounted), (FUSE_MOUNT, "Fuse", FUSE)] {
            let more = r#", "unrecognised": {"type": "APFS"}"#;
            let all = unknown(&unknown_dump("0x07", more, rest));
            let want = format!("da0p1||{lack}|{why}|{LEFT}|APFS|true");
            assert_eq!(all.iter().map(whole).collect::<Vec<_>>(), [want]);
        }
    }

    #[test]
    fn what_only_copy_is_told_of_the_unmounted() {
        let partitions = r#"
            {"name": "ada0p2", "content": {"type": "ufs"}},
            {"name": "ada0p3", "content": {"type": "ufs", "label": "old"}},
            {"name": "ada0p4", "content": {"type": "geli"}, "geli": {"attached": false}},
            {"name": "ada0p5", "content": {"type": "ntfs"}},
            {"name": "ada0p6", "content": {"type": "vfat"}},
            {"name": "ada0p7", "content": {"type": "ext4"}}"#;
        let mut mounts = vec![
            mount_of("ada0p2", "/", "ufs", "rw"),
            mount_of("ada0p6", "/dos", "msdosfs", "rw"),
            mount_of("ada0p7", "/dos/linux", "ext2fs", "rw"),
            mount("/dev/ada9p1", "/dos", "ufs", "rw"),
        ];
        let fstab = [
            line_of("ada0p3", "/old", "ufs", "rw,noauto"),
            line_of("ada0p5", "/win", "ntfs", "rw"),
        ];
        let all = |mounts: &[Value], family: &str| -> Vec<String> {
            let v = json(&format!(r#"{{"os": {{"family": "{family}"}}}}"#));
            let v = with(v, "storage", storage(partitions, mounts, &fstab));
            lost(&v).iter().map(whole).collect()
        };
        let anew = "its only copy|erase it and make it anew, EMPTY";
        let none = "so no backup of files has what is on it";
        let mut want = [
            format!(
                r#"ada0p3|/old|Unmounted|it was mounted nowhere when the dump was made (fstab's line for /old, noauto), {none}|{anew}|Some("mount it")|with it made anew empty|ufs "old"|false"#
            ),
            format!(
                r#"ada0p4||Unmounted|it wasn't attached when the dump was made, {none}|{anew}|Some("attach and mount it")|with it made anew empty|GELI provider|false"#
            ),
            format!(
                "ada0p5|/win|Unmounted|it is another system's (fstab's line for /win), {none}|{LEFT}|ntfs|true"
            ),
            format!(
                r#"ada0p6||Hidden|another mount covered it when the dump was made, {none}|{anew}|Some("unmount what covers it")|with it made anew empty|vfat|false"#
            ),
            format!("ada0p7||Hidden|it is another system's, {none}|{LEFT}|ext4|true"),
        ];
        assert_eq!(all(&mounts, "freebsd"), want);
        assert!(all(&mounts, "netbsd").is_empty());
        assert!(lost(&json(r#"{"os": {"family": "freebsd"}}"#)).is_empty());
        // With something mounted by FUSE, that goes before the rest.
        mounts.push(mount("/dev/fuse", "/mnt", "fusefs", "rw"));
        want[2] = format!("ada0p5|/win|Fuse|{FUSE} (fstab's line for /win)|{LEFT}|ntfs|true");
        want[4] = format!("ada0p7||Fuse|{FUSE}|{LEFT}|ext4|true");
        assert_eq!(all(&mounts, "freebsd"), want);
    }

    // ---- What dump warns of ----

    /// The end of the warnings of what load leaves empty.
    const LEFT_EMPTY: &str =
        ", and bko-holt load leaves it empty. If it holds data, back it up from its own system too";

    #[test]
    fn dump_warns_of_the_unknown_that_it_saw() {
        let warned = |more: &str, rest: &str| {
            let (sys, _) = system(None);
            warn_unknown(&sys, &unknown_dump("0x07", more, rest));
            sys.warnings()
        };
        let apfs = r#", "unrecognised": {"type": "APFS"}"#;
        let want = format!(
            "da0p1: it holds APFS: a backup made here doesn't have what is on it{LEFT_EMPTY}"
        );
        assert_eq!(warned(apfs, ""), [want]);
        let want = format!(
            "da0p1: it holds APFS, and something was mounted by FUSE when the dump was made, and the dump can't say from which device: this may be the only copy of what is on it{LEFT_EMPTY}"
        );
        assert_eq!(warned(apfs, FUSE_MOUNT), [want]);
        assert_eq!(warned("", ""), [""; 0]);
    }

    #[test]
    fn dump_warns_of_the_unmounted() {
        let partitions = r#"
            {"name": "ada0p2", "content": {"type": "ufs"}},
            {"name": "ada0p3", "content": {"type": "ufs", "label": "old"}},
            {"name": "ada0p4", "content": {"type": "geli"}, "geli": {"attached": false}},
            {"name": "ada0p5", "content": {"type": "ntfs"}},
            {"name": "ada0p6", "content": {"type": "vfat"}}"#;
        // (Of ada0p6 `warn_covered` warns.)
        let mut mounts = vec![
            mount_of("ada0p2", "/", "ufs", "rw"),
            mount_of("ada0p6", "/dos", "msdosfs", "rw"),
            mount("/dev/ada9p1", "/dos", "ufs", "rw"),
        ];
        let fstab = [line_of("ada0p3", "/old", "ufs", "rw,noauto")];
        let warned = |mounts: &[Value]| {
            let (sys, _) = system(None);
            warn_unmounted(&sys, &storage(partitions, mounts, &fstab));
            sys.warnings()
        };
        let ours = [
            "ada0p3: its ufs \"old\" isn't mounted (fstab's line for /old, noauto): a backup doesn't have what is on it, and bko-holt load makes it anew, empty. If it holds data, mount it, then dump and back up again (or back it up another way)",
            "ada0p4: its GELI provider isn't attached: a backup doesn't have what is on it, and bko-holt load makes it anew, empty. If it holds data, attach and mount it, then dump and back up again (or back it up another way)",
        ];
        let theirs = format!(
            "ada0p5: its ntfs is another system's: a backup made here doesn't have what is on it{LEFT_EMPTY}"
        );
        assert_eq!(warned(&mounts), [ours[0], ours[1], &theirs]);
        mounts.push(mount("/dev/fuse", "/mnt", "fusefs", "rw"));
        let theirs = format!(
            "ada0p5: its ntfs is another system's, and {FUSE}: this may be the only copy of what is on it{LEFT_EMPTY}"
        );
        assert_eq!(warned(&mounts), [ours[0], ours[1], &theirs]);
    }

    #[test]
    fn an_option_is_a_whole_word_of_the_list() {
        for (options, has) in [
            (r#""noauto""#, true),
            (r#""rw,noauto,ro""#, true),
            (r#""rw,noautomatic""#, false),
            (r#""rw, noauto""#, false),
            (r#""""#, false),
            ("null", false),
        ] {
            let e = json(&format!(r#"{{"options": {options}}}"#));
            assert_eq!(has_option(&e, "noauto"), has, "{options}");
        }
        assert!(!has_option(&json("{}"), "noauto"));
    }

    /// The review: a failok line stops no start.
    #[test]
    fn what_a_start_mounts_and_stops_at() {
        let fstab = [
            line("/dev/mirror/a", "/a", "ufs", "rw,failok"),
            line("/dev/b", "/b", "ufs", "rw"),
            line("/dev/c", "/c", "ufs", "noauto"),
            // (The first that isn't noauto.)
            line("/dev/d", "/d", "ufs", "noauto"),
            line("/dev/d", "/d", "ufs", "failok"),
            line("/dev/d", "/d", "ufs", "rw"),
        ];
        for (file, stops) in [
            ("/a", Some(false)),
            ("/b", Some(true)),
            ("/c", None),
            ("/d", Some(false)),
            ("/e", None),
        ] {
            assert_eq!(at_start(&fstab, file), stops, "{file}");
        }
    }

    #[test]
    fn dump_warns_of_the_unplaced() {
        let at = |file: &str, spec: &str| Unplaced {
            file: file.into(),
            spec: spec.into(),
            what: "a gmirror(8) volume".into(),
            under: vec![],
        };
        let all = [
            at("/", "/dev/mirror/root"),
            at("/usr", "/dev/mirror/usr"),
            at("/old", "/dev/mirror/old"),
            at("/usb", "/dev/mirror/usb"),
        ];
        let fstab = vec![
            line("/dev/mirror/usr", "/usr", "ufs", "rw,failok"),
            line("/dev/mirror/usb", "/usb", "ufs", "rw,noauto"),
        ];
        let (sys, _) = system(None);
        warn_unplaced(&sys, &all, &Value::Arr(fstab));
        let root = "/ is mounted from /dev/mirror/root, a gmirror(8) volume: bko-holt load can't make that again and refuses this layout, so this backup can't bring the system back onto new disks (its files can be restored by hand)";
        let usr = "/usr is mounted from /dev/mirror/usr, a gmirror(8) volume: bko-holt load can't make that again and refuses this layout unless given --accept-empty mirror/usr, which restores the files of /usr into the file system above it";
        let by_hand = |x: &str| {
            format!(
                "/{x} is mounted from /dev/mirror/{x}, a gmirror(8) volume: bko-holt load doesn't make that again; what the backup has of /{x} goes into the file system above it"
            )
        };
        assert_eq!(
            sys.warnings(),
            [root, usr, &by_hand("old"), &by_hand("usb")]
        );
        let refused = sys.restore_refused().unwrap();
        let refused: Vec<_> = refused
            .iter()
            .map(|r| (r.get_str("text"), r.get_str("accept")))
            .collect();
        assert_eq!(
            refused,
            [(Some(root), None), (Some(usr), Some("--accept-empty"))]
        );
        // A dump with no fstab: nothing mounts /usr at the start.
        let (sys, _) = system(None);
        warn_unplaced(&sys, &all[1..2], &Value::Null);
        assert!(sys.restore_refused().is_none());
        assert_eq!(sys.warnings(), [by_hand("usr")]);
    }

    // ---- The plan ----

    /// The keys of a partition (`dump`'s PART) with a UFS, which load makes again.
    const UFS: &str =
        r#"{"content": {"type": "ufs", "label": "old"}, "newfs": "newfs -O 2 -U DEVICE"}"#;
    /// With a FAT, made again too.
    const FAT: &str = r#"{"content": {"type": "vfat", "label": "DOS", "fat_bits": 16}}"#;
    /// With a GELI provider that wasn't attached.
    const SHUT: &str = r#"{"content": {"type": "geli", "version": "7", "flags_raw": "0x0", "ealgo_id": 22, "keylen": 256, "aalgo_id": 0, "provsize": 4152320, "sectorsize": 512, "keys": [0], "iterations": 1000},
        "geli": {"provider": "vtbd1p1.eli", "attached": false, "keyed_by": "passphrase", "content": null}}"#;
    /// SHUT, attached, with a UFS in it.
    fn open_geli() -> String {
        SHUT.replace(r#""attached": false"#, r#""attached": true"#)
            .replace(
                r#""content": null"#,
                r#""newfs": "newfs -O 2 -U DEVICE", "content": {"type": "ufs"}"#,
            )
    }
    /// With another system's file system.
    const EXT4: &str = r#"{"content": {"type": "ext4", "label": "theirs"}}"#;
    /// With what the dump didn't recognise, but for its name.
    const APFS: &str = r#"{"content": null, "unrecognised": {"type": "APFS"}}"#;

    /// The dump of a FreeBSD with / on vtbd0p2 (vtbd0p1 is an ESP), vtbd1p1 with the
    /// keys PART, and MOUNTS and lines of FSTAB after those of /.
    fn dump(part: &str, mounts: &[Value], fstab: &[Value]) -> Value {
        let (mut v, _, _) = beside("ufs");
        let p = v
            .at_mut(&["storage", "disks", "1", "partitions", "0"])
            .unwrap();
        for (key, x) in json(part).as_object().unwrap() {
            p.put(key, x.clone());
        }
        for (list, more) in [("mounts", mounts), ("fstab", fstab)] {
            let all = v.at_mut(&["storage", list]).and_then(Value::as_array_mut);
            all.unwrap().extend_from_slice(more);
        }
        v
    }

    /// Adds partition NUMBER, NAME, to the second disk of V, a copy of its first.
    fn one_more<'a>(v: &'a mut Value, name: &str, number: u64) -> &'a mut Value {
        let all = v.at_mut(&["storage", "disks", "1", "partitions"]);
        let all = all.and_then(Value::as_array_mut).unwrap();
        all.push(with(with(all[0].clone(), "name", name), "number", number));
        all.last_mut().unwrap()
    }

    fn plan(part: &str, mounts: &[Value], fstab: &[Value]) -> (Built, Vec<String>) {
        plan_of(&dump(part, mounts, fstab), &[])
    }

    /// Those of TEXTS that have WORD.
    fn having<'a>(texts: &'a [String], word: &str) -> Vec<&'a str> {
        let all = texts.iter().map(String::as_str);
        all.filter(|t| t.contains(word)).collect()
    }

    /// The `not_restored` notes of B's as JSON's, but their texts.
    fn codes(b: &Built) -> Vec<String> {
        let all = b
            .note_codes
            .iter()
            .filter(|n| n.code == NoteCode::NotRestored);
        all.map(|n| {
            let keys = ["device", "what", "mount"];
            let all = keys.map(|k| n.str_field(k).unwrap_or("-").to_string());
            all.join(" ")
        })
        .collect()
    }

    /// Each mount on a device that load can't make: a problem, or a note.
    #[test]
    fn the_plan_of_the_unplaced() {
        let problem = |b: &Built| -> Vec<(String, String)> {
            let all = b
                .codes
                .iter()
                .filter(|p| p.code == ProblemCode::FsUnrecognised);
            all.map(|p| {
                let keys = ["dev", "mount", "type", "by"];
                let keys = keys.map(|k| p.str_field(k).unwrap_or("-"));
                assert!(b.problems.contains(&p.text), "{}", p.text);
                (p.text.clone(), keys.join(" "))
            })
            .collect()
        };
        let was = "/data was mounted from /dev/mirror/data, a gmirror(8) volume";
        let accept = ["--accept-empty", "mirror/data"];
        for (options, then, otherwise) in [
            (
                "rw",
                "stop at that line of its fstab",
                "stops in single-user mode otherwise",
            ),
            (
                "rw,failok",
                "start without that mount (failok)",
                "starts without it otherwise (failok)",
            ),
        ] {
            let fstab = [line("/dev/mirror/data", "/data", "ufs", options)];
            let v = dump(UFS, &[mirror_at("/data")], &fstab);
            let (b, _) = plan_of(&v, &[]);
            let text = format!(
                "{was}, which load can't make again; its files would go into the filesystem above, and the restored system would {then}. Move those files to a filesystem on a partition of a GPT or an MBR, then dump and back up again, or give --accept-empty mirror/data to restore without that mount"
            );
            assert_eq!(
                problem(&b),
                [(text, "mirror/data /data ufs fstab".to_string())]
            );
            let (b, _) = plan_of(&v, &accept);
            assert_eq!(problem(&b), []);
            let text = format!(
                "--accept-empty: /dev/mirror/data isn't made again: what the backup has under /data is restored into the filesystem above; the restored fstab still names it, so make it (or take the line out) before booting the restored system, which {otherwise}"
            );
            assert_eq!(having(&b.notes, "/dev/mirror/data"), [text]);
            assert!(b.problems.is_empty(), "{:?}", b.problems);
            // (Another's name, of which this one's begins.)
            let (b, _) = plan_of(&v, &["--accept-empty", "mirror/dat"]);
            assert_eq!(problem(&b).len(), 1);
        }
        // Not mounted at each start: noauto, or no line.  (The flag isn't needed, nor
        // wrong.)
        let by_hand = format!(
            "WARNING: {was}: load doesn't make that again, and what the backup has of /data goes into the file system above it"
        );
        for fstab in [
            vec![],
            vec![line("/dev/mirror/data", "/data", "ufs", "rw,noauto")],
        ] {
            let v = dump(UFS, &[mirror_at("/data")], &fstab);
            for more in [&[][..], &accept] {
                let (b, _) = plan_of(&v, more);
                assert!(b.problems.is_empty(), "{:?}", b.problems);
                assert_eq!(having(&b.notes, "/dev/mirror/data, "), [by_hand.as_str()]);
            }
        }
        // No flag allows it of /, which fstab needn't list.
        let mut v = dump(UFS, &[], &[]);
        let root = with(mirror_at("/"), "fstype", Value::Null);
        v.get_mut("storage").unwrap().put("mounts", vec![root]);
        let text = "/ was mounted from /dev/mirror/data, a gmirror(8) volume, which load can't make again; / can't be left out, so no flag allows this";
        let mut unlisted = v.clone();
        unlisted
            .get_mut("storage")
            .unwrap()
            .put("fstab", Vec::<Value>::new());
        for (v, more) in [(&v, &[][..]), (&v, &accept), (&unlisted, &[])] {
            let want = (text.to_string(), "mirror/data /  mounted".to_string());
            assert_eq!(problem(&plan_of(v, more).0), [want]);
        }
    }

    /// Bsd-night U: a UFS mounted by hand came back empty, its files in the
    /// root's /data, and nothing said so.
    #[test]
    fn a_mount_by_hand_is_mounted_for_the_restore() {
        let note = |kind: &str, so: &str| {
            format!(
                "the {kind} on vtbd1p1 was mounted at /data when the dump was made, though fstab has no line for it: mounted there for the restore, {so}; the restored fstab doesn't list it, as the source's didn't"
            )
        };
        let back = "so that its files go back on it";
        for (part, kind, options, given) in [
            (UFS, "ufs", "rw", "rw"),
            // (ACLs that only its mount turned on; nothing else of its options.)
            (UFS, "ufs", "ro,acls,noatime,nfsv4acls", "rw,acls,nfsv4acls"),
            (FAT, "msdosfs", "rw", "rw"),
        ] {
            let (b, lines) = plan(part, &[mount_of("vtbd1p1", "/data", kind, options)], &[]);
            assert!(b.problems.is_empty(), "{:?}", b.problems);
            assert_eq!(
                having(&b.notes, "though fstab has no line"),
                [note(kind, back)],
                "{kind} {options}"
            );
            let cmd = format!(
                "Mount: mount -t {kind} -o {given} /dev/vtbd5p1 /mnt/bko-target/data  # vtbd1p1: mounted by no fstab line"
            );
            assert_eq!(
                having(&lines, "/dev/vtbd5p1 /mnt"),
                [cmd],
                "{kind} {options}"
            );
        }
        // A nullfs hid it, so that the backup has the other mount's files.
        let mounts = [
            mount_of("vtbd1p1", "/data/x", "ufs", "rw"),
            mount("/usr/home", "/data", "nullfs", "rw"),
        ];
        let (b, lines) = plan(UFS, &mounts, &[]);
        let so = "and what the backup has there, another mount's files, goes onto it";
        let want = note("ufs", so).replace("at /data", "at /data/x");
        assert_eq!(having(&b.notes, "though fstab has no line"), [want]);
        assert_eq!(
            having(&lines, "/dev/vtbd5p1 /mnt/bko-target/data/x").len(),
            1
        );
    }

    /// Bsd-night U, f03: loader.conf's vfs.root.mountfrom names the root, and
    /// fstab has no line for it: load refused the layout.
    #[test]
    fn a_root_that_fstab_does_not_list() {
        let mut v = dump(UFS, &[], &[]);
        v.get_mut("storage")
            .unwrap()
            .put("fstab", Vec::<Value>::new());
        let (b, lines) = plan_of(&v, &[]);
        let want = "fstab has no line for /: vtbd0p2, which it was mounted from when the dump was made, is mounted there for the restore; the restored system has to find it as the source did (by vfs.root.mountfrom in its loader.conf, as a rule)";
        assert_eq!(having(&b.notes, "fstab has no line for /"), [want]);
        let want = "Mount: mount -t ufs -o rw /dev/vtbd4p2 /mnt/bko-target  # vtbd0p2: mounted by no fstab line";
        assert_eq!(having(&lines, "mounted by no fstab line"), [want]);
    }

    /// What isn't mounted by `by_hand_mounts`: what a line of fstab mounts, what
    /// load doesn't make, and what another mount hid.
    #[test]
    fn mounts_that_are_not_by_hand() {
        let at_data = || mount_of("vtbd1p1", "/data", "ufs", "rw");
        let by_hand = |part: &str, mounts: &[Value], fstab: &[Value]| {
            let (_, lines) = plan(part, mounts, fstab);
            having(&lines, "mounted by no fstab line").len()
        };
        assert_eq!(by_hand(UFS, &[at_data()], &[]), 1);
        // A line of another place that wasn't mounted doesn't count.
        let off = line_of("vtbd1p1", "/other", "ufs", "rw,noauto");
        assert_eq!(by_hand(UFS, &[at_data()], &[off]), 1);
        let by_label = with(
            line("/dev/ufs/old", "/data", "ufs", "rw"),
            "resolves_to",
            "vtbd1p1",
        );
        for (what, listed) in [
            ("its line", line_of("vtbd1p1", "/data", "ufs", "rw")),
            ("its line, by a label", by_label),
            (
                "its line, through a link",
                line_of("vtbd1p1", "/link/data", "ufs", "rw"),
            ),
            (
                "its line, with no place",
                line_of("vtbd1p1", "none", "ufs", "rw"),
            ),
        ] {
            assert_eq!(by_hand(UFS, &[at_data()], &[listed]), 0, "{what}");
        }
        let below = mount_of("vtbd1p1", "/data/x", "ufs", "rw");
        let but = |key: &str, x: Value| vec![with(at_data(), key, x)];
        for (what, part, mounts) in [
            ("not a UFS or FAT", UFS, but("fstype", "ext2fs".into())),
            ("no type", UFS, but("fstype", Value::Null)),
            ("an unsafe place", UFS, but("target", "/a/../b".into())),
            ("no whole path", UFS, but("target", "data".into())),
            ("no place", UFS, but("target", Value::Null)),
            ("no device", UFS, but("device", Value::Null)),
            ("a device of no disk", UFS, but("device", "vtbd9p1".into())),
            ("nothing that load makes", EXT4, vec![at_data()]),
            // (That one's files are in the backup.)
            ("another over it", UFS, vec![at_data(), mirror_at("/data")]),
            ("another above it", UFS, vec![below, mirror_at("/data")]),
        ] {
            assert_eq!(by_hand(part, &mounts, &[]), 0, "{what}");
        }
        // Mounted in two places: in the first of them; and the next one's mount.
        let twice = [
            at_data(),
            mount_of("vtbd1p1", "/data2", "ufs", "rw"),
            mount_of("vtbd1p2", "/data3", "ufs", "rw"),
        ];
        let mut v = dump(UFS, &twice, &[]);
        one_more(&mut v, "vtbd1p2", 2);
        let (_, lines) = plan_of(&v, &[]);
        let lines = having(&lines, "mounted by no fstab line");
        assert!(
            lines.len() == 2 && lines[0].contains("target/data ") && lines[1].contains("/data3 "),
            "{lines:#?}"
        );
        // Another BSD's are its own part's matter.
        let mut v = dump(UFS, &[at_data()], &[]);
        v.get_mut("os").unwrap().put("family", "netbsd");
        let (_, lines) = plan_of(&v, &[]);
        assert_eq!(having(&lines, "mounted by no fstab line"), [""; 0]);
    }

    /// A UFS in a GELI provider: mounted from the provider.
    #[test]
    fn a_mount_by_hand_inside_geli() {
        let m = with(
            mount_of("vtbd1p1", "/data", "ufs", "rw"),
            "source",
            "/dev/vtbd1p1.eli",
        );
        let (b, lines) = plan(&open_geli(), &[with(m, "eli", true)], &[]);
        assert_eq!(
            having(&b.notes, "though fstab has no line").len(),
            1,
            "{:?}",
            b.notes
        );
        let want = "Mount: mount -t ufs -o rw /dev/vtbd5p1.eli /mnt/bko-target/data  # vtbd1p1.eli: mounted by no fstab line";
        assert_eq!(having(&lines, "mounted by no fstab line"), [want]);
    }

    /// msdosfs keeps no owner, mode or times on its root: the restore is told of
    /// the FATs mounted by hand too.
    #[test]
    fn the_roots_of_fats_mounted_by_hand() {
        let roots = |kind: &str, part: &str| {
            let v = dump(part, &[mount_of("vtbd1p1", "/data", kind, "rw")], &[]);
            let (b, _) = plan_of(&v, &["--repo", "/r"]);
            let cmds = b.stage(Stage::Restore).iter();
            let texts: Vec<String> = cmds
                .map(|c| format!("{:?} {:?}", c.argv, c.stdin))
                .collect();
            having(&texts, "restore data: chmod failed").len()
        };
        assert_eq!(roots("msdosfs", FAT), 1);
        assert_eq!(roots("ufs", UFS), 0);
    }

    /// A mount of the same files over one that no line lists: the backup has them,
    /// and nothing mounts it for the restore.
    #[test]
    fn a_mount_by_hand_that_another_showed() {
        let at_data = || mount_of("vtbd1p1", "/data", "ufs", "rw");
        let notes = |mounts: &[Value], fstab: &[Value]| {
            let (b, lines) = plan(UFS, mounts, fstab);
            let by_hand = having(&lines, "mounted by no fstab line").len();
            let notes = having(&b.notes, "with another mount of the same files over it");
            (
                notes.into_iter().map(String::from).collect::<Vec<_>>(),
                by_hand,
            )
        };
        let want = "the ufs on vtbd1p1 was mounted at /data when the dump was made, with another mount of the same files over it, and fstab has no line for it: it isn't mounted for the restore, so it comes back empty, and its files, which the backup has, go into the file system below /data";
        let itself = mount("/data", "/data", "nullfs", "ro");
        let union = mount("/home", "/data", "unionfs", "rw");
        for over in [&itself, &union] {
            let said = notes(&[at_data(), over.clone()], &[]);
            assert_eq!(said, (vec![want.to_string()], 0), "{over:?}");
        }
        // Nothing over it; one that hid it; and it is seen in a second place.
        let hid = mount("/home", "/data", "nullfs", "rw");
        let two = || mount_of("vtbd1p1", "/two", "ufs", "rw");
        for mounts in [
            vec![at_data()],
            vec![at_data(), hid],
            vec![at_data(), itself.clone(), two()],
            vec![two(), at_data(), itself.clone()],
            vec![
                at_data(),
                itself.clone(),
                with(two(), "source", "/dev/ufs/old"),
            ],
        ] {
            assert_eq!(notes(&mounts, &[]).0, [""; 0], "{mounts:?}");
        }
        // A line lists it: by its place or its device, or both.
        let doubled = [at_data(), itself];
        for listed in [
            line_of("vtbd1p1", "/data", "ufs", "rw"),
            line("/dev/ufs/x", "/data", "ufs", "rw"),
            line_of("vtbd1p1", "/link/data", "ufs", "rw"),
            line_of("vtbd1p1", "/", "ufs", "rw"),
            line_of("vtbd1p1", "none", "ufs", "rw"),
            with(line_of("vtbd1p1", "/x", "ufs", "rw"), "file", Value::Null),
        ] {
            let said = notes(&doubled, std::slice::from_ref(&listed)).0;
            assert_eq!(said, [""; 0], "{listed:?}");
        }
    }

    /// The four notes of a line of fstab that isn't mounted for the restore.
    #[test]
    fn lines_that_were_not_mounted() {
        let data = || line_of("vtbd1p1", "/data", "ufs", "rw");
        let said = |mounts: &[Value], e: Value| {
            let (b, lines) = plan(UFS, mounts, &[e]);
            let notes = b.notes.into_iter().filter(|n| n.contains("fstab's /"));
            let mounted = having(&lines, "/dev/vtbd5p1 /mnt/bko-target").len();
            (notes.collect::<Vec<_>>(), mounted)
        };
        let nowhere = "fstab's /data (vtbd1p1) wasn't mounted when the dump was made: it isn't for the restore either; what the backup has at /data goes back into the file system below it";
        assert_eq!(said(&[], data()), (vec![nowhere.to_string()], 0));
        let elsewhere = "fstab's /data (vtbd1p1) wasn't mounted when the dump was made: its files come back through /mnt, where it was mounted; what the backup has at /data goes back into the file system below it";
        let at_mnt = mount_of("vtbd1p1", "/mnt", "ufs", "rw");
        let want = (vec![elsewhere.to_string()], 1);
        assert_eq!(said(std::slice::from_ref(&at_mnt), data()), want);
        // (In the first place of two.)
        let at_two = mount_of("vtbd1p1", "/two", "ufs", "rw");
        assert_eq!(said(&[at_mnt, at_two], data()), want);
        let another = "another file system was mounted over fstab's /data (vtbd1p1) when the dump was made: the backup has that one's files, and they go back onto it; the restored system mounts /data as its fstab says";
        let root_too = mount_of("vtbd0p2", "/data", "ufs", "rw");
        assert_eq!(said(&[root_too], data()), (vec![another.to_string()], 0));
        let mirror = "something else was mounted over fstab's /data (vtbd1p1) when the dump was made, a gmirror(8) volume, which load doesn't make: its files go into the file system below /data, not onto vtbd1p1; the restored system mounts /data as its fstab says, over them";
        assert_eq!(
            said(&[mirror_at("/data")], data()),
            (vec![mirror.to_string()], 0)
        );
        // Mounted there; or a mount without a device that isn't said to be on none:
        // not known.
        let there = mount_of("vtbd1p1", "/data", "ufs", "rw");
        let unsaid = mount("/dev/ufs/x", "/data", "ufs", "rw");
        for m in [there, unsaid] {
            assert_eq!(said(std::slice::from_ref(&m), data()), (vec![], 1), "{m:?}");
        }
    }

    /// A line that names its place through a link (/link is one to /), where another
    /// mount covered its file system, has the plan of a line that names the place itself:
    /// it was mounted for the restore, and got the other one's files.
    #[test]
    fn a_covered_line_through_a_link() {
        let line_at = |file: &str| line_of("vtbd1p1", file, "ufs", "rw");
        let b_at = |at: &str, ty: &str| mount_of("vtbd1p2", at, ty, "rw");
        let b_line = |options: &str| line_of("vtbd1p2", "/data", "ufs", options);
        let null = |ty: &str| mount("/usr/home", "/data", ty, "rw");
        let own = "/dev/vtbd5p1 /mnt/bko-target/data ";
        let other = "/dev/vtbd5p2 /mnt/bko-target/data ";
        // What is over /data, lines beside its own, whether its own file system is
        // mounted there, and whether the other is.
        for (what, over, more, is_own, is_other) in [
            ("nothing", vec![], vec![], 1, 0),
            ("by hand", vec![b_at("/data", "ufs")], vec![], 0, 1),
            (
                "listed",
                vec![b_at("/data", "ufs")],
                vec![b_line("rw")],
                0,
                1,
            ),
            (
                "listed, noauto",
                vec![b_at("/data", "ufs")],
                vec![b_line("rw,noauto")],
                0,
                1,
            ),
            ("a FAT", vec![b_at("/data", "msdosfs")], vec![], 0, 1),
            (
                "a dataset",
                vec![mount("tank/x", "/data", "zfs", "rw")],
                vec![],
                0,
                0,
            ),
            ("a nullfs", vec![null("nullfs")], vec![], 1, 0),
            ("a unionfs", vec![null("unionfs")], vec![], 1, 0),
        ] {
            let mut mounts = vec![mount_of("vtbd1p1", "/data", "ufs", "rw")];
            mounts.extend(over);
            let planned = |file: &str| {
                let mut fstab = vec![line_at(file)];
                fstab.extend(more.clone());
                let mut v = dump(UFS, &mounts, &fstab);
                let second = one_more(&mut v, "vtbd1p2", 2);
                if what == "a FAT" {
                    second.put("content", json(FAT).get("content").unwrap().clone());
                }
                let (b, lines) = plan_of(&v, &[]);
                let notes = b.notes.iter().map(|n| n.replace("/link/data", "/data"));
                let lines = having(&lines, "Mount: ").into_iter().map(String::from);
                (
                    lines.collect::<Vec<_>>(),
                    notes.collect::<Vec<_>>(),
                    b.problems.len(),
                )
            };
            let through = planned("/link/data");
            assert_eq!(through, planned("/data"), "{what}");
            let mounted = [own, other].map(|x| having(&through.0, x).len());
            assert_eq!(mounted, [is_own, is_other], "{what}: {:#?}", through.0);
        }
    }

    /// The same, of other places, sources and mounts of it.
    #[test]
    fn what_covers_a_line_through_a_link() {
        // The lines that mount, by the device and the place, and the notes with "fstab's /".
        let planned = |part: &str, mounts: &[Value], fstab: &[Value]| {
            let mut v = dump(part, mounts, fstab);
            let second = one_more(&mut v, "vtbd1p2", 2);
            for (key, x) in json(UFS).as_object().unwrap() {
                second.put(key, x.clone());
            }
            let (b, lines) = plan_of(&v, &[]);
            let place = |l: &str| {
                let l = l.split(" # ").next().unwrap_or_default().trim_end();
                l.split_once("/dev/vtbd5")
                    .map(|(_, x)| x.replace("/mnt/bko-target", ""))
            };
            let all = having(&lines, "Mount: mount ").into_iter();
            let notes = having(&b.notes, "fstab's /").into_iter();
            let notes = notes.filter(|n| !n.contains("WARNING"));
            (
                all.filter_map(place).collect::<Vec<_>>(),
                notes.map(String::from).collect::<Vec<_>>(),
            )
        };
        let a_at = |at: &str| mount_of("vtbd1p1", at, "ufs", "rw");
        let b_at = |at: &str| mount_of("vtbd1p2", at, "ufs", "rw");
        let a_line = |file: &str| line_of("vtbd1p1", file, "ufs", "rw");
        let link = a_line("/link/data");
        let another = |at: &str| {
            format!(
                "another file system was mounted over fstab's {at} (vtbd1p1) when the dump was made: the backup has that one's files, and they go back onto it; the restored system mounts {at} as its fstab says"
            )
        };

        // On a directory above it: nothing more is said, as of a line that names the place.
        let above = [a_at("/srv/data"), b_at("/srv")];
        for file in ["/link/data", "/srv/data"] {
            let (at, notes) = planned(UFS, &above, &[a_line(file)]);
            assert_eq!((at, notes), (vec!["p2 /srv".to_string()], vec![]), "{file}");
        }
        // The other's line is before it, so that its own was mounted over that.
        let both = [a_at("/data"), b_at("/data")];
        let lines = [line_of("vtbd1p2", "/data", "ufs", "rw"), link.clone()];
        let covered = (vec!["p2 /data".to_string()], vec![another("/data")]);
        assert_eq!(planned(UFS, &both, &lines), covered);
        // By what load doesn't make.
        let mirror = "something else was mounted over fstab's /data (vtbd1p1) when the dump was made, a gmirror(8) volume, which load doesn't make: its files go into the file system below /data, not onto vtbd1p1; the restored system mounts /data as its fstab says, over them";
        let mounts = [a_at("/data"), mirror_at("/data")];
        let (at, notes) = planned(UFS, &mounts, std::slice::from_ref(&link));
        assert_eq!((at, notes), (vec![], vec![mirror.to_string()]));
        // Below the link, but not covered.
        let below = [a_at("/data"), b_at("/data/x")];
        let want = vec!["p1 /data".to_string(), "p2 /data/x".into()];
        assert_eq!(planned(UFS, &below, std::slice::from_ref(&link)).0, want);
        // In a second place too, where nothing covered it: there.
        let by_label = with(a_at("/two"), "source", "/dev/ufs/old");
        for second in [a_at("/two"), by_label] {
            let mounts = [a_at("/data"), b_at("/data"), second];
            let (at, _) = planned(UFS, &mounts, std::slice::from_ref(&link));
            assert_eq!(at, ["p2 /data", "p1 /two"], "{mounts:?}");
        }
        // By a disk left out: that covers nothing here, and its files go onto this one.
        let mounts = [a_at("/data"), mount_of("vtbd9p1", "/data", "ufs", "rw")];
        let (at, notes) = planned(UFS, &mounts, std::slice::from_ref(&link));
        assert_eq!((at, notes), (vec!["p1 /data".to_string()], vec![]));
        // Another one at fstab's own place, which is no link then.
        let mounts = [a_at("/mnt/data"), b_at("/data")];
        let (at, _) = planned(UFS, &mounts, &[a_line("/data")]);
        assert_eq!(at, ["p2 /data", "p1 /mnt/data"]);

        // In a GELI provider.
        let eli = |v: Value, key: &str| with(with(v, key, "/dev/vtbd1p1.eli"), "eli", true);
        let line = eli(link, "spec");
        let its = eli(a_at("/data"), "source");
        let mounts = [its.clone(), b_at("/data")];
        let (at, notes) = planned(&open_geli(), &mounts, std::slice::from_ref(&line));
        let want = another("/data").replace("vtbd1p1", "vtbd1p1.eli");
        assert_eq!((at, notes), (vec!["p2 /data".to_string()], vec![want]));
        let (at, _) = planned(&open_geli(), &[its], &[line]);
        assert_eq!(at, ["p1.eli /data"]);

        // bsdinstall's boot pool: /boot is a link to bootpool/boot.  (The restore needs
        // an ESP, but not where another was mounted over it.)
        let esp = || mount_of("vtbd1p1", "/bootpool/boot/efi", "msdosfs", "rw");
        let line = line_of("vtbd1p1", "/boot/efi", "msdosfs", "rw");
        let pool = || mount("bootpool", "/bootpool", "zfs", "rw");
        let (at, notes) = planned(FAT, &[pool(), esp()], std::slice::from_ref(&line));
        let want = vec!["p1 /bootpool/boot/efi".to_string()];
        assert_eq!((at, notes), (want, vec![]));
        let mounts = [pool(), esp(), b_at("/bootpool/boot/efi")];
        let (at, notes) = planned(FAT, &mounts, &[line]);
        let want = vec!["p2 /bootpool/boot/efi".to_string()];
        assert_eq!((at, notes), (want, vec![another("/bootpool/boot/efi")]));
    }

    /// A line whose file system the restore needs, or was mounted under another
    /// name, is mounted though nothing was there.
    #[test]
    fn lines_that_the_restore_needs() {
        let mounted = |v: &Value, at: &str| {
            let (b, lines) = plan_of(v, &[]);
            let off = having(&b.notes, "wasn't mounted when the dump was made: ").len();
            (
                off,
                having(&lines, &format!("/dev/vtbd5p1 /mnt/bko-target{at} ")).len(),
            )
        };
        for (file, off) in [
            ("/boot", false),
            ("/boot/efi", false),
            ("/bootx", true),
            ("/data", true),
        ] {
            let v = dump(UFS, &[], &[line_of("vtbd1p1", file, "ufs", "rw")]);
            let want = if off { (1, 0) } else { (0, 1) };
            assert_eq!(mounted(&v, file), want, "{file}");
        }
        // An ESP by the dump's word.
        let line = || line_of("vtbd1p1", "/data", "ufs", "rw");
        for (esp, want) in [("vtbd1p1", (0, 1)), ("vtbd1p2", (1, 0))] {
            let mut v = dump(UFS, &[], &[line()]);
            let esps = json(&format!(r#"[{{"device": "{esp}"}}]"#));
            v.get_mut("boot").unwrap().put("esps", esps);
            assert_eq!(mounted(&v, "/data"), want, "{esp}");
        }
        // Through a link: /data is /usr/data.
        let v = dump(
            UFS,
            &[mount_of("vtbd1p1", "/usr/data", "ufs", "rw")],
            &[line()],
        );
        assert_eq!(mounted(&v, "/usr/data"), (0, 1));
        // A dump that doesn't know the mounts.
        let mut v = dump(UFS, &[], &[line()]);
        v.get_mut("storage")
            .unwrap()
            .put("mounts", Vec::<Value>::new());
        assert_eq!(mounted(&v, "/data"), (0, 1));
        // Another BSD's.
        let mut v = dump(UFS, &[], &[line()]);
        v.get_mut("os").unwrap().put("family", "netbsd");
        assert_eq!(mounted(&v, "/data").0, 0);
    }

    #[test]
    fn a_partition_with_something_unknown_comes_back_empty() {
        let end = "and whatever the target holds there is erased. If it holds data, back it up from its own system before restoring onto that disk";
        let fuse = mount("/dev/fuse", "/mnt", "fusefs", "rw");
        for (mounts, why) in [
            (
                &[][..],
                "a backup made on FreeBSD doesn't have what was on it".to_string(),
            ),
            (
                &[fuse],
                format!("{FUSE}, so this may be the only copy of what was on it"),
            ),
        ] {
            let (b, _) = plan(APFS, mounts, &[]);
            let want =
                format!("vtbd1p1: WARNING: it holds APFS, and comes back EMPTY: {why}, {end}");
            assert_eq!(having(&b.notes, "vtbd1p1"), [want]);
            assert_eq!(codes(&b), ["vtbd1p1 unmounted_fs -"]);
        }
        // The dump saw nothing there.
        let (b, _) = plan(r#"{"content": null}"#, &[], &[]);
        assert_eq!((having(&b.notes, "WARNING"), codes(&b)), (vec![], vec![]));
        // Its disk isn't restored.
        let l = Layout::from_json(dump(APFS, &[], &[])).unwrap();
        let Ok(Parsed::Run(o)) = parse_args(&["l.json".to_string()]) else {
            unreachable!()
        };
        let first = Mapping {
            pairs: pairs(&[("vtbd0", "vtbd4")]),
            ..Mapping::default()
        };
        assert_eq!(codes(&commands::build(&l, &o, &first)), [""; 0]);
    }

    /// Bsd-night U, u01: a FreeBSD beside a Linux couldn't be restored:
    /// `mke2fs isn't installed here`, or "apfs isn't a filesystem bko-holt load
    /// can make", with no way on; and the dump said nothing.
    #[test]
    fn what_another_system_has_on_the_disk() {
        let types = "ext4 xfs btrfs f2fs bcachefs jfs nilfs2 crypto_LUKS LVM2_member linux_raid_member ntfs exfat apfs hfsplus BitLocker bcache squashfs befs hammer2 iso9660";
        for ty in types.split(' ') {
            let (v, b, lines) = beside(ty);
            assert!(b.problems.is_empty(), "{ty}: {:?}", b.problems);
            // (The table's lines name the disk.)
            assert!(having(&lines, "/dev/vtbd5p1").is_empty(), "{ty}: {lines:?}");
            let note = format!(
                "vtbd1p1: WARNING: its {ty} \"theirs\" is another system's, and comes back EMPTY: a backup made on FreeBSD doesn't have what was on it, FreeBSD can't make one, and whatever the target holds there is erased. If it holds data, back it up from its own system before restoring onto that disk"
            );
            let notes = b.notes.iter().filter(|n| n.starts_with("vtbd1p1: "));
            assert_eq!(notes.collect::<Vec<_>>(), [&note], "{ty}");
            assert_eq!(codes(&b), ["vtbd1p1 unmounted_fs -"], "{ty}");
            // (For `only_copy`: the containers that were closed.)
            let closed = matches!(ty, "crypto_LUKS" | "linux_raid_member");
            assert_eq!(b.closed, vec!["vtbd1p1"; usize::from(closed)], "{ty}");
            let (sys, _) = system(None);
            warn_unmounted(&sys, v.get("storage").unwrap());
            let its = format!("vtbd1p1: its {ty} \"theirs\" is another system's: ");
            let w = sys.warnings();
            assert!(w.len() == 1 && w[0].starts_with(&its), "{ty}: {w:?}");
        }
        // Something was mounted by FUSE: it may be that.
        let (b, _) = plan(EXT4, &[mount("/dev/fuse", "/mnt", "fusefs", "rw")], &[]);
        let note = format!(
            "vtbd1p1: WARNING: its ext4 \"theirs\" is another system's, and comes back EMPTY: {FUSE}, so this may be the only copy of what was on it; FreeBSD can't make one, and whatever the target holds there is erased. If it holds data, back it up from its own system before restoring onto that disk"
        );
        assert_eq!(having(&b.notes, "vtbd1p1"), [note]);
        // Each of several closed containers; and each partition by its whole name.
        let (mut v, _, _) = beside("crypto_LUKS");
        one_more(&mut v, "vtbd1p2", 2);
        one_more(&mut v, "vtbd1p10", 10).put("content", json(r#"{"type": "ntfs"}"#));
        let (b, _) = plan_of(&v, &[]);
        assert_eq!(b.closed, ["vtbd1p1", "vtbd1p2"]);
        assert_eq!(having(&b.notes, "vtbd1p10: WARNING: its ntfs is ").len(), 1);
        // Another BSD's dump: not this part's matter.
        let (mut v, _, _) = beside("ext4");
        v.get_mut("os").unwrap().put("family", "netbsd");
        let (b, _) = plan_of(&v, &[]);
        assert_eq!(having(&b.notes, "is another system's"), [""; 0]);
        // Linux swap needs nothing made.
        let (_, b, _) = beside("swap");
        assert!(
            b.problems.is_empty() && having(&b.notes, "WARNING").is_empty(),
            "{:?}",
            b.notes
        );
    }

    /// A mounted ext4 has files in the backup, so that is refused, with a way on.
    #[test]
    fn what_another_system_has_that_was_mounted() {
        let mounts = [mount_of("vtbd1p1", "/linux", "ext2fs", "rw")];
        let v = dump(
            EXT4,
            &mounts,
            &[line_of("vtbd1p1", "/linux", "ext2fs", "rw")],
        );
        let (b, _) = plan_of(&v, &[]);
        assert_eq!(b.problems.len(), 1, "{:?}", b.problems);
        assert!(b.problems[0].starts_with("vtbd1p1: its ext4 is another system's, and FreeBSD can't make one, but fstab mounts /linux (ext2fs) from it: "), "{:?}", b.problems);
        assert_eq!(having(&b.notes, "comes back EMPTY"), [""; 0]);
        let w = crate::load::unrecognised::dump_warnings(&v);
        assert!(
            w.len() == 1
                && w[0]
                    .0
                    .contains("refuses this layout unless given --accept-empty vtbd1p1"),
            "{w:?}"
        );
        let (b, lines) = plan_of(&v, &["--accept-empty", "vtbd1p1"]);
        assert!(b.problems.is_empty(), "{:?}", b.problems);
        assert!(
            !lines
                .iter()
                .any(|l| l.contains("/dev/vtbd5p1") || l.contains("bko-target/linux")),
            "{lines:#?}"
        );
    }

    /// The note on vtbd1p1, whose IS load makes anew.
    fn remade(is: &str, anew: &str, was: &str, instead: &str, then: &str) -> String {
        format!(
            "vtbd1p1: WARNING: its {is} is made anew, {anew}: it {was}, so no backup of files has what was on it{instead}, and whatever the target holds there is erased; if it holds data, {then} and back up again (or back it up another way) before restoring onto that disk"
        )
    }

    /// The plan's notes of `remade`'s kind, and the `codes`.
    fn said_anew(part: &str, mounts: &[Value], fstab: &[Value]) -> (String, String) {
        let (b, _) = plan(part, mounts, fstab);
        let notes = having(&b.notes, "is made anew, ").join("\n");
        (notes, codes(&b).join("\n"))
    }

    /// What load makes anew, empty: why no backup has its files.
    #[test]
    fn the_plan_of_the_unmounted() {
        let made = "when the dump was made";
        let nowhere = format!("was mounted nowhere {made}");
        let ufs = "ufs \"old\"";
        let want = remade(ufs, "EMPTY", &nowhere, "", "mount it");
        assert_eq!(
            said_anew(UFS, &[], &[]),
            (want, "vtbd1p1 unmounted_fs -".into())
        );
        let was = format!("{nowhere} (fstab's line for /data, noauto)");
        let want = remade(ufs, "EMPTY", &was, "", "mount it");
        let e = line_of("vtbd1p1", "/data", "ufs", "rw,noauto");
        assert_eq!(
            said_anew(UFS, &[], &[e]),
            (want, "vtbd1p1 unmounted_fs /data".into())
        );
        let was = format!("wasn't attached {made}");
        let want = remade("GELI provider", "EMPTY", &was, "", "attach and mount it");
        assert_eq!(
            said_anew(SHUT, &[], &[]),
            (want, "vtbd1p1 unmounted_fs -".into())
        );

        // (What is in an attached provider is the partition's.)
        let want = remade("ufs", "EMPTY", &nowhere, "", "mount it");
        assert_eq!(
            said_anew(&open_geli(), &[], &[]),
            (want, "vtbd1p1 unmounted_fs -".into())
        );

        // Said once of a partition, though the dump should have it twice.
        let mut v = dump(UFS, &[], &[]);
        one_more(&mut v, "vtbd1p1", 1);
        assert_eq!(codes(&plan_of(&v, &[]).0), ["vtbd1p1 unmounted_fs -"]);
    }

    /// What another mount covered: empty, or with that one's files.
    #[test]
    fn the_plan_of_the_covered() {
        let ufs = "ufs \"old\"";
        let covered = "was covered by another mount when the dump was made";
        let below = || mount_of("vtbd1p1", "/data/x", "ufs", "rw");
        // By a disk's: it isn't mounted for the restore.
        let want = remade(ufs, "EMPTY", covered, "", "unmount what covers it");
        let mounts = [below(), mirror_at("/data")];
        assert_eq!(said_anew(UFS, &mounts, &[]).0, want);
        // By a nullfs alone: it is, and gets that one's files.
        let instead =
            ", what the backup has at /data/x, the other mount's files, goes into it instead";
        let null = |at: &str| mount("/usr/home", at, "nullfs", "rw");
        let want = |line: &str| {
            let was = format!("{covered}{line}");
            remade(
                ufs,
                "without its files",
                &was,
                instead,
                "unmount what covers it",
            )
        };
        assert_eq!(said_anew(UFS, &[below(), null("/data")], &[]).0, want(""));
        let e = line_of("vtbd1p1", "/data/x", "ufs", "rw");
        let at_x = " (fstab's line for /data/x)";
        assert_eq!(
            said_anew(UFS, &[below(), null("/data")], &[e]).0,
            want(at_x)
        );
        // At its own place, with no line that mounts it: it isn't.
        let empty = remade(ufs, "EMPTY", covered, "", "unmount what covers it");
        for mounts in [
            vec![below(), null("/data/x")],
            vec![below(), null("/data"), null("/data/x")],
        ] {
            assert_eq!(said_anew(UFS, &mounts, &[]).0, empty);
        }
        // Its line is another place's, where nothing was.
        let e = line_of("vtbd1p1", "/other", "ufs", "rw");
        let was = format!("{covered} (fstab's line for /other)");
        let empty = remade(ufs, "EMPTY", &was, "", "unmount what covers it");
        assert_eq!(said_anew(UFS, &[below(), null("/data")], &[e]).0, empty);
        // The last of its mounts counts.
        let mounts = [
            mount_of("vtbd1p1", "/data/w", "ufs", "rw"),
            below(),
            null("/data"),
        ];
        assert_eq!(said_anew(UFS, &mounts, &[]).0, want(""));
    }

    // ---- The names of disks ----

    fn pairs(all: &[(&str, &str)]) -> Vec<(String, String)> {
        all.iter()
            .map(|(old, new)| ((*old).to_string(), (*new).to_string()))
            .collect()
    }

    /// `renamed_disks`' warning of FILES, the lines for them by the disk OLD.
    fn renamed(files: &str, old: &str, new: &str, stops: &str) -> String {
        format!(
            "/etc/fstab names {files} by the old disk's name, {old}, and the new disk is another kind of disk, {new} here: the restored system finds no {old} and {stops}. Before its first start, mount its root and put the new names in its /etc/fstab, and in its /etc/rc.conf and /boot/loader.conf where they name {old}. (A line by GPT label, /dev/gpt/..., in the source's fstab holds on any disk.)"
        )
    }

    const AT_PROMPT: &str = "stops at a `mountroot>` prompt";
    const SINGLE_USER: &str = "stops in single-user mode";

    /// Bsd-night U: the installer's fstab, restored from SATA to NVMe.
    #[test]
    fn lines_by_the_name_of_another_kind_of_disk() {
        let fstab = [
            line_of("ada0p2", "/", "ufs", "rw"),
            with(
                line("/dev/gpt/efiboot0", "/boot/efi", "msdosfs", "rw"),
                "resolves_to",
                "ada0p1",
            ),
            line_of("ada0p3", "none", "swap", "sw"),
            with(
                line("/dev/ada0p4.eli", "/home", "ufs", "rw"),
                "resolves_to",
                "ada0p4",
            ),
            line_of("ada0p5", "/usb", "ufs", "rw,noauto"),
            line_of("ada0p6", "/may", "ufs", "rw,failok"),
            line("/dev/ada0p7", "/gone", "ufs", "rw"),
        ];
        let to = |old, new| renamed_disks(&fstab, &pairs(&[(old, new)]));
        assert_eq!(
            to("ada0", "nda0"),
            Some(renamed("/ and /home", "ada0", "nda0", AT_PROMPT))
        );
        for (old, new) in [
            ("ada0", "ada3"),
            ("ada0", "/dev/ada1"),
            ("ada01", "nda0"),
            ("ada", "nda0"),
        ] {
            assert_eq!(to(old, new), None, "{old} {new}");
        }
        assert_eq!(renamed_disks(&fstab, &[]), None);
        // Of the pairs, the first that is of its disk and of another driver.
        let several = pairs(&[
            ("ada1", "vtbd1"),
            ("ada0", "ada5"),
            ("ada0", "/dev/da0"),
            ("ada0", "nda0"),
        ]);
        let want = renamed("/ and /home", "ada0", "da0", AT_PROMPT);
        assert_eq!(renamed_disks(&fstab, &several), Some(want));
        // Of two such disks, the first line's is named.
        let two = [
            line_of("ada1p1", "/a", "ufs", "rw"),
            line_of("ada0p1", "/b", "ufs", "rw"),
        ];
        let want = renamed("/a and /b", "ada1", "da1", SINGLE_USER);
        let to = pairs(&[("ada0", "nda0"), ("ada1", "da1")]);
        assert_eq!(renamed_disks(&two, &to), Some(want));
        // ada10 isn't ada1's.
        let tenth = [line_of("ada10p2", "/", "ufs", "rw")];
        let want = renamed("/", "ada10", "nda10", AT_PROMPT);
        let to = pairs(&[("ada1", "nda1"), ("ada10", "nda10")]);
        assert_eq!(renamed_disks(&tenth, &to), Some(want));
        // Damaged.
        for e in [
            r#"{"file": "/", "spec": "/dev/ada0p2"}"#,
            r#"{"file": "/", "resolves_to": "ada0p2"}"#,
            r#"{"spec": "/dev/ada0p2", "resolves_to": "ada0p2"}"#,
            "null",
        ] {
            let to = pairs(&[("ada0", "nda0")]);
            assert_eq!(renamed_disks(&[json(e)], &to), None, "{e}");
        }
    }

    #[test]
    fn disks_with_several_names() {
        let one = |spec: &str, on: &str, file: &str, pair: (&str, &str)| {
            let e = with(line(spec, file, "ufs", "rw"), "resolves_to", on);
            renamed_disks(&[e], &pairs(&[pair]))
        };
        // (Its p and s are the name's, not a partition's.)
        for disk in ["mmcsd0", "mfisyspd0"] {
            let part = format!("{disk}p2");
            let want = renamed("/", disk, "ada0", AT_PROMPT);
            assert_eq!(
                one(&format!("/dev/{part}"), &part, "/", (disk, "ada0")),
                Some(want)
            );
        }
        // nvd0 is NVMe's other name for nda0, not another kind of disk.
        let nvd = |pair| one("/dev/nvd0p2", "nda0p2", "/", pair);
        assert_eq!(nvd(("nda0", "/dev/nda1")), None);
        assert_eq!(nvd(("nda0", "/dev/nvd1")), None);
        assert_eq!(
            nvd(("nda0", "/dev/vtbd1")),
            Some(renamed("/", "nda0", "vtbd1", AT_PROMPT))
        );
        // A whole disk; and not the root.
        let want = renamed("/data", "da1", "ada1", SINGLE_USER);
        assert_eq!(one("/dev/da1", "da1", "/data", ("da1", "ada1")), Some(want));
        assert_eq!(one("/dev/da10", "da10", "/data", ("da1", "ada1")), None);
        assert_eq!(one("da1", "da1", "/data", ("da1", "ada1")), None);
    }

    /// Bsd-night U: with GELI's disk named in rc.conf alone (fstab goes by the
    /// label of what is inside), nothing said that SATA to NVMe stops the start.
    #[test]
    fn settings_that_name_the_old_disk() {
        let t = Tree::new("fbsd-disk-settings");
        t.file("/etc/rc.conf", "hostname=\"ada1.example\"\n#geli_devices=\"ada1\"\n  # x=\"ada1\"\ngeli_devices=\"ada1p1\"\n geli_ada1p1_flags = \"-p -k /root/k\"\nx=\"ada10 vtbda1 ada1x\"\nno setting of ada1\n");
        t.file(
            "/etc/rc.conf.local",
            "a=\"ada1.eli\"\nb=\"/dev/ada1\"\nc=\"éada1é\"\nd=\"ada1s1\"\n",
        );
        t.file(
            "/boot/loader.conf",
            "vfs.root.mountfrom=\"ufs:/dev/ada0p2\"\ngeom_eli_load=\"YES\"\n",
        );
        t.file("/boot/loader.conf.local", "b=ada0=x\n");
        t.file("/boot/loader.conf.d/my.conf", "a=\"ada0s1\"\nz=\"ada1\"\n");
        t.file("/boot/loader.conf.d/my.conf.old", "a=\"ada0s1\"\n");
        t.file("/etc/rc.conf.d/geli", "geli_devices=\"ada1p2\"\n");
        let sys = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
        let found = |disks: &[&str]| disk_settings(&sys, disks.iter().copied());
        // Disk by disk, and in the order that the system reads the files in.
        let want = json(
            r#"[{"disk": "ada1", "file": "/boot/loader.conf.d/my.conf", "settings": ["z"]},
            {"disk": "ada1", "file": "/etc/rc.conf", "settings": ["geli_devices", "geli_ada1p1_flags"]},
            {"disk": "ada1", "file": "/etc/rc.conf.local", "settings": ["a", "b", "c", "d"]},
            {"disk": "ada1", "file": "/etc/rc.conf.d/geli", "settings": ["geli_devices"]},
            {"disk": "ada0", "file": "/boot/loader.conf", "settings": ["vfs.root.mountfrom"]},
            {"disk": "ada0", "file": "/boot/loader.conf.d/my.conf", "settings": ["a"]},
            {"disk": "ada0", "file": "/boot/loader.conf.local", "settings": ["b"]}]"#,
        );
        let all = found(&["ada1", "ada0", "ada2"]);
        assert_eq!(all.map(Value::Arr), Some(want));
        // (da1 is in ada1's name.)
        assert_eq!(found(&["ada2", "da1"]), None);
        assert_eq!(found(&[]), None);
    }

    /// The loader's files and rc.d/geli's, in the order they are read in.  A
    /// hidden file counts for the loader, and not for rc.d/geli.
    #[test]
    fn conf_files_in_their_order() {
        let t = Tree::new("fbsd-conf-files");
        let sys = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
        let (loader, local) = ("/boot/loader.conf", "/boot/loader.conf.local");
        let (rc, rc_local) = ("/etc/rc.conf", "/etc/rc.conf.local");
        let (own, ports) = ("/etc/rc.conf.d/geli", "/usr/local/etc/rc.conf.d/geli");
        assert_eq!(loader_conf_files(&sys), [loader, local]);
        assert_eq!(rc_conf_files(&sys), [rc, rc_local, own, ports]);
        for name in ["2.conf", "10.conf", "x.conf.old", ".h.conf"] {
            t.file(&format!("/boot/loader.conf.d/{name}"), "");
        }
        for name in ["b", "a", ".h"] {
            t.file(&format!("{own}/{name}"), "");
        }
        t.file(&format!("{ports}/c"), "");
        let [h, ten, two] = [".h", "10", "2"].map(|n| format!("/boot/loader.conf.d/{n}.conf"));
        assert_eq!(loader_conf_files(&sys), [loader, &h, &ten, &two, local]);
        let [a, b] = ["a", "b"].map(|n| format!("{own}/{n}"));
        let c = format!("{ports}/c");
        assert_eq!(rc_conf_files(&sys), [rc, rc_local, &a, &b, &c]);
    }

    #[test]
    fn load_warns_of_settings_that_name_the_old_disk() {
        let of = |disk: &str, file: &str, names: &str| {
            json(&format!(
                r#"{{"disk": "{disk}", "file": "{file}", "settings": [{names}]}}"#
            ))
        };
        let settings = [
            of(
                "ada1",
                "/etc/rc.conf",
                r#""geli_devices", "geli_ada1p1_flags""#,
            ),
            of("ada1", "/etc/rc.conf.local", r#""a""#),
            of("ada0", "/boot/loader.conf", r#""b""#),
            of("ada10", "/boot/loader.conf", r#""c""#),
            // Damaged: no names, no file, no disk.
            of("ada1", "/f", "1"),
            json(r#"{"disk": "ada1"}"#),
            json(r#"{"file": "/f"}"#),
        ];
        let text = |file: &str, old: &str, names: &str, new: &str| {
            format!(
                "{file} names the old disk, {old} ({names}), and the new disk is another kind of disk, {new} here: that does nothing on the restored system until it names the new disk. Where it unlocks a GELI provider or says where / is, change it before the first start, which stops otherwise"
            )
        };
        let to = pairs(&[("ada0", "ada7"), ("ada1", "/dev/nda1"), ("ada1", "da1")]);
        let want = [
            text(
                "/etc/rc.conf",
                "ada1",
                "geli_devices and geli_ada1p1_flags",
                "nda1",
            ),
            text("/etc/rc.conf.local", "ada1", "a", "nda1"),
            text("/f", "ada1", "", "nda1"),
        ];
        assert_eq!(settings_of_old_disks(&settings, &to), want);
        // (The first pair of the disk is the one asked, whatever comes after.)
        let to = pairs(&[("ada1", "ada9"), ("ada1", "nda1")]);
        assert_eq!(settings_of_old_disks(&settings, &to), [""; 0]);
    }

    /// Bsd-night U, a13: /data on a disklabel's partition of the second disk
    /// was left out with a note, and the restored system stopped at its first
    /// start ("Can't stat /dev/vtbd1s1a").  The review: a swap there, with no word.
    #[test]
    fn a_line_of_a_device_the_backup_lacks_is_said() {
        let none = "which the backup has on none of its disks (a gmirror(8) or gstripe(8) volume, or a BSD disklabel's partition, perhaps): bko-holt load doesn't make it";
        let want = format!(
            "/etc/fstab mounts /data from /dev/vtbd1s1a, {none}. What the backup has of /data goes into the file system above it, and the restored system stops in single-user mode at its first start until you change that line"
        );
        assert_eq!(
            nowhere(&line("/dev/vtbd1s1a", "/data", "ufs", "rw")),
            Some(want)
        );
        let want = format!(
            "/etc/fstab has swap on /dev/mirror/swap, {none}. The restored system starts without that swap until you make it or change that line"
        );
        for options in ["sw", "sw,noauto"] {
            let e = line("/dev/mirror/swap", "none", "swap", options);
            assert_eq!(nowhere(&e).as_ref(), Some(&want), "{options}");
        }
        for (file, spec, ty, options) in [
            ("/data", "/dev/vtbd1s1a", "ufs", "rw,noauto"),
            ("/data", "/dev/vtbd1s1a", "ufs", "failok,rw"),
            ("/", "/dev/vtbd1s1a", "ufs", "rw"),
            ("none", "/dev/vtbd1s1a", "ufs", "rw"),
            ("/cd", "/dev/iso9660/X", "cd9660", "ro"),
            ("/dvd", "/dev/iso9660/X", "udf", "ro"),
            // (A ZFS volume is made with its pool.)
            ("none", "/dev/zvol/tank/swap", "swap", "sw"),
            ("none", "md99", "swap", "sw,file=/swap0,late"),
            ("/tmp", "tmpfs", "tmpfs", "rw"),
            ("/ram", "/dev/md0", "ufs", "rw"),
        ] {
            assert_eq!(
                nowhere(&line(spec, file, ty, options)),
                None,
                "{file} {spec} {ty} {options}"
            );
        }
        for key in ["file", "spec", "type"] {
            let e = with(line("/dev/x", "/data", "ufs", "rw"), key, Value::Null);
            assert_eq!(nowhere(&e), None, "{key}");
        }
    }

    /// The review: a gmirror's swap was lost with no word from the dump.
    #[test]
    fn swap_on_a_mirror_is_warned_of() {
        let said = |fstab: Value| {
            let (sys, calls) = system(Some(GEOM));
            warn_swap(&sys, &fstab);
            let asked = calls.borrow().len();
            (sys.warnings(), asked)
        };
        let swap = |spec: &str| line(spec, "none", "swap", "sw");
        let text = |name: &str, what: &str| {
            format!(
                "/etc/fstab has swap on /dev/{name}, {what}: bko-holt load doesn't make that again, and the restored system starts without that swap until you make it or change that line"
            )
        };
        // (.eli, a onetime provider's, is there while the swap is in use.)
        let fstab = [
            "/dev/mirror/root",
            "/dev/mirror/root.eli",
            "/dev/vtbd3a",
            "/dev/ada9p3",
        ];
        let want = vec![
            text("mirror/root", "a gmirror(8) volume"),
            text("mirror/root.eli", "a gmirror(8) volume"),
            text("vtbd3a", "a partition of the BSD disklabel on vtbd3"),
        ];
        assert_eq!(said(Value::Arr(fstab.map(swap).to_vec())), (want, 1));
        // Nothing is there, now either.
        assert_eq!(said(Value::Arr(vec![swap("/dev/ada9p3")])), (vec![], 1));
        // No swap that is left to look for: GEOM isn't asked.
        let ours = with(swap("/dev/mirror/root"), "resolves_to", "ada0p3");
        let ufs = line("/dev/mirror/root", "/", "ufs", "rw");
        let no_spec = with(swap("x"), "spec", Value::Null);
        assert_eq!(
            said(Value::Arr(vec![ours, ufs, swap("md99"), no_spec])),
            (vec![], 0)
        );
        assert_eq!(said(Value::Null), (vec![], 0));
        // (`ask`: no answer, once more.)
        let (sys, calls) = system(None);
        warn_swap(&sys, &Value::Arr(vec![swap("/dev/mirror/root")]));
        assert!(sys.warnings().is_empty());
        assert_eq!(*calls.borrow(), [ASKS, ASKS]);
    }

    /// Bsd-night U, a12: a line by the disk's serial number; and what comes of
    /// it for each kind of line (the review: / and swap had /data's words).
    #[test]
    fn a_line_by_the_disks_serial_number() {
        for (file, ty, options, place, then) in [
            (
                "/data",
                "ufs",
                "rw",
                "/data",
                "the restored system stops in single-user mode at its first start",
            ),
            (
                "/",
                "ufs",
                "rw",
                "/",
                "the restored system stops at a `mountroot>` prompt",
            ),
            (
                "/",
                "ufs",
                "rw,noauto",
                "/",
                "the restored system stops at a `mountroot>` prompt",
            ),
            (
                "/usb",
                "ufs",
                "rw,noauto",
                "/usb",
                "nothing can be mounted by it",
            ),
            (
                "/usb",
                "ufs",
                "failok,noauto",
                "/usb",
                "nothing can be mounted by it",
            ),
            (
                "/x",
                "ufs",
                "failok,rw",
                "/x",
                "the restored system starts without that mount (failok)",
            ),
            (
                "none",
                "swap",
                "sw",
                "swap",
                "the restored system starts without that swap",
            ),
        ] {
            let want = format!(
                "/etc/fstab names {place}'s disk by its serial number (/dev/diskid/DISK-S1p2). On a disk with another serial number that line finds nothing, and {then}, until the line is changed: name the partition by a GPT label (/dev/gpt/...) instead"
            );
            let e = line("/dev/diskid/DISK-S1p2", file, ty, options);
            assert_eq!(by_serial(&e), Some(want), "{file} {options}");
        }
        assert_eq!(
            by_serial(&line("/dev/gpt/diskid", "/data", "ufs", "rw")),
            None
        );
        let no_file = with(
            line("/dev/diskid/DISK-S1p2", "/x", "ufs", "rw"),
            "file",
            Value::Null,
        );
        assert_eq!(by_serial(&no_file), None);
    }
}
