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
    /// made: nothing at its place, or another file system over it there (whose
    /// files the backup has), though the dump knows the mounts.  E may be of a
    /// disk that wasn't there.  Not said of /, nor, where nothing else was
    /// there, of an ESP or what is below /boot, which the restore needs.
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
        if let Some(m) = top(mounts, file) {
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
        on.is_some() && !needed && self.fstab_real_mount_point(e, file).is_none()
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

/// The settings of loader.conf and rc.conf that name one of DISKS, for `load`
/// to warn where a new disk has another name; None where there are none.
pub(super) fn disk_settings<'a>(
    sys: &Sys,
    disks: impl Iterator<Item = &'a str>,
) -> Option<Vec<Value>> {
    // autorewritten
    let mut paths: Vec<String> = Vec::new();
    paths.extend(["/boot/loader.conf", "/boot/loader.conf.local"].map(String::from));
    let of_dir = sys.list("/boot/loader.conf.d").into_iter();
    let of_dir = of_dir.filter(|name| name.ends_with(".conf"));
    paths.extend(of_dir.map(|name| format!("/boot/loader.conf.d/{name}")));
    paths.extend(["/etc/rc.conf", "/etc/rc.conf.local"].map(String::from));
    let texts = paths.into_iter().filter_map(|path| {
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
    use crate::sys::FakeRunner;

    /// Leftovers in a partition whose type holds no files aren't an only copy,
    /// neither for `dump` nor for `load`: each GPT and MBR type of them.
    #[test]
    fn types_that_hold_no_files_are_never_unknown() {
        let junk = crate::bytes::MemSource(vec![0x5a; 8192]);
        let plan = |ty: &str| {
            let v = format!(
                r#"{{"os": {{"family": "freebsd"}}, "storage": {{"disks": [{{"name": "ada0", "partitions": [
                    {{"name": "ada0p1", "type": "{ty}", "content": null, "unrecognised": {{"type": null}}}}]}}]}}}}"#
            );
            unknown(&crate::json::parse(&v).unwrap()).len()
        };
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
            assert!(unrecognised(ty, &junk).is_none() && plan(ty) == 0, "{ty}");
            let upper = ty.to_uppercase().replace("0X", "0x");
            assert!(unrecognised(&upper, &junk).is_none(), "{upper}");
        }
    }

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

    fn warned(mounts: &str, geom: Option<&str>) -> (Vec<String>, bool) {
        let mut r = FakeRunner::default();
        if let Some(g) = geom {
            r = r.with("sysctl -n kern.geom.conftxt", g);
        }
        let sys = Sys::new("/nonexistent", Box::new(r), true);
        let mounts = crate::mounts::parse_fstab(mounts);
        let found = unplaced(&sys, &mounts, &|s| s == "/dev/vtbd0p9");
        // (fstab as what is mounted, but for /old.)
        let lines = mounts.iter().filter(|m| m.file != "/old");
        let fstab = Value::Arr(lines.map(|m| m.to_json(None)).collect());
        warn_unplaced(&sys, &found, &fstab);
        (sys.warnings(), sys.restore_refused().is_some())
    }

    /// Bsd-night U, a02 to a05: a root on a BSD disklabel's partition or a
    /// gmirror gave a dump without a word, which load then refused.
    #[test]
    fn what_stands_on_a_mirror_or_a_disklabel_is_warned_of() {
        let (w, refused) = warned("/dev/mirror/root / ufs rw 1 1\n", Some(GEOM));
        assert!(refused);
        assert_eq!(w.len(), 1);
        assert!(w[0].starts_with("/ is mounted from /dev/mirror/root, a gmirror(8) volume: bko-holt load can't make that again and refuses this layout, so"), "{w:?}");
        let (w, refused) = warned(
            "/dev/vtbd0p9 / ufs rw 1 1\n/dev/vtbd2s1e /usr ufs rw 2 2\n/dev/vtbd3a /old ufs rw 2 2\n",
            Some(GEOM),
        );
        assert!(refused);
        assert_eq!(w.len(), 2);
        assert!(
            w[0].starts_with(
                "/usr is mounted from /dev/vtbd2s1e, a partition of the BSD disklabel on vtbd2s1: "
            ) && w[0].contains("unless given --accept-empty vtbd2s1e,"),
            "{w:?}"
        );
        assert!(w[1].starts_with("/old is mounted from /dev/vtbd3a, a partition of the BSD disklabel on vtbd3: bko-holt load doesn't make that again; "), "{w:?}");
        let apm = "0 DISK vtbd1 314572800 512 hd 16 sc 63\n1 PART vtbd1s2 314563584 512 i 1 o 9216 ty freebsd-ufs xs APPLE xt FreeBSD-UFS\n";
        let (w, _) = warned("/dev/vtbd1s2 /a ufs rw 2 2\n", Some(apm));
        assert!(w[0].starts_with("/a is mounted from /dev/vtbd1s2, a partition of the APPLE partition table on vtbd1: "), "{w:?}");
    }

    /// Bsd-night U, j18: a UFS on a ZFS volume isn't refused here; one on a
    /// partition of a volume is.
    #[test]
    fn a_ufs_on_a_zfs_volume_is_left_to_zfs() {
        let vol = "/dev/zvol/tank/vol /vol ufs rw 0 0\n";
        let geom = "0 ZFS::ZVOL zvol/tank/vol 419430400 512\n1 PART zvol/tank/volp1 419389440 512 i 1 o 20480 ty freebsd-ufs xs GPT\n";
        for g in [GEOM, geom] {
            assert_eq!(warned(vol, Some(g)), (vec![], false));
        }
        let (w, _) = warned("/dev/zvol/tank/volp1 /vol ufs rw 0 0\n", Some(geom));
        assert_eq!(w.len(), 1, "{w:?}");
    }

    /// Bsd-night U, h06, h07: what nothing had mounted is in no backup, and
    /// neither dump nor load said so.
    #[test]
    fn what_nothing_had_mounted() {
        let storage = |mounts: &str| {
            crate::json::parse(&format!(
                r#"{{"disks": [{{"name": "da0", "content": {{"type": "vfat", "label": "STICK"}}, "partitions": []}},
                {{"name": "ada0", "content": null, "partitions": [
                  {{"name": "ada0p1", "type": "c12a7328-f81f-11d2-ba4b-00a0c93ec93b", "content": {{"type": "vfat"}}}},
                  {{"name": "ada0p2", "type": "x", "content": {{"type": "ufs", "label": null}}}},
                  {{"name": "ada0p3", "type": "x", "content": {{"type": "ufs", "label": "old"}}}},
                  {{"name": "ada0p4", "type": "x", "content": {{"type": "ufs", "label": ""}}}},
                  {{"name": "ada0p5", "type": "x", "content": {{"type": "ntfs"}}}},
                  {{"name": "ada0p6", "type": "x", "content": {{"type": "geli"}}, "geli": {{"attached": false, "content": null}}}},
                  {{"name": "ada0p7", "type": "x", "content": {{"type": "geli"}}, "geli": {{"attached": true, "content": {{"type": "ufs"}}}}}},
                  {{"name": "ada0p8", "type": "x", "content": {{"type": "geli"}}, "geli": {{"attached": true, "content": null}}}}]}}],
                "mounts": [{mounts}],
                "fstab": [{{"file": "/usb", "options": "rw,noauto", "resolves_to": "ada0p4"}}]}}"#
            ))
            .unwrap()
        };
        let said = |v: &Value| -> Vec<String> {
            let all = unmounted(v);
            all.iter()
                .map(|u| format!("{}: {}{}", u.dev, u.is, u.line_said()))
                .collect()
        };
        assert_eq!(
            said(&storage(r#"{"target": "/", "device": "ada0p2"}"#)),
            [
                r#"da0: vfat "STICK""#,
                r#"ada0p3: ufs "old""#,
                "ada0p4: ufs (fstab's line for /usb, noauto)",
                "ada0p5: ntfs",
                "ada0p6: GELI provider",
                "ada0p7: ufs"
            ]
        );
        assert_eq!(said(&storage("")), ["ada0p6: GELI provider"]);
        // Hidden by a mount on the directory above its own.
        let hid = r#"{"target": "/", "device": "ada0p2", "source": "/dev/ada0p2", "fstype": "ufs"},
            {"target": "/a/b", "device": "ada0p3", "source": "/dev/ada0p3", "fstype": "ufs"},
            {"target": "/c", "device": "ada0p4", "source": "/dev/ada0p4", "fstype": "ufs"},
            {"target": "/a", "device": "da0", "source": "/dev/da0", "fstype": "msdosfs"}"#;
        let v = storage(hid);
        let all: Vec<(String, bool)> = unmounted(&v).into_iter().map(|u| (u.dev, u.covered)).collect();
        let want = [("ada0p3", true), ("ada0p5", false), ("ada0p6", false), ("ada0p7", false)];
        assert_eq!(all, want.map(|(d, c)| (d.to_string(), c)));
    }

    /// Bsd-night U: the installer's fstab, restored from SATA to NVMe.
    #[test]
    fn lines_by_the_name_of_another_kind_of_disk() {
        let fstab = |lines: &[(&str, &str, &str, &str)]| -> Vec<Value> {
            lines
                .iter()
                .map(|(spec, file, opts, on)| {
                    crate::json::Obj::new()
                        .set("spec", *spec)
                        .set("file", *file)
                        .set("options", *opts)
                        .set("resolves_to", *on)
                        .build()
                })
                .collect()
        };
        let all = fstab(&[
            ("/dev/ada0p2", "/", "rw", "ada0p2"),
            ("/dev/gpt/efiboot0", "/boot/efi", "rw", "ada0p1"),
            ("/dev/ada0p3", "none", "sw", "ada0p3"),
            ("/dev/ada0p4.eli", "/home", "rw", "ada0p4"),
            ("/dev/ada0p5", "/usb", "rw,noauto", "ada0p5"),
        ]);
        let to = |old: &str, new: &str| vec![(old.to_string(), new.to_string())];
        let w = renamed_disks(&all, &to("ada0", "nda0")).unwrap();
        assert!(w.starts_with("/etc/fstab names / and /home by the old disk's name, ada0, and the new disk is another kind of disk, nda0 here: the restored system finds no ada0 and stops at a `mountroot>` prompt. "), "{w}");
        assert_eq!(renamed_disks(&all, &to("ada0", "ada3")), None);
        assert_eq!(renamed_disks(&all, &to("ada01", "nda0")), None);
        // (Its p and s are the name's, not a partition's.)
        for disk in ["mmcsd0", "mfisyspd0"] {
            let l = fstab(&[(&format!("/dev/{disk}p2"), "/", "rw", &format!("{disk}p2"))]);
            assert!(renamed_disks(&l, &to(disk, "ada0")).is_some(), "{disk}");
        }
        let nvme = fstab(&[("/dev/nvd0p2", "/", "rw", "nda0p2")]);
        assert_eq!(renamed_disks(&nvme, &to("nda0", "/dev/nda1")), None);
        let w = renamed_disks(&nvme, &to("nda0", "/dev/vtbd1")).unwrap();
        assert!(w.contains("the old disk's name, nda0, "), "{w}");
        let data = fstab(&[("/dev/da1", "/data", "rw", "da1")]);
        let w = renamed_disks(&data, &to("da1", "ada1")).unwrap();
        assert!(w.contains("stops in single-user mode"), "{w}");
    }

    /// Bsd-night U: what a later mount covers is in no backup.
    #[test]
    fn a_covered_mount_is_said() {
        let t = crate::testutil::Tree::new("geom-covered");
        let r = crate::sys::FakeRunner::default();
        let sys = Sys::new(t.root(), Box::new(r), true);
        let table = concat!(
            "/dev/vtbd0p2\t/\tufs\trw\t1 1\n",
            "devfs\t/dev\tdevfs\trw\t0 0\n",
            "/dev/vtbd0p4\t/data\tufs\trw\t2 2\n",
            "/dev/vtbd0p5\t/data/sub\tufs\trw\t2 2\n",
            "/dev/vtbd0p6\t/data2\tufs\trw\t2 2\n",
            "/home\t/data2\tunionfs\trw\t0 0\n",
            "/dev/vtbd1p1\t/data\tufs\trw\t2 2\n",
        );
        warn_covered(&sys, &crate::mounts::parse_fstab(table));
        let w = sys.warnings();
        assert_eq!(w.len(), 2, "{w:?}");
        assert!(w[0].starts_with("/dev/vtbd0p4 is mounted at /data, and /dev/vtbd1p1 was mounted over it at /data later: "), "{w:?}");
        assert!(
            w[1].starts_with("/dev/vtbd0p5 is mounted at /data/sub, and "),
            "{w:?}"
        );
    }

    /// Bsd-night U: newfs -L on a whole disk, or inside GELI: the label is
    /// that provider's.
    #[test]
    fn a_label_of_a_whole_disk_or_inside_geli() {
        let tree = concat!(
            "0 DISK vtbd1 1048576 512 hd 16 sc 63\n",
            "1 LABEL ufs/backup 1048576 512 i 0 o 0\n",
            "0 DISK vtbd0 4194304 512 hd 16 sc 63\n",
            "1 PART vtbd0p2 1048576 512 i 2 o 20480 ty freebsd-ufs xs GPT xt 516e7cb6\n",
            "2 LABEL ufsid/6b31c18a36fb7b6b 1048576 512 i 0 o 0\n",
            "1 PART vtbd0p4 1048576 512 i 4 o 1069056 ty freebsd-ufs xs GPT xt 516e7cb6\n",
            "2 ELI vtbd0p4.eli 1044480 4096\n",
            "3 LABEL ufs/homefs 1044480 4096 i 0 o 0\n",
        );
        let t = crate::testutil::Tree::new("geom-labelled");
        let r = crate::sys::FakeRunner::default().with("sysctl -n kern.geom.conftxt", tree);
        let sys = Sys::new(t.root(), Box::new(r), true);
        let on = |s: &str| labelled(&sys, s);
        assert_eq!(on("/dev/ufs/backup").as_deref(), Some("/dev/vtbd1"));
        assert_eq!(on("/dev/ufs/homefs").as_deref(), Some("/dev/vtbd0p4.eli"));
        // (A partition's: `resolve` finds it.)
        assert_eq!(on("/dev/ufsid/6b31c18a36fb7b6b"), None);
        assert_eq!(on("/dev/ufs/none"), None);
        assert_eq!(on("/dev/vtbd1"), None);
    }

    /// Bsd-night U: with GELI's disk named in rc.conf alone (fstab goes by the
    /// label of what is inside), nothing said that SATA to NVMe stops the start.
    #[test]
    fn settings_that_name_the_old_disk() {
        let t = crate::testutil::Tree::new("fbsd-disk-settings");
        t.file("/etc/rc.conf", "hostname=\"ada1.example\"\n#geli_devices=\"ada1\"\ngeli_devices=\"ada1p1\"\ngeli_ada1p1_flags=\"-p -k /root/k\"\nx=\"ada10 vtbda1 ada1x\"\n");
        t.file("/boot/loader.conf", "vfs.root.mountfrom=\"ufs:/dev/ada0p2\"\ngeom_eli_load=\"YES\"\n");
        t.file("/boot/loader.conf.d/my.conf", "a=\"ada0s1\"\n");
        t.file("/boot/loader.conf.d/README", "a=\"ada0s1\"\n");
        let sys = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
        let s = disk_settings(&sys, ["ada0", "ada1", "ada2"].into_iter()).unwrap();
        let to = |new: &str| {
            let pairs = ["ada0", "ada1"].map(|o| (o.to_string(), format!("/dev/{new}{}", &o[3..])));
            settings_of_old_disks(&s, &pairs)
        };
        let w = to("nda");
        assert_eq!(w.len(), 3, "{w:?}");
        assert!(w[0].starts_with("/boot/loader.conf names the old disk, ada0 (vfs.root.mountfrom), and the new disk is another kind of disk, nda0 here: "), "{w:?}");
        assert!(w[1].starts_with("/boot/loader.conf.d/my.conf names the old disk, ada0 (a),"), "{w:?}");
        assert!(w[2].starts_with("/etc/rc.conf names the old disk, ada1 (geli_devices and geli_ada1p1_flags),"), "{w:?}");
        assert!(to("ada").is_empty());
        assert_eq!(disk_settings(&sys, ["ada2"].into_iter()).map(|v| v.len()), None);
    }

    /// Bsd-night U, u01: a FreeBSD beside a Linux couldn't be restored:
    /// `mke2fs isn't installed here`, or "apfs isn't a filesystem bko-holt load
    /// can make", with no way on; and the dump said nothing.
    #[test]
    fn what_another_system_has_on_the_disk() {
        use crate::other::freebsd::tests::{beside, plan_of};
        for ty in [
            "ext4", "xfs", "btrfs", "f2fs", "bcachefs", "jfs", "nilfs2", "crypto_LUKS",
            "LVM2_member", "linux_raid_member", "ntfs", "exfat", "apfs", "hfsplus", "BitLocker",
            "bcache", "squashfs", "befs", "hammer2", "iso9660",
        ] {
            let (v, b, lines) = beside(ty);
            assert!(b.problems.is_empty(), "{ty}: {:?}", b.problems);
            // (The table's lines name the disk.)
            let on: Vec<&String> = lines.iter().filter(|l| l.contains("/dev/vtbd5p1")).collect();
            assert!(on.is_empty(), "{ty}: {on:?}");
            let its = format!("vtbd1p1: WARNING: its {ty} \"theirs\" is another system's, and comes back EMPTY: ");
            let n: Vec<&String> = b.notes.iter().filter(|n| n.starts_with("vtbd1p1: ")).collect();
            assert!(n.len() == 1 && n[0].starts_with(&its), "{ty}: {n:?}");
            let sys = Sys::new("/nonexistent", Box::new(FakeRunner::default()), true);
            warn_unmounted(&sys, v.get("storage").unwrap());
            let w = sys.warnings();
            let its = format!("vtbd1p1: its {ty} \"theirs\" is another system's: ");
            assert!(w.len() == 1 && w[0].starts_with(&its), "{ty}: {w:?}");
        }
        // Linux swap needs nothing made; and a mounted ext4 has files in the
        // backup, so that is refused, with a way on.
        let (_, b, _) = beside("swap");
        assert!(b.problems.is_empty() && !b.notes.iter().any(|n| n.contains("WARNING")), "{:?}", b.notes);
        let (mut v, _, _) = beside("ext4");
        for (list, x) in [
            ("mounts", r#"{"target": "/linux", "source": "/dev/vtbd1p1", "device": "vtbd1p1", "fstype": "ext2fs", "options": "rw"}"#),
            ("fstab", r#"{"spec": "/dev/vtbd1p1", "file": "/linux", "type": "ext2fs", "options": "rw", "resolves_to": "vtbd1p1"}"#),
        ] {
            let l = v.at_mut(&["storage", list]).and_then(Value::as_array_mut);
            l.unwrap().push(crate::json::parse(x).unwrap());
        }
        let (b, _) = plan_of(&v, &[]);
        assert_eq!(b.problems.len(), 1, "{:?}", b.problems);
        assert!(b.problems[0].starts_with("vtbd1p1: its ext4 is another system's, and FreeBSD can't make one, but fstab mounts /linux (ext2fs) from it: "), "{:?}", b.problems);
        let w = crate::load::unrecognised::dump_warnings(&v);
        assert!(w.len() == 1 && w[0].0.contains("refuses this layout unless given --accept-empty vtbd1p1"), "{w:?}");
        let (b, lines) = plan_of(&v, &["--accept-empty", "vtbd1p1"]);
        assert!(b.problems.is_empty(), "{:?}", b.problems);
        assert!(!lines.iter().any(|l| l.contains("/dev/vtbd5p1") || l.contains("bko-target/linux")), "{lines:#?}");
    }

    /// A line of fstab as a dump has it.
    fn line(file: &str, spec: &str, ty: &str, options: &str) -> Value {
        let l = format!("{spec} {file} {ty} {options} 0 0\n");
        crate::mounts::parse_fstab(&l)[0].to_json(None)
    }

    /// Bsd-night U, a12: a line by the disk's serial number; and what comes of
    /// it for each kind of line (the review: / and swap had /data's words).
    #[test]
    fn a_line_by_the_disks_serial_number() {
        for (file, ty, options, place, then) in [
            ("/data", "ufs", "rw", "/data", "the restored system stops in single-user mode at its first start, "),
            ("/", "ufs", "rw", "/", "the restored system stops at a `mountroot>` prompt, "),
            ("/usb", "ufs", "rw,noauto", "/usb", "nothing can be mounted by it, "),
            ("/x", "ufs", "failok,rw", "/x", "the restored system starts without that mount (failok), "),
            ("none", "swap", "sw", "swap", "the restored system starts without that swap, "),
        ] {
            let w = by_serial(&line(file, "/dev/diskid/DISK-S1p2", ty, options)).unwrap();
            let start = format!("/etc/fstab names {place}'s disk by its serial number (/dev/diskid/DISK-S1p2). ");
            assert!(w.starts_with(&start), "{w}");
            assert!(w.contains(&format!("that line finds nothing, and {then}until the line is changed")), "{w}");
        }
        assert_eq!(by_serial(&line("/data", "/dev/gpt/diskid", "ufs", "rw")), None);
    }

    /// Bsd-night U, a13: /data on a disklabel's partition of the second disk
    /// was left out with a note, and the restored system stopped at its first
    /// start ("Can't stat /dev/vtbd1s1a").  A swap there was, with no word.
    #[test]
    fn a_line_of_a_device_the_backup_lacks_is_said() {
        let w = nowhere(&line("/data", "/dev/vtbd1s1a", "ufs", "rw")).unwrap();
        assert!(w.starts_with("/etc/fstab mounts /data from /dev/vtbd1s1a, which the backup has on none of its disks"), "{w}");
        let w = nowhere(&line("none", "/dev/mirror/swap", "swap", "sw")).unwrap();
        assert!(w.starts_with("/etc/fstab has swap on /dev/mirror/swap, which the backup has on none of its disks"), "{w}");
        for (file, spec, ty, options) in [
            ("/data", "/dev/vtbd1s1a", "ufs", "rw,noauto"),
            ("/data", "/dev/vtbd1s1a", "ufs", "failok,rw"),
            ("/", "/dev/vtbd1s1a", "ufs", "rw"),
            ("/cd", "/dev/iso9660/X", "cd9660", "ro"),
            ("none", "/dev/zvol/tank/swap", "swap", "sw"),
            ("none", "md99", "swap", "sw,file=/swap0,late"),
            ("/tmp", "tmpfs", "tmpfs", "rw"),
            ("/ram", "/dev/md0", "ufs", "rw"),
        ] {
            assert_eq!(nowhere(&line(file, spec, ty, options)), None, "{file} {spec}");
        }
    }

    /// The review: a gmirror's swap was lost with no word from the dump.
    #[test]
    fn swap_on_a_mirror_is_warned_of() {
        let said = |spec: &str| {
            let r = FakeRunner::default().with("sysctl -n kern.geom.conftxt", GEOM);
            let sys = Sys::new("/nonexistent", Box::new(r), true);
            warn_swap(&sys, &Value::Arr(vec![line("none", spec, "swap", "sw")]));
            sys.warnings()
        };
        for spec in ["/dev/mirror/root", "/dev/mirror/root.eli"] {
            let w = said(spec);
            assert_eq!(w.len(), 1, "{spec}");
            assert!(w[0].starts_with(&format!("/etc/fstab has swap on {spec}, a gmirror(8) volume: bko-holt load doesn't make that again, and the restored system starts without that swap ")), "{w:?}");
        }
        // Nothing is there, now either.
        assert!(said("/dev/ada9p3").is_empty());
    }

    /// The review: a mounted CD, by its label, made load refuse a healthy PC;
    /// and a failok line stops no start.
    #[test]
    fn a_cd_isnt_missed_and_failok_stops_nothing() {
        let cd = "0 DISK cd0 700000000 2048 hd 0 sc 0\n1 LABEL iso9660/FREEBSD 700000000 2048 i 0 o 0\n1 LABEL ufs/ONCD 1 2048 i 0 o 0\n";
        for m in [
            "/dev/iso9660/FREEBSD /cdrom cd9660 ro,failok 0 0\n",
            "/dev/iso9660/DVD /dvd udf ro 0 0\n",
            "/dev/ufs/ONCD /cd ufs ro 0 0\n",
        ] {
            assert_eq!(warned(m, Some(cd)), (vec![], false), "{m}");
        }
        let fstab = [line("/a", "/dev/mirror/a", "ufs", "rw,failok"), line("/b", "/dev/b", "ufs", "rw"), line("/c", "/dev/c", "ufs", "noauto")];
        let at = |f| at_start(&fstab, f);
        assert_eq!([at("/a"), at("/b"), at("/c"), at("/d")], [Some(false), Some(true), None, None]);
    }

    /// The review: the UFS that dump sees on a gmirror's disks is the mirror's,
    /// which is mounted.
    #[test]
    fn a_mirrors_disks_hold_no_unmounted_ufs() {
        let sys = Sys::new(
            "/nonexistent",
            Box::new(FakeRunner::default().with("sysctl -n kern.geom.conftxt", GEOM)),
            true,
        );
        let m = crate::mounts::parse_fstab("/dev/mirror/root / ufs rw 1 1\n");
        let on = &unplaced(&sys, &m, &|_| false)[0].under;
        assert_eq!(*on, ["vtbd1p3", "vtbd1", "vtbd0p3", "vtbd0"]);
        let storage = |stands_on: &str| {
            crate::json::parse(&format!(
                r#"{{"disks": [{{"name": "vtbd0", "partitions": [{{"name": "vtbd0p3", "content": {{"type": "ufs"}}}}]}}],
                "mounts": [{{"target": "/", "device": null{stands_on}}}], "fstab": []}}"#
            ))
            .unwrap()
        };
        assert_eq!(unmounted(&storage("")).len(), 1);
        assert!(unmounted(&storage(r#", "stands_on": ["vtbd1p3", "vtbd0p3"]"#)).is_empty());
        // One of whole disks, with the GPT in it: its partition's.
        let whole = |from: &str| storage(&format!(r#", "source": "{from}", "stands_on": ["vtbd1", "vtbd0"]"#));
        assert!(unmounted(&whole("/dev/mirror/gm0p3")).is_empty());
        assert!(unmounted(&whole("/dev/ufs/root")).is_empty());
        assert_eq!(unmounted(&whole("/dev/mirror/gm0p2")).len(), 1);
        // Another partition's mirror stands on that disk too.
        let other = r#", "source": "/dev/ufs/root", "stands_on": ["vtbd0p2", "vtbd0"]"#;
        assert_eq!(unmounted(&storage(other)).len(), 1);
    }

    #[test]
    fn what_no_disk_of_a_dump_holds_isnt() {
        let (w, _) = warned(
            "/dev/vtbd0p9 / ufs rw 1 1\n/dev/md0 /ram ufs rw 0 0\n/dev/cd0 /cd cd9660 ro 0 0\n/dev/fuse /mnt fusefs rw 0 0\nzroot/x /x zfs rw 0 0\ntmpfs /tmp tmpfs rw 0 0\n/home/a /b nullfs rw 0 0\n",
            Some(GEOM),
        );
        assert!(w.is_empty(), "{w:?}");
        // A label on a memory disk; and no answer from GEOM.
        let (w, _) = warned(
            "/dev/ufs/ram /ram ufs rw 0 0\n",
            Some("0 MD md0 1 512 u 0\n1 LABEL ufs/ram 1 512 i 0 o 0\n"),
        );
        assert!(w.is_empty(), "{w:?}");
        let (w, refused) = warned("/dev/mirror/root / ufs rw 1 1\n", None);
        assert!(
            refused
                && w.iter()
                    .any(|w| w.contains("which the dump finds on none of its disks")),
            "{w:?}"
        );
    }
}
