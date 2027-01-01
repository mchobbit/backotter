//! `bko-holt load` for the systems in other/: the target disks as the
//! system's own tools see them, and the stages that differ from Linux's.
//! ZFS (pools, datasets, mounts) and the archiver's restore are load's own
//! (commands.rs), with this system's device names.

use super::flags::{NO_SNAP, unheld};
use super::{Family, Found, RawDisk, freebsd, read_disk, try_open};
use crate::blockdev::{BlockDev, Kind};
use crate::json::Value;
use crate::load::commands::{Builder, Cmd};
use crate::load::layout::{Disk, Layout, TableKind};
use crate::load::target::{self, System, TargetDisk};
use crate::load::{Options, RUN_DIR, shell_quote as q};
use crate::mounts::{self, Mount};
use crate::sys::Sys;

/// The node of partition `n` of target disk `t` (a source partition of `d`).
/// NetBSD names a GPT's partitions as wedges, dkN in the order it finds
/// them: they're named by their wedge name (NAME=), which mount and newfs
/// take (`wedge_names`).  An MBR partition that holds a disklabel has no node
/// of its own.
pub fn part_node(fam: Family, d: &Disk, t: &str, n: u32) -> String {
    match fam {
        Family::FreeBsd | Family::DragonFly => match d.table.as_ref().map(|t| t.kind) {
            Some(TableKind::Mbr) => format!("/dev/{t}s{n}"),
            _ => format!("/dev/{t}p{n}"),
        },
        Family::Haiku => super::haiku::target_path(d, t, n),
        Family::Redox | Family::Genode => crate::load::commands::part_path(t, n),
        Family::Illumos => format!("/dev/dsk/{}", super::illumos::slice_name(t, n)),
        Family::NetBsd => match (
            d.table.as_ref().map(|t| t.kind),
            wedge_names(d)
                .into_iter()
                .find(|w| w.part.number == n)
                .and_then(|w| w.name),
        ) {
            (Some(TableKind::Gpt), Some(w)) => format!("NAME={w}"),
            _ => format!("/dev/{t}mbr{n}"),
        },
        _ => format!("/dev/{t}{n}"),
    }
}

/// A GPT entry and the name NetBSD gives its wedge.
struct Wedge<'a> {
    part: &'a crate::load::layout::Part,
    /// Its GPT name, or its GUID when it has none.
    first: Option<String>,
    /// The name it gets; none when it gets no wedge.
    name: Option<String>,
}

/// The names NetBSD gives a GPT disk's wedges (sys/dev/dkwedge/
/// `dkwedge_gpt.c`), in table order: an entry's GPT name, or, for an entry
/// with none, its unique GUID as `uuid_snprintf` prints it (lower case).
/// GPT names needn't be unique, and wedge names must: when an earlier
/// entry of the disk has the name, dk.c's `dkwedge_add` refuses it (EEXIST)
/// and `dkwedge_gpt.c` names the wedge by its GUID instead, or makes none
/// when that is taken too (or the dump has no GUID for it).  Another
/// disk's wedges are `wedge_clashes`'.
fn wedge_names(d: &Disk) -> Vec<Wedge<'_>> {
    let mut parts: Vec<&crate::load::layout::Part> = d.parts.iter().collect();
    parts.sort_by_key(|p| p.number);
    let mut out: Vec<Wedge<'_>> = Vec::new();
    for part in parts {
        let guid = part
            .uuid
            .as_ref()
            .filter(|u| !u.is_empty())
            .map(|u| u.to_ascii_lowercase());
        let first = part.label.clone().or_else(|| guid.clone());
        let taken = |n: &str| out.iter().any(|w| w.name.as_deref() == Some(n));
        let name = match &first {
            Some(n) if taken(n) => guid.filter(|g| g != n && !taken(g)),
            n => n.clone(),
        };
        out.push(Wedge { part, first, name });
    }
    out
}

/// NetBSD's wedge names are the whole system's, not a disk's: dk.c's
/// `dkwedge_add` refuses (EEXIST) a name any wedge of any disk has, and
/// `dkwedge_gpt.c` then names the new wedge by its GUID.  So a wedge of a
/// disk that isn't a target (the source's own disk, still attached) with
/// the name a target's partition is to have would take its place: load's
/// newfs and mount of NAME=that would write to that other disk, and status
/// and readback (`node_path`) read it.  One problem per such wedge.  So is
/// a GPT name two targets' partitions both have: which gets it, and which
/// its GUID, is the order the disks' wedges are made in (and the old
/// wedges a target still has then), which load can't know when it names
/// the nodes; and so is a partition that gets no wedge at all (a
/// duplicate GPT name and no GUID).  So is a listing that gives no answer,
/// asked twice: that isn't "no such wedge".  Nothing for a layout that isn't
/// NetBSD's.  `pairs` are the mapping's (source disk, target disk).
pub fn wedge_clashes(
    layout: &Layout,
    pairs: &[(String, String)],
    sys: &Sys,
) -> Vec<crate::load::codes::Problem> {
    use crate::load::codes::{Problem, ProblemCode};
    if Family::of_layout(&layout.v) != Some(Family::NetBsd) {
        return Vec::new();
    }
    // Each target's partitions by the wedge names they're to have.
    let mut wanted: Vec<(String, String, String, String)> = Vec::new();
    let mut out = Vec::new();
    for (src, tgt) in pairs {
        let Some(d) = layout
            .disk(src)
            .filter(|d| d.table.as_ref().map(|t| t.kind) == Some(TableKind::Gpt))
        else {
            continue;
        };
        let wedges = wedge_names(d);
        for w in &wedges {
            let part = &w.part.name;
            match (&w.name, &w.first) {
                (Some(name), _) => {
                    if let Some((_, otgt, opart, _)) =
                        wanted.iter().find(|o| o.3 == *name && o.1 != *tgt)
                    {
                        let text = format!(
                            "{src} -> /dev/{tgt}: {part}'s wedge is to be named {name}, as {opart}'s on /dev/{otgt} is: NetBSD's wedge names are the whole system's, and which of the two gets the name (and which its GUID) is the order their wedges are made in, so newfs and mount of NAME={name} could write to the other one; give one of them another GPT name (gpt label) on the source, and dump it again, first"
                        );
                        out.push(
                            Problem::new(ProblemCode::WedgeClash, text)
                                .with("disk", src)
                                .with("target", tgt),
                        );
                    }
                    wanted.push((src.clone(), tgt.clone(), part.clone(), name.clone()));
                }
                (None, Some(first)) => {
                    let other = wedges
                        .iter()
                        .find(|o| o.name.as_deref() == Some(first.as_str()))
                        .map_or("another entry", |o| o.part.name.as_str());
                    let why = if w.part.uuid.as_ref().is_some_and(|u| !u.is_empty()) {
                        "its GUID is another's wedge name too"
                    } else {
                        "it has no GUID"
                    };
                    let text = format!(
                        "{src} -> /dev/{tgt}: {part}'s GPT name is {first}, as {other}'s is, and {why}: NetBSD would make no wedge for it, so there'd be nothing for newfs and mount to write it to; give it another GPT name (gpt label) on the source, and dump it again, first"
                    );
                    out.push(
                        Problem::new(ProblemCode::WedgeClash, text)
                            .with("disk", src)
                            .with("target", tgt),
                    );
                }
                (None, None) => {}
            }
        }
    }
    if wanted.is_empty() {
        return out;
    }
    // A listing without an answer, one problem for each target.  Only NetBSD
    // has dkctl: elsewhere there are no wedges.
    let no_answer = |cmd: String, which: &str, way: &str| {
        if !sys.installed("dkctl") {
            return Vec::new();
        }
        let mut on: Vec<(&String, &String)> = wanted.iter().map(|w| (&w.0, &w.1)).collect();
        on.dedup();
        on.into_iter()
            .map(|(src, tgt)| {
                let text = format!(
                    "{src} -> /dev/{tgt}: {cmd}, so {which}, which isn't a target, may have a wedge of the name one of {src}'s partitions is to have: NetBSD's wedge names are the whole system's, so newfs and mount of NAME=that could write to {which}; {way}, first"
                );
                Problem::new(ProblemCode::WedgeClash, text)
                    .with("disk", src)
                    .with("target", tgt)
            })
            .collect::<Vec<_>>()
    };
    // Every disk but the wedges themselves (cgd, raid and vnd disks have
    // wedges too), and but the targets.
    let args = ["-n", "hw.disknames"];
    let names = sys.ask("sysctl", &args).unwrap_or_else(|| {
        out.extend(no_answer(
            no_answer_from("sysctl", &args),
            "another disk",
            "try again, or restart this system",
        ));
        String::new()
    });
    let others = names
        .split(|c: char| c == ',' || c.is_whitespace())
        .map(|w| w.split(':').next().unwrap_or(w))
        .filter(|n| {
            !n.is_empty() && !(n.starts_with("dk") && n[2..].chars().all(|c| c.is_ascii_digit()))
        })
        .filter(|n| !pairs.iter().any(|(_, t)| t == n));
    for disk in others {
        let args = [disk, "listwedges"];
        let list = if !may_have_wedges(disk) {
            sys.run("dkctl", &args)
        } else if let Some(list) = sys.ask("dkctl", &args) {
            Some(list)
        } else {
            if !no_medium(sys, disk) {
                out.extend(no_answer(
                    no_answer_from("dkctl", &args),
                    disk,
                    &format!("{}, or try again", how_to_part_with(disk)),
                ));
            }
            None
        };
        for (dk, name, _) in super::labelled::parse_wedges(&list.unwrap_or_default()) {
            for (src, tgt, part, _) in wanted.iter().filter(|w| w.3 == name) {
                let text = format!(
                    "{src} -> /dev/{tgt}: {part}'s wedge is to be named {name}, and {disk}, which isn't a target, has a wedge of that name ({dk}): NetBSD's wedge names are the whole system's, so newfs and mount of NAME={name} would write to {disk}; {}, or give its partition another GPT name (gpt label), first",
                    how_to_part_with(disk)
                );
                out.push(
                    Problem::new(ProblemCode::WedgeClash, text)
                        .with("disk", src)
                        .with("target", tgt),
                );
            }
        }
    }
    out
}

/// Whether dkctl has to answer for NetBSD's disk NAME: a driver's letters and a
/// unit number, a unit made of others (cgd, ccd, raid, vnd) too, which
/// hw.disknames has only while it is set up.  Not a CD, a floppy or a RAM
/// disk, where dkctl normally fails, nor what never has wedges, where it
/// always does: an LVM volume (dm0, or NetBSD 10's vg0-data), a ZFS volume
/// (tank/vol) and a snapshot (fss0, read-only too).
fn may_have_wedges(name: &str) -> bool {
    let driver = name.trim_end_matches(|c: char| c.is_ascii_digit());
    driver.len() < name.len()
        && !driver.is_empty()
        && driver.bytes().all(|c| c.is_ascii_lowercase())
        && !["cd", "fd", "md", "rd", "dm", "fss"].contains(&driver)
}

/// What to do with NetBSD's disk NAME so that its wedges are gone: a unit made
/// of others can't be unplugged.
fn how_to_part_with(name: &str) -> String {
    let close = [
        ("cgd", "cgdconfig"),
        ("ccd", "ccdconfig"),
        ("raid", "raidctl"),
        ("vnd", "vndconfig"),
    ];
    match close.iter().find(|(driver, _)| is_unit(name, driver)) {
        Some((_, tool)) => format!("close {name} ({tool} -u {name})"),
        None => format!("disconnect {name}"),
    }
}

/// Whether NetBSD's disk NAME is a drive with no medium (a card reader with no
/// card): the drive says so, and opening it fails with ENODEV.  Any other
/// failure can be a disk's that doesn't work: EIO, ENXIO (sd.c's for one whose
/// size can't be read) or no answer in time.
fn no_medium(sys: &Sys, name: &str) -> bool {
    let said = sys.run_code_within("dkctl", &[name, "listwedges"], crate::sys::TIME_LIMIT);
    said.is_ok_and(|(_, err, code)| code != 0 && err.contains("Operation not supported by device"))
}

/// Whether dkctl lists the wedges of `tgt`, which has the GPT of `d`, and one
/// of `d`'s partitions isn't there by its name (`wedge_names`) at its sectors:
/// the kernel can still have the wedges of an older table, and newfs and
/// mount would go to one of those.
pub(crate) fn stale_wedges(d: &Disk, tgt: &str, sys: &Sys) -> bool {
    let said = sys.run("dkctl", &[tgt, "listwedges"]).unwrap_or_default();
    let wedge = |l: &str| {
        let (_, name, at) = super::labelled::parse_wedges(l).pop()?;
        let (_, sectors) = l.rsplit_once(" blocks at ")?.0.rsplit_once(", ")?;
        Some((name, at, sectors.parse::<u64>().ok()?))
    };
    let wedges: Vec<(String, u64, u64)> = said.lines().filter_map(wedge).collect();
    !said.is_empty()
        && wedge_names(d).into_iter().any(|w| {
            w.name
                .is_some_and(|n| !wedges.contains(&(n, w.part.start_lba, w.part.sectors)))
        })
}

/// The node of the disklabel partition `src` of source disk `d` on target
/// disk `t` (NetBSD, OpenBSD: /dev/ld1a, /dev/sd1a).
pub fn label_node(layout: &Layout, d: &Disk, t: &str, src: &str) -> Option<String> {
    let v = layout.device(&d.name)?;
    let p = v
        .get("label_partitions")?
        .as_array()?
        .iter()
        .find(|p| s(p, "name").as_deref() == Some(src))?;
    // DragonFly's disklabel64 is a slice's: vbd1s1d.
    match p.get("slice").and_then(Value::as_u64) {
        Some(n) => Some(format!("/dev/{t}s{n}{}", s(p, "letter")?)),
        None => Some(format!("/dev/{t}{}", s(p, "letter")?)),
    }
}

/// A disk's size here (NetBSD, OpenBSD): disklabel's total sectors.
fn labelled_size(sys: &Sys, disk: &str) -> Option<(u64, u64)> {
    let l = super::bsdlabel::parse(&sys.run_any("disklabel", &[disk])?);
    (l.total_sectors > 0).then_some((
        l.total_sectors * l.bytes_per_sector.max(512),
        l.bytes_per_sector.max(512),
    ))
}

fn s(v: &Value, k: &str) -> Option<String> {
    v.get(k).and_then(Value::as_str).map(str::to_string)
}

/// The rescue stick's config partition's FAT label (stick-config.md), as
/// load/target.rs has it for Linux: a disk with it is the stick.
const STICK_CONFIG_LABEL: &str = "BACKOTTER";

/// A `DragonFly` slice's disklabel64 name (its `d_packname`), read off the
/// slice: what devfs shows as /dev/part-by-label/NAME.LETTER.
fn label64_name(slice: &dyn crate::bytes::ByteSource) -> Option<String> {
    super::dfly::label64_sectors(slice)
        .find_map(|b| crate::bytes::label(crate::bytes::sub(&b, 72, 64)))
}

/// OpenBSD's disklabel prototype PROTO (the source's disklabel, SRC_C
/// sectors in its raw partition c) made to fit a bigger TGT before
/// `disklabel -R`: where TGT's own sector count (disklabel's, read at run
/// time) is more than SRC_C, the prototype's "total sectors" and c's size
/// become that count, every other line as the source's; otherwise it stays
/// as it is.  OpenBSD's setdisklabel() refuses (EBUSY, "DIOCWDINFO: Device
/// busy") a label that moves or shrinks an open partition, and disklabel
/// itself holds c open (/dev/rsdNc), which covers the whole disk: on a
/// bigger target the source's c shrank it, and every such write failed.
/// The kernel writes the disk's own total sectors whatever the prototype
/// says (tried on openbsd8 8.0, 2026-12-21: a prototype with the source's
/// total and the target's c left 35022848, the target's, on the disk).  A
/// target no bigger than SRC_C gets the prototype it always got, so what a
/// restore writes there is unchanged.
fn openbsd_whole_disk(tgt: &str, proto: &str, src_c: u64) -> Cmd {
    let (qtgt, qp, qn) = (q(tgt), q(proto), q(&format!("{proto}.fit")));
    Cmd::new(&[
        "sh",
        "-c",
        &format!(
            "n=$(disklabel {qtgt} | awk '/^total sectors:/ {{ print $3 }}'); \
             case $n in ''|*[!0-9]*) echo \"disklabel {tgt}: no total sectors\" >&2; exit 1;; esac; \
             [ \"$n\" -gt {src_c} ] || exit 0; \
             sed -e \"s/^total sectors:.*/total sectors: $n/\" -e \"s/^\\( *c: *\\)[0-9][0-9]*/\\1$n/\" {qp} > {qn} && mv {qn} {qp}"
        ),
    ])
}

/// A partition's MBR type ("0xa5"), when it is an MBR's.
fn mbr_type(f: &Found) -> Option<&str> {
    f.field("type")
}

/// The whole disks here, as the system lists them (no table read yet):
/// scan's, and `bko-holt stick`'s (stick.rs).
pub fn raw_disks(sys: &Sys, fam: Family) -> Vec<RawDisk> {
    match fam {
        Family::FreeBsd => freebsd::disks(sys),
        Family::DragonFly => super::dfly::disks(sys),
        Family::Haiku => super::haiku::disks(sys),
        Family::Illumos => super::illumos::disks(sys),
        // Rebuilt from Linux: scan is Linux's (target.rs).
        Family::Redox | Family::Genode => Vec::new(),
        Family::NetBsd | Family::OpenBsd => super::labelled::disk_names(
            fam,
            &sys.ask("sysctl", &["-n", "hw.disknames"])
                .unwrap_or_default(),
        )
        .into_iter()
        .filter_map(|(n, duid)| {
            let (size, sector) = labelled_size(sys, &n)?;
            Some(RawDisk {
                path: format!("/dev/r{n}{}", super::labelled::raw_letter(fam)),
                name: n,
                size,
                sector,
                model: None,
                serial: duid,
            })
        })
        .collect(),
    }
}

/// What stands on the disks here beyond their own partitions, for scan's
/// in-use checks (RT14 review): OpenBSD's softraid volumes (`bioctl
/// softraid0`: a volume on its chunks and its key disk), NetBSD's cgd and
/// RAIDframe units (`cgdconfig -l`, `raidctl -s`: a unit, its partitions
/// and its wedges, on its device or its components), and FreeBSD's GEOM
/// providers with the whole disks under them (`kern.geom.conftxt`: GPT and
/// disk-id labels, GELI, gmirror, graid).  None of these is a disk's own
/// partition, so a mount of one names no disk scan reads.
#[derive(Default)]
struct Stacked {
    /// (a unit's names, the devices it stands on).
    units: Vec<(Vec<String>, Vec<String>)>,
    /// (a GEOM provider, the whole disks under it).
    geom: Vec<(String, Vec<String>)>,
    /// The first of these listings that gives no answer.
    no_answer: Option<String>,
}

impl Stacked {
    fn read(sys: &Sys, fam: Family) -> Self {
        let no_answer = std::cell::OnceCell::new();
        let run = |p: &str, a: &[&str]| {
            let out = sys.ask(p, a);
            if out.is_none() && sys.installed(p) {
                no_answer.get_or_init(|| no_answer_from(p, a));
            }
            out.unwrap_or_default()
        };
        let wedges = |u: &str| -> Vec<String> {
            super::labelled::parse_wedges(&run("dkctl", &[u, "listwedges"]))
                .into_iter()
                .map(|(dk, _, _)| dk)
                .collect()
        };
        let mut units = Vec::new();
        let mut geom = Vec::new();
        match fam {
            Family::OpenBsd => {
                for v in super::softraid::parse_bioctl(&run("bioctl", &["softraid0"])) {
                    let under = v.chunks.iter().chain(&v.key_disk).cloned().collect();
                    units.push((vec![v.device], under));
                }
            }
            Family::NetBsd => {
                // "cgd0: dk3" (cgdconfig.c's show_cgd), "cgd1: not in use".
                for l in run("cgdconfig", &["-l"]).lines() {
                    let Some((u, rest)) = l.split_once(':') else {
                        continue;
                    };
                    let u = u.trim();
                    let Some(dev) = rest
                        .split_whitespace()
                        .next()
                        .filter(|w| *w != "not" && *w != "dev")
                    else {
                        continue;
                    };
                    if !is_unit(u, "cgd") {
                        continue;
                    }
                    let mut names = vec![u.to_string()];
                    names.extend(wedges(u));
                    units.push((names, vec![dev.to_string()]));
                }
                let names = run("sysctl", &["-n", "hw.disknames"]);
                for u in names
                    .split(|c: char| c == ',' || c.is_whitespace())
                    .map(|w| w.split(':').next().unwrap_or(w))
                    .filter(|w| is_unit(w, "raid"))
                {
                    let under = raid_components(&run("raidctl", &["-s", u]));
                    if under.is_empty() {
                        continue;
                    }
                    let mut names = vec![u.to_string()];
                    names.extend(wedges(u));
                    units.push((names, under));
                }
            }
            Family::FreeBsd => {
                geom = freebsd::geom_disks(&run("sysctl", &["-n", "kern.geom.conftxt"]));
            }
            _ => {}
        }
        Self {
            units,
            geom,
            no_answer: no_answer.into_inner(),
        }
    }

    /// Whether the device SPEC (a /dev path) stands on the disk DISK, whose
    /// own names MINE takes, through what's stacked on it, at any depth (a
    /// cgd on a RAIDframe unit's partition on wedges).  A spec that isn't a
    /// /dev path (a ZFS dataset) stands on nothing here.
    fn on(&self, disk: &str, mine: &dyn Fn(&str) -> bool, spec: &str) -> bool {
        let Some(first) = spec.strip_prefix("/dev/") else {
            return false;
        };
        let mut todo = vec![first.to_string()];
        let mut seen: Vec<String> = Vec::new();
        while let Some(n) = todo.pop() {
            if seen.contains(&n) {
                continue;
            }
            if mine(&n)
                || self
                    .geom
                    .iter()
                    .any(|(p, ds)| *p == n && ds.iter().any(|d| d == disk))
            {
                return true;
            }
            for (names, under) in &self.units {
                if names.iter().any(|u| unit_part(u, &n)) {
                    todo.extend(
                        under
                            .iter()
                            .map(|l| l.strip_prefix("/dev/").unwrap_or(l).to_string()),
                    );
                }
            }
            seen.push(n);
        }
        false
    }
}

/// `TargetDisk::use_unknown` for the listing PROG ARGS.
fn no_answer_from(prog: &str, args: &[&str]) -> String {
    format!("`{prog} {}` gives no answer", args.join(" "))
}

/// Whether the /dev path SPEC names a memory disk or a file (md0, rd0a,
/// vnd0a, vn0), or a CD (cd0a): no disk here holds it.
fn no_disks_own(spec: &str) -> bool {
    let n = spec.strip_prefix("/dev/").unwrap_or(spec);
    ["md", "rd", "vnd", "vn", "cd"].iter().any(|p| {
        n.strip_prefix(p)
            .is_some_and(|r| r.starts_with(|c: char| c.is_ascii_digit()))
    })
}

/// Whether W is the unit PREFIX followed by its number (cgd0, raid1).
fn is_unit(w: &str, prefix: &str) -> bool {
    w.strip_prefix(prefix)
        .is_some_and(|n| !n.is_empty() && n.bytes().all(|c| c.is_ascii_digit()))
}

/// Whether N is the unit U or one of its disklabel partitions (sd2, sd2a).
fn unit_part(u: &str, n: &str) -> bool {
    n.strip_prefix(u).is_some_and(|rest| {
        rest.is_empty() || (rest.len() == 1 && rest.bytes().all(|c| c.is_ascii_lowercase()))
    })
}

/// A RAIDframe unit's components, as `raidctl -s` lists them: the
/// indented "/dev/wd0e: optimal" lines (spares too).  A failed component
/// it names "component0: failed" stands on nothing.
fn raid_components(text: &str) -> Vec<String> {
    text.lines()
        .filter(|l| l.starts_with(char::is_whitespace))
        .filter_map(|l| l.split_whitespace().next())
        .filter_map(|w| w.strip_suffix(':'))
        .filter(|w| w.starts_with("/dev/"))
        .map(str::to_string)
        .collect()
}

/// The device name a /dev symlink stands for: `DragonFly`'s
/// /dev/serno/SERIAL.s1d is a link to da1s1d (devfs links are one level,
/// into /dev).  None for what isn't a link (FreeBSD's GEOM labels are
/// device nodes, not links: `Stacked`).
fn link_name(sys: &Sys, spec: &str) -> Option<String> {
    if !spec.starts_with("/dev/") {
        return None;
    }
    std::fs::read_link(sys.p(spec))
        .ok()?
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
}

/// The disks here, read as `dump` reads them, for load's checks.
pub fn scan(sys: &Sys, fam: Family, opts: &Options, ours: &[String]) -> System {
    let raw = raw_disks(sys, fam);
    // (Each listing of what is in use, asked twice: no answer isn't "none".)
    let mount_list: Vec<mounts::FstabEntry> = match fam {
        Family::Illumos => {
            super::illumos::parse_mnttab(&sys.read("/etc/mnttab").unwrap_or_default())
                .into_iter()
                .map(|(spec, file, vfstype, options)| mounts::FstabEntry {
                    spec,
                    file,
                    vfstype,
                    options,
                    freq: 0,
                    passno: 0,
                })
                .collect()
        }
        Family::Haiku => super::haiku::parse_df_wrapped(&sys.ask("df", &[]).unwrap_or_default())
            .into_iter()
            .map(|(file, vfstype, spec)| mounts::FstabEntry {
                spec,
                file,
                vfstype,
                options: String::new(),
                freq: 0,
                passno: 0,
            })
            .collect(),
        Family::NetBsd | Family::OpenBsd => sys
            .ask("mount", &[])
            .unwrap_or_default()
            .lines()
            .filter_map(super::bsdlabel::parse_mount_line)
            .map(|(spec, file, vfstype, options)| mounts::FstabEntry {
                spec,
                file,
                vfstype,
                options,
                freq: 0,
                passno: 0,
            })
            .collect(),
        _ => sys
            .ask("mount", &["-p"])
            .map(|t| mounts::parse_mount_p(&t))
            .unwrap_or_default(),
    };
    // Something is always mounted at / (Haiku lists its /boot).
    let root = if fam == Family::Haiku { "/boot" } else { "/" };
    let no_mounts = (!mount_list.iter().any(|m| m.file == root)).then(|| {
        let what = match fam {
            Family::Illumos => "/etc/mnttab",
            Family::Haiku => "`df`",
            Family::NetBsd | Family::OpenBsd => "`mount`",
            _ => "`mount -p`",
        };
        format!("{what} doesn't say what is mounted at {root}")
    });
    let mounts: Vec<Mount> = mount_list
        .iter()
        .map(|m| Mount {
            target: m.file.clone(),
            source: m.spec.clone(),
            fstype: m.vfstype.clone(),
            options: m.options.clone(),
            ..Mount::default()
        })
        .collect();
    let swapctl = super::swapctl(fam, sys);
    let tool = if fam == Family::Illumos {
        "swap"
    } else {
        "swapctl"
    };
    let no_swaps =
        (swapctl.is_none() && sys.installed(tool)).then(|| no_answer_from(tool, &["-l"]));
    let swaps: Vec<String> = swapctl
        .unwrap_or_default()
        .lines()
        .skip(1)
        .filter_map(|l| l.split_whitespace().next().map(str::to_string))
        .collect();
    let (pools, mut no_pools) = match target::imported_pools(Some(fam), sys) {
        Ok(p) => (p, None),
        Err(why) => (Vec::new(), Some(why)),
    };
    // The pools' vdevs as `zpool status -P` names them: a FreeBSD GEOM
    // label (/dev/gpt/LABEL) is a device node, not a link, so the pools'
    // own resolved names lose it ("LABEL").
    let mut pool_paths = Vec::new();
    if !pools.is_empty() {
        match sys.ask("zpool", &["status", "-P"]) {
            Some(t) => pool_paths = target::parse_zpool_status(&t),
            None => no_pools = Some(no_answer_from("zpool", &["status", "-P"])),
        }
    }
    let mut stacked = Stacked::read(sys, fam);
    let mut no_listing = stacked.no_answer.take();
    // The mounted devices and swap that a disk here holds.
    let mut placed: Vec<String> = Vec::new();
    let mut seen: Vec<(RawDisk, Vec<Found>, Vec<(String, String)>)> = Vec::new();
    let mut tables = Vec::new();
    let mut whole = Vec::new();
    let mut unread = Vec::new();
    // What a mount's device may name inside a slice, beyond the disk's own
    // partitions: FreeBSD's bsdlabel partitions (vtbd0s2a), for resolve.
    let mut inner: Vec<Vec<Found>> = Vec::new();
    for d in raw {
        // (`TargetDisk::unread`; a drive with no medium holds nothing.)
        let mut why = None;
        let (table, found, labels, w, x) = match try_open(sys, &d) {
            Some(Ok(src)) => {
                let name = d.name.clone();
                let (t, f) = read_disk(&src, &d, &|n, t| match fam {
                    Family::FreeBsd => freebsd::part_name(&name, n, t),
                    Family::DragonFly => format!("{name}s{n}"),
                    Family::Haiku => super::haiku::part_name(&d, n, t),
                    Family::Illumos => super::illumos::slice_name(&name, n),
                    _ => format!("{name}:{n}"),
                });
                let part = |p: &Found| crate::bytes::OffsetSource {
                    inner: &src,
                    start: p.start,
                    len: p.size,
                };
                let mut labels: Vec<(String, String)> = f
                    .iter()
                    .filter_map(|p| super::glabel(&part(p)).map(|l| (p.name.clone(), l)))
                    .collect();
                let mut x = Vec::new();
                for p in &f {
                    match (fam, mbr_type(p)) {
                        // FreeBSD's rescue image: / is the "a" of slice 2's bsdlabel.
                        (Family::FreeBsd, Some("0xa5")) => {
                            for (letter, start, len) in freebsd::bsdlabel_parts(&part(p)) {
                                let contents =
                                    crate::probe::probe_all(&crate::bytes::OffsetSource {
                                        inner: &src,
                                        start: p.start + start,
                                        len,
                                    });
                                x.push(Found {
                                    name: format!("{}{letter}", p.name),
                                    number: p.number,
                                    start: p.start + start,
                                    size: len,
                                    json: crate::json::Obj::new(),
                                    contents,
                                });
                            }
                        }
                        // DragonFly's: / is part-by-label/NAME.a, NAME slice 2's disklabel64's.
                        (Family::DragonFly, Some("0x6c")) => {
                            labels.extend(label64_name(&part(p)).map(|l| (p.name.clone(), l)));
                        }
                        _ => {}
                    }
                }
                let w = if t.is_none() {
                    crate::probe::probe_all(&src)
                } else {
                    Vec::new()
                };
                why = src.read_error();
                (t, f, labels, w, x)
            }
            other => {
                if let Some(Err(e)) = other {
                    why = Some(format!("can't be opened ({e})"));
                }
                (None, Vec::new(), Vec::new(), Vec::new(), Vec::new())
            }
        };
        let why = why.filter(|_| d.size > 0);
        unread.push(why.map(|w| format!("{} {w}", d.name)));
        tables.push(table);
        whole.push(w);
        inner.push(x);
        seen.push((d, found, labels));
    }
    let rseen: Vec<(RawDisk, Vec<Found>, Vec<(String, String)>)> = seen
        .iter()
        .zip(&inner)
        .map(|((d, f, l), x)| (d.clone(), f.iter().chain(x).cloned().collect(), l.clone()))
        .collect();
    let mut disks = Vec::new();
    for (i, (d, found, _)) in seen.iter().enumerate() {
        let b = BlockDev {
            name: d.name.clone(),
            kind: Kind::Disk,
            size_bytes: d.size,
            logical_block_size: d.sector,
            physical_block_size: d.sector,
            model: d.model.clone(),
            serial: d.serial.clone(),
            ..BlockDev::default()
        };
        let parts: Vec<BlockDev> = found
            .iter()
            .map(|f| BlockDev {
                name: f.name.clone(),
                kind: Kind::Partition,
                size_bytes: f.size,
                parent: Some(d.name.clone()),
                partition_number: Some(f.number),
                start_sectors: Some(f.start / 512),
                ..BlockDev::default()
            })
            .collect();
        let mut signatures = Vec::new();
        let mut uuids = Vec::new();
        let named = found
            .iter()
            .map(|f| (f.name.clone(), &f.contents))
            .chain(std::iter::once((d.name.clone(), &whole[i])));
        for (n, cs) in named {
            for c in cs {
                signatures.push(format!(
                    "{n}: {}{}{}",
                    c.kind,
                    c.uuid
                        .as_ref()
                        .map(|u| format!(" UUID={u}"))
                        .unwrap_or_default(),
                    c.label
                        .as_ref()
                        .map(|l| format!(" LABEL={l}"))
                        .unwrap_or_default()
                ));
                if let Some(u) = &c.uuid {
                    uuids.push(u.to_ascii_lowercase());
                }
            }
        }
        // NetBSD GPT partitions attach as dkN wedges not prefixed with the
        // parent disk's name: list them via dkctl so holds_root and in_use
        // account for mounted GPT filesystems, ZFS vdevs, and swap.
        let wedges: Vec<String> = if fam == Family::NetBsd {
            let args = [d.name.as_str(), "listwedges"];
            let list = sys.ask("dkctl", &args);
            if list.is_none() && sys.installed("dkctl") {
                no_listing.get_or_insert_with(|| no_answer_from("dkctl", &args));
            }
            super::labelled::parse_wedges(&list.unwrap_or_default())
                .into_iter()
                .map(|(dk, _, _)| dk)
                .collect()
        } else {
            Vec::new()
        };
        let mine = |n: &str| {
            n == d.name
                || found.iter().any(|f| f.name == n)
                || wedges.iter().any(|w| w == n)
                || (n.starts_with(&d.name)
                    && n[d.name.len()..].starts_with(|c: char| !c.is_ascii_digit()))
        };
        // Where GEOM (FreeBSD) lists the device, that alone says whether it is
        // on this disk: two disks can have a partition of the same label, and
        // /dev/gpt/LABEL is one's.
        let listed = |spec: &str| {
            let n = spec.strip_prefix("/dev/")?;
            let (_, on) = stacked.geom.iter().find(|(p, _)| *p == n)?;
            Some(on.contains(&d.name))
        };
        // A /dev path on this disk through what's stacked on it (`Stacked`),
        // a GEOM label or GELI provider of one of its partitions (a pool's
        // vdev), or a link to one of its names (DragonFly's /dev/serno/).
        let deep = |spec: &str| {
            if let Some(here) = listed(spec) {
                return here;
            }
            stacked.on(&d.name, &mine, spec)
                || (spec.starts_with("/dev/")
                    && freebsd::resolve(spec, &rseen).is_some_and(|p| mine(&p)))
                || link_name(sys, spec).is_some_and(|n| mine(&n))
        };
        let mut in_use = Vec::new();
        let mut holds_root = false;
        let mut mounted = Vec::new();
        for (spec, m) in &mount_list
            .iter()
            .map(|m| {
                let spec = m.spec.clone();
                // DragonFly's HAMMER2 PFS (vbd0s1d@ROOT) is its device's; Haiku
                // boots from the volume at /boot.
                let mut m = m.clone();
                if let Some((dev, _)) = m.spec.split_once('@') {
                    m.spec = dev.to_string();
                }
                if fam == Family::Haiku && m.file == "/boot" {
                    m.file = "/".into();
                }
                (spec, m)
            })
            .collect::<Vec<_>>()
        {
            let haiku = (fam == Family::Haiku)
                .then(|| {
                    m.spec
                        .rsplit_once('/')
                        .map(|(dir, i)| format!("{}_{i}", super::haiku::name_of(dir)))
                })
                .flatten();
            let dev = haiku
                .or_else(|| freebsd::resolve(&m.spec, &rseen))
                .or_else(|| {
                    m.spec
                        .strip_prefix("/dev/dsk/")
                        .or_else(|| m.spec.strip_prefix("/dev/"))
                        .map(str::to_string)
                })
                .or_else(|| {
                    (!m.spec.contains('/') && m.spec.starts_with(&d.name)).then(|| m.spec.clone())
                });
            let Some(dev) = dev
                .filter(|x| mine(x) && listed(&m.spec) != Some(false))
                .or_else(|| deep(&m.spec).then(|| m.spec.trim_start_matches("/dev/").to_string()))
            else {
                continue;
            };
            placed.push(m.spec.clone());
            mounted.push((spec.clone(), m.file.clone()));
            if m.file == "/" {
                holds_root = true;
            }
            if !(m.file == opts.target || m.file.starts_with(&format!("{}/", opts.target))) {
                in_use.push(format!("{dev} is mounted at {}", m.file));
            }
        }
        for sw in &swaps {
            if let Some(dev) = freebsd::resolve(sw, &rseen)
                .or_else(|| {
                    sw.strip_prefix("/dev/dsk/")
                        .or_else(|| sw.strip_prefix("/dev/"))
                        .map(str::to_string)
                })
                .filter(|x| mine(x) && listed(sw) != Some(false))
                .or_else(|| deep(sw).then(|| sw.trim_start_matches("/dev/").to_string()))
            {
                placed.push(sw.clone());
                in_use.push(format!("{dev} is in use as swap"));
            }
        }
        let vdev_here = |p: &target::ImportedPool| {
            p.devices.iter().any(|x| mine(x))
                || pool_paths
                    .iter()
                    .filter(|(n, _)| *n == p.name)
                    .flat_map(|(_, v)| v)
                    .any(|x| deep(x))
        };
        let vdev = |x: &&String| deep(x) || x.strip_prefix("/dev/").is_some_and(&mine);
        let vdevs = pool_paths.iter().flat_map(|(_, v)| v);
        placed.extend(vdevs.filter(vdev).cloned());
        for p in pools.iter().filter(|p| vdev_here(p)) {
            if !p.is_ours(ours, &opts.target) {
                in_use.push(format!(
                    "{} is a vdev of the imported pool {}",
                    d.name, p.name
                ));
            }
            let datasets = mount_list.iter().filter(|m| {
                m.vfstype == "zfs" && m.spec.split('/').next() == Some(p.name.as_str())
            });
            for m in datasets {
                if m.file == "/" {
                    holds_root = true;
                }
                mounted.push((m.spec.clone(), m.file.clone()));
            }
        }
        // The stick: its config partition's label, on every system (illumos'
        // root is a RAM disk, so nothing mounted names the stick there).
        let boot_medium = found
            .iter()
            .chain(&inner[i])
            .flat_map(|f| f.contents.iter())
            .chain(whole[i].iter())
            .any(|c| c.label.as_deref() == Some(STICK_CONFIG_LABEL));
        // Nothing here is let go of with --erase (release.rs is Linux's).
        let hard_use = in_use.clone();
        disks.push(TargetDisk {
            b,
            parts,
            table: tables[i].clone(),
            signatures,
            uuids,
            in_use,
            hard_use,
            boot_medium,
            holds_root,
            use_unknown: None,
            unread: unread[i].clone(),
            mounted,
        });
    }
    // A listing of what stands on what that gives no answer matters where
    // something in use is on no disk above: any of them may hold it.
    let mut used = mount_list
        .iter()
        .filter_map(|m| m.spec.split('@').next())
        .chain(swaps.iter().map(String::as_str))
        .chain(pool_paths.iter().flat_map(|(_, v)| v).map(String::as_str));
    let adrift =
        used.any(|s| s.starts_with("/dev/") && !no_disks_own(s) && !placed.iter().any(|p| p == s));
    let every = no_mounts
        .or(no_swaps)
        .or_else(|| no_listing.clone().filter(|_| adrift));
    // OpenBSD's softraid volumes are disks here themselves, so the disks
    // under them are told by their chunks.
    let chunk = |d: &str| {
        let label = sys.ask_any("disklabel", &[d]).unwrap_or_default();
        let parts = super::bsdlabel::parse(&label).parts;
        parts.iter().any(|p| p.fstype == "RAID")
    };
    let no_volumes = no_listing.filter(|_| fam == Family::OpenBsd);
    for (i, t) in disks.iter_mut().enumerate() {
        let mut on = seen[i].1.iter().chain(&inner[i]);
        let vdev = t.unread.is_some()
            || on.any(|f| f.contents.iter().any(|c| target::may_hold_vdev(&c.kind)))
            || whole[i].iter().any(|c| target::may_hold_vdev(&c.kind));
        t.use_unknown = every
            .clone()
            .or_else(|| no_pools.clone().filter(|_| vdev))
            .or_else(|| no_volumes.clone().filter(|_| chunk(&t.b.name)));
    }
    System {
        disks,
        mounts,
        pools,
        pvs: vec![],
        devs: vec![],
        swaps: vec![],
    }
}

/// The sector size the device `src`'s filesystem goes on counts in, `rec`
/// being that device's record (`Layout::device`): a GELI provider's own
/// (`geli init -s`, kept in its record as `sectorsize`), else the logical
/// sector size of the disk whose partition it is.  512 where the dump
/// doesn't say (a disklabel partition), which leaves the source's own
/// numbers as they are.
pub(super) fn newfs_sector(layout: &Layout, src: &str, rec: &Value) -> u64 {
    if let Some(n) = rec.get("sectorsize").and_then(Value::as_u64) {
        return n.max(512);
    }
    layout
        .disks
        .iter()
        .find(|d| d.name == src || d.parts.iter().any(|p| p.name == src))
        .map_or(512, |d| d.sector_size.max(512))
}

/// Validates a `dumpfs -m` / `labelled` `newfs` command from a layout JSON:
/// must invoke `newfs` with known UFS/FFS option flags and end with a single
/// `DEVICE` placeholder, never an empty command, another binary, `-N`, or an
/// extra positional device.
fn valid_newfs_words(raw: &[&str]) -> bool {
    if raw.len() < 2 || raw[0] != "newfs" || raw.last() != Some(&"DEVICE") {
        return false;
    }
    let args = &raw[1..raw.len() - 1];
    let mut i = 0;
    while i < args.len() {
        let w = args[i];
        if w == "DEVICE" || w.contains('\0') {
            return false;
        }
        match w {
            "-E" | "-J" | "-j" | "-l" | "-t" | "-U" | "-X" => i += 1,
            "-n" => {
                if args.get(i + 1).is_some_and(|v| v.parse::<u64>().is_ok()) {
                    i += 2;
                } else {
                    i += 1;
                }
            }
            "-O" => {
                if !args
                    .get(i + 1)
                    .is_some_and(|v| matches!(*v, "0" | "1" | "2" | "2ea"))
                {
                    return false;
                }
                i += 2;
            }
            "-o" => {
                if !args
                    .get(i + 1)
                    .is_some_and(|v| matches!(*v, "time" | "space"))
                {
                    return false;
                }
                i += 2;
            }
            "-L" => {
                if !args
                    .get(i + 1)
                    .is_some_and(|v| !v.is_empty() && *v != "DEVICE" && !v.contains('\0'))
                {
                    return false;
                }
                i += 2;
            }
            "-a" | "-b" | "-c" | "-d" | "-e" | "-f" | "-g" | "-h" | "-i" | "-k" | "-m" | "-p"
            | "-r" | "-s" | "-S" | "-v" => {
                if args.get(i + 1).is_none_or(|v| v.parse::<u64>().is_err()) {
                    return false;
                }
                i += 2;
            }
            _ => return false,
        }
    }
    true
}

/// `dumpfs -m`'s `-s`, which is in `DEV_BSIZE` (512-byte) units, made the
/// count of `sector`-byte sectors FreeBSD's `newfs` reads it as (newfs asks
/// the device for its sector size and counts in those).  On a device with
/// larger sectors -- a GELI provider made with `geli init -s 4096`, a 4Kn
/// disk -- the source's number names the same bytes but `sector`/512 times
/// too many sectors, and newfs refuses it ("maximum file system size is
/// ...").  A size that isn't a whole number of sectors is rounded down:
/// newfs must not be given more than the device holds.  `words` is the
/// command, changed in place; the answer is what to say in the Cmd's `why`,
/// and None where there was nothing to change.
fn newfs_size_in_sectors(words: &mut [String], sector: u64) -> Option<String> {
    if sector <= 512 {
        return None;
    }
    let i = words.iter().position(|w| w == "-s")?;
    let blocks: u64 = words.get(i + 1)?.parse().ok()?;
    let per = sector / 512;
    let sectors = blocks / per;
    words[i + 1] = sectors.to_string();
    let mut why = format!(
        "dumpfs's -s {blocks} is in 512-byte units, and newfs counts this device's {sector}-byte sectors: -s {sectors}"
    );
    if blocks % per != 0 {
        why += &format!(
            ", rounded down ({blocks} of them isn't a whole number of {sector}-byte sectors, and newfs must not be given more than the device holds)"
        );
    }
    Some(why)
}

/// For write-table's why: the ESPs of D the dump kept as their bytes
/// (`esp_image`), which it writes whole, zeros first (write-table's
/// `zero_spans`); empty when there are none.
fn imaged_esps(layout: &Layout, d: &Disk) -> String {
    let names: Vec<&str> = d
        .parts
        .iter()
        .filter(|p| {
            layout
                .device(&p.name)
                .is_some_and(|v| v.get("esp_image").is_some())
        })
        .map(|p| p.name.as_str())
        .collect();
    if names.is_empty() {
        return String::new();
    }
    // A dump since 2026-12-18 keeps only a FAT's metadata and allocated
    // clusters (other::esp_image); an older one, and anything not FAT,
    // the whole partition.
    let fat = d.parts.iter().any(|p| {
        layout.device(&p.name).is_some_and(|v| {
            v.get("esp_image").is_some()
                && v.at(&["esp_image_format", "kind"]).and_then(Value::as_str) == Some("fat")
        })
    });
    format!(
        ", and the ESP {} as the source's bytes (zeroed whole, then its non-zero runs{})",
        names.join(", "),
        if fat {
            " in its FAT's metadata and allocated clusters: free clusters stay zeros"
        } else {
            ""
        }
    )
}

/// --erase on FreeBSD's disk TGT: its table, and its first and last 1 MiB.
fn freebsd_erase(tgt: &str) -> Cmd {
    let dev = format!("/dev/{tgt}");
    let (qtgt, qdev) = (q(tgt), q(&dev));
    Cmd::new(&["sh", "-c", &format!("gpart destroy -F {qtgt} 2>/dev/null; dd if=/dev/zero of={qdev} bs=1m count=1 2>/dev/null; set -- $(diskinfo {qdev}); dd if=/dev/zero of={qdev} bs=$2 seek=$(($4 - 1048576 / $2)) count=$((1048576 / $2)) 2>/dev/null; true")])
        .why(format!("--erase {dev}: its old table, and its last 1 MiB (a GPT's backup, the metadata of GELI and gmirror, a ZFS pool's end labels)"))
        .may_lack(&["gpart"])
}

impl Builder<'_> {
    /// The table, written by bko-holt itself from the dump (GUIDs, names
    /// and attributes exactly), with the boot code the source's MBR and
    /// boot partitions held; then GEOM labels.
    pub(crate) fn other_partition(&mut self, fam: Family) -> Vec<Cmd> {
        let exe = std::env::current_exe()
            .map_or_else(|_| "bko-holt".into(), |p| p.to_string_lossy().into_owned());
        let mut out = Vec::new();
        for (src, tgt) in self.names.mapping.pairs.clone() {
            let Some(d) = self.layout.disk(&src).cloned() else {
                continue;
            };
            let dev = format!("/dev/{tgt}");
            // The words the sh -c scripts below take, quoted (a word with
            // nothing to quote stays bare).
            let (qtgt, qdev) = (q(&tgt), q(&dev));
            let erased = self.names.mapping.erased.contains(&tgt)
                || self.opts.erase.iter().any(|e| e == &dev || e == &tgt);
            if d.table.is_none() {
                // Its file system or GELI provider goes over the start only:
                // an old pool's labels or a GPT's backup would stay at the end.
                if erased && fam == Family::FreeBsd {
                    out.push(freebsd_erase(&tgt));
                }
                out.push(Cmd::note(format!(
                    "{src} has no partition table: its content goes on {dev} itself"
                )));
                continue;
            }
            if erased || fam.on_linux() {
                match fam {
                    Family::Redox | Family::Genode => out.push(Cmd::new(&["wipefs", "--all", &dev]).why(format!("{src} -> {dev}: clear the old table and signatures"))),
                    Family::FreeBsd => out.push(freebsd_erase(&tgt)),
                    Family::DragonFly => out.push(Cmd::new(&["sh", "-c", &format!("dd if=/dev/zero of={qdev} bs=1m count=1 2>/dev/null; true")]).why(format!("--erase {dev}: its old table"))),
                    Family::Illumos => out.push(Cmd::new(&["sh", "-c", &format!("dd if=/dev/zero of={} bs=1048576 count=1 2>/dev/null; true", q(&format!("/dev/rdsk/{tgt}p0")))]).why(format!("--erase {tgt}: its old label"))),
                    Family::Haiku => {
                        let raw = format!("{}/raw", super::haiku::dir_of(&tgt));
                        out.push(Cmd::new(&["sh", "-c", &format!("dd if=/dev/zero of={} bs=1048576 count=1 2>/dev/null; true", q(&raw))]).why(format!("--erase {raw}: its old table")));
                    }
                    Family::NetBsd | Family::OpenBsd => {
                        let raw = format!("/dev/r{tgt}{}", super::labelled::raw_letter(fam));
                        if fam == Family::NetBsd {
                            out.push(Cmd::new(&["sh", "-c", &format!("dkctl {qtgt} listwedges 2>/dev/null | sed -n 's/^\\(dk[0-9]*\\):.*/\\1/p' | while read -r w; do dkctl {qtgt} delwedge $w; done; true")]).why(format!("--erase {dev}: its wedges")).may_lack(&["dkctl"]));
                        }
                        out.push(Cmd::new(&["sh", "-c", &format!("dd if=/dev/zero of={} bs=1m count=1 2>/dev/null; true", q(&raw))]).why(format!("--erase {dev}: its old table and label")));
                    }
                }
            }
            // What an earlier system had where the new partitions go would
            // show on them again: an old pool's labels, which newfs leaves,
            // read as ZFS after format, and the restore stopped there, with
            // the disk erased; GELI's metadata would ask for a passphrase.
            if fam == Family::FreeBsd {
                out.extend(crate::load::commands::zero_parts(&d, &dev));
            }
            let (node, size) = match fam {
                Family::Redox | Family::Genode => {
                    (dev.clone(), format!("$(blockdev --getsize64 {qdev})"))
                }
                Family::Haiku => (
                    format!("{}/raw", super::haiku::dir_of(&tgt)),
                    "auto".to_string(),
                ),
                Family::Illumos => (format!("/dev/rdsk/{tgt}p0"), "auto".to_string()),
                Family::DragonFly => (
                    dev.clone(),
                    format!(
                        "$(printf %d 0x$(diskinfo {qdev} | sed -n 's/.*size=0x\\([0-9a-fA-F]*\\).*/\\1/p'))"
                    ),
                ),
                Family::NetBsd | Family::OpenBsd => {
                    let raw = format!("/dev/r{tgt}{}", super::labelled::raw_letter(fam));
                    let size = format!(
                        "$(disklabel {qtgt} | awk '/^bytes.sector:/ {{ b = $2 }} /^total sectors:/ {{ t = $3 }} END {{ print b * t }}')"
                    );
                    (raw, size)
                }
                _ => (dev.clone(), format!("$(diskinfo {qdev} | cut -f3)")),
            };
            out.push(
                Cmd::new(&[
                    "sh",
                    "-c",
                    &format!(
                        "{} write-table {} {} {} {size}",
                        q(&exe),
                        q(&self.opts.layout),
                        q(&src),
                        q(&node)
                    ),
                ])
                .why(format!(
                    "{src} -> {dev}: the source's table, GUIDs and boot code exactly{}{}",
                    crate::load::bootarea::but_unread_code(&self.layout.v, &[&src]),
                    imaged_esps(&self.layout, &d)
                )),
            );
            match fam {
                Family::Haiku => out.push(Cmd::note("Haiku publishes a new table's partitions only at boot: restart this system before the format stage".to_string())),
                Family::Redox | Family::Genode => {
                    out.push(Cmd::new(&["partx", "-u", &dev]).why("the kernel reads the new table"));
                    out.push(Cmd::new(&["udevadm", "settle"]));
                }
                // GEOM tastes the new table when the writer closes the disk.
                Family::FreeBsd => out.push(Cmd::new(&["gpart", "show", &tgt])),
                Family::DragonFly => {
                    // Each slice's disklabel64, and its boot1/boot2 (-B, the
                    // rescue system's, the same release's).
                    for l in self.layout.device(&src).and_then(|v| v.get("disklabels64")).and_then(Value::as_array).cloned().unwrap_or_default() {
                        let (Some(n), Some(text)) = (l.get("slice").and_then(Value::as_u64), s(&l, "text")) else { continue };
                        let proto = format!("{RUN_DIR}/{}s{n}.disklabel64", super::safe_run_token(&src, "disk"));
                        out.push(Cmd::write_file(&proto, text));
                        out.push(Cmd::new(&["disklabel64", "-R", "-B", &format!("{tgt}s{n}"), &proto]).why(format!("{src}s{n}'s disklabel64, and DragonFly's boot1/boot2")));
                    }
                }
                Family::NetBsd | Family::OpenBsd => {
                    let label = self.layout.device(&src).and_then(|v| s(v, "disklabel"));
                    match (d.table.as_ref().map(|t| t.kind), label) {
                        (_, Some(text)) => {
                            // The source's disklabel, as disklabel printed
                            // it (OpenBSD's DUID line included).
                            let proto = format!("{RUN_DIR}/{}.disklabel", super::safe_run_token(&src, "disk"));
                            // (OpenBSD's raw partition c, as the source had it.)
                            let l = super::bsdlabel::parse(&text);
                            let raw_c = l.parts.iter().find(|p| p.letter == 'c').map_or(l.total_sectors, |p| p.size);
                            out.push(Cmd::write_file(&proto, text));
                            if fam == Family::OpenBsd {
                                out.push(openbsd_whole_disk(&tgt, &proto, raw_c).why(format!("{src}'s disklabel: on a bigger target, its c and total sectors the disk's own (OpenBSD's kernel won't shrink c, which disklabel holds open)")));
                            }
                            out.push(Cmd::new(&["disklabel", "-R", &tgt, &proto]).why(format!("{src}'s disklabel")));
                            // disklabel -R makes a DUID of its own; fstab names the source's.
                            if let Some(duid) = self.layout.device(&src).and_then(|v| s(v, "duid")) {
                                out.push(Cmd::new(&["sh", "-c", &format!("printf 'i\\n%s\\nw\\nq\\n' {} | disklabel -E {qtgt} >/dev/null", q(&duid))]).why(format!("{src}'s disklabel UID, {duid}")));
                            }
                        }
                        (Some(TableKind::Gpt), None) if fam == Family::NetBsd => {
                            out.push(Cmd::new(&["sh", "-c", &format!("dkctl {qtgt} listwedges | grep -q '^dk' || dkctl {qtgt} makewedges")]).why("the GPT's partitions as wedges"));
                        }
                        _ => {}
                    }
                }
                _ => {}
            }
        }
        out
    }

    /// newfs as the source's dumpfs -m printed it, with its size in the
    /// target device's sectors, and the tunefs settings newfs doesn't take.
    pub(crate) fn other_newfs(&mut self, src: &str, dev: &str) -> Vec<Cmd> {
        let p = self.layout.device(src).cloned().unwrap_or(Value::Null);
        self.newfs_of(src, &p, dev)
    }

    /// The UFS on the source's ZFS volume DS (the dump's `ufs` of it, FreeBSD's
    /// only), made on it here, HERE: an fstab line for one that has none stops
    /// the restored system at its start, in single-user mode.
    pub(crate) fn zvol_newfs(&mut self, ds: &Value, here: &str) -> Vec<Cmd> {
        let (Some(name), Some(p)) = (s(ds, "name"), ds.get("ufs").filter(|p| !p.is_null()).cloned()) else {
            return vec![];
        };
        let dev = format!("/dev/zvol/{here}");
        let wait = Cmd::script(
            r#"i=0; while [ ! -c "$1" ]; do i=$((i+1)); [ $i -le 100 ] || { echo "$1 didn't appear" >&2; exit 1; }; sleep 0.1; done"#,
            &[dev.as_str()],
        );
        // (The open stage has the pool just imported too, before `open_ufs`'s.)
        self.openers.push(wait.clone());
        let mut out = vec![wait];
        out.extend(self.newfs_of(&format!("ZFS volume {name}"), &p, &dev));
        out
    }

    /// `other_newfs`, with P the dump's record of the UFS on SRC.
    fn newfs_of(&mut self, src: &str, p: &Value, dev: &str) -> Vec<Cmd> {
        let Some(cmd) = s(p, "newfs") else {
            self.problems.push(format!(
                "{src}: UFS, but the dump has no newfs command for it (dumpfs -m)"
            ));
            return vec![];
        };
        let raw: Vec<&str> = cmd.split_whitespace().collect();
        if !valid_newfs_words(&raw) {
            self.problems.push(format!(
                "{src}: UFS newfs command {cmd:?} isn't a valid dumpfs -m command"
            ));
            return vec![];
        }
        // On the partition itself, -s (the source's size) and all: a GEOM
        // label, labelled after, takes its last sector (GhostBSD's
        // installer makes the filesystem first, so that it spans it).
        // NetBSD's and OpenBSD's newfs take the raw (character) device.
        let node = match self.fam {
            Some(Family::NetBsd | Family::OpenBsd) if dev.starts_with("/dev/") => {
                dev.replacen("/dev/", "/dev/r", 1)
            }
            _ => dev.to_string(),
        };
        let mut words: Vec<String> = raw
            .into_iter()
            .map(|w| {
                if w == "DEVICE" {
                    node.clone()
                } else {
                    w.to_string()
                }
            })
            .collect();
        let mut why = format!("{src}: UFS as the source's (dumpfs -m)");
        // DragonFly's dumpfs -m gives -s in fragments, newfs takes sectors:
        // the whole partition (what made it) instead.
        if self.fam == Some(Family::DragonFly) {
            if let Some(i) = words.iter().position(|w| w == "-s") {
                words.drain(i..(i + 2).min(words.len()));
            }
        } else if self.fam == Some(Family::FreeBsd) {
            if let Some(said) =
                newfs_size_in_sectors(&mut words, newfs_sector(self.layout, src, p))
            {
                why += &format!("; {said}");
            }
        }
        let mut out = vec![Cmd {
            argv: words,
            why: Some(why),
            ..Cmd::default()
        }];
        let tf = p.get("tunefs").cloned().unwrap_or(Value::Null);
        // A dump made before bko-holt read tunefs's standard error has
        // `"tunefs": {}`, and newfs's words don't say whether ACLs were on.
        // The options it was mounted with do: the kernel shows them there
        // when tunefs turned them on.  (An fstab line that turns them on is
        // kept, whatever tunefs has.)
        let unknown = self.fam == Some(Family::FreeBsd)
            && tf.get("-a").or(tf.get("-N")).is_none()
            && !self.fstab_turns_acls_on(src);
        let mounted = if unknown {
            self.mounted_acls(src)
        } else {
            Some((false, false))
        };
        match mounted {
            Some((false, false)) => {}
            Some((posix, nfs4)) if posix != nfs4 => {
                let (flag, on) = if posix {
                    ("-a", "POSIX.1e ACLs")
                } else {
                    ("-N", "NFSv4 ACLs")
                };
                out.push(Cmd::new(&["tunefs", flag, "enable", dev]).why(format!(
                    "{src}: {on}, which the options it was mounted with show (the dump has no tunefs settings)"
                )));
            }
            _ => self.notes.push(format!(
                "{src}: the dump doesn't say whether this UFS had ACLs turned on (dumps by an older bko-holt don't).  The format stage makes it with them off, and files' ACLs can't be restored to it like that.  If the source had them on, stop after the format stage (--through format), turn them on while {dev} isn't mounted, then go on: `tunefs -a enable {dev}` for POSIX.1e ACLs, or `tunefs -N enable {dev}` for NFSv4 ACLs.  If you have done that since the format stage, they stay on"
            )),
        }
        for (flag, on) in [
            ("-a", "POSIX.1e ACLs"),
            ("-N", "NFSv4 ACLs"),
            ("-l", "MAC multilabel"),
        ] {
            if s(&tf, flag).as_deref() == Some("enabled") {
                out.push(Cmd::new(&["tunefs", flag, "enable", dev]).why(format!("{src}: {on}")));
            }
        }
        if let Some(l) = s(&tf, "-L").filter(|l| !l.is_empty()) {
            out.push(Cmd::new(&["tunefs", "-L", &l, dev]));
        }
        // Its ID, /dev/ufsid/ID to GEOM and to an fstab line that names it so.
        let id = p.at(&["content", "uuid"]).and_then(Value::as_str);
        if let Some(id) = id.filter(|i| {
            self.fam == Some(Family::FreeBsd) && crate::load::ufsid::parse_id(i).is_some()
        }) {
            let exe = std::env::current_exe()
                .map_or_else(|_| "bko-holt".into(), |p| p.to_string_lossy().into_owned());
            // (Only a line of fstab by it needs it: no other restore stops
            // where it can't be set, after the wipe.)
            let node = format!("/dev/ufsid/{id}");
            let fstab = self.layout.arr(&["storage", "fstab"]);
            let named = fstab.iter().any(|e| e.get_str("spec") == Some(&node));
            let mut argv = vec![exe.as_str(), "ufs-id"];
            argv.extend((!named).then_some("--may-fail"));
            argv.extend([dev, id]);
            let c = Cmd::new(&argv).why(format!("{src}: the source's ID ({node})"));
            out.push(if named { c } else { c.warns() });
        }
        if self.fam == Some(Family::FreeBsd) {
            self.open_ufs(src, dev);
        }
        out
    }

    /// Whether the UFS on SRC was mounted with POSIX.1e ACLs on, and with
    /// `NFSv4` ones, as the dump's `mount -p` has it; None when it wasn't
    /// mounted.  Only a UFS mount counts (a nullfs of it has options of its
    /// own), and all of them where it has several.
    fn mounted_acls(&self, src: &str) -> Option<(bool, bool)> {
        self.layout
            .arr(&["storage", "mounts"])
            .iter()
            .filter(|m| {
                s(m, "fstype").as_deref() == Some("ufs")
                    && s(m, "device")
                        .is_some_and(|d| super::geli::fstab_src(self.layout, m, d) == src)
            })
            .map(|m| {
                let o = s(m, "options").unwrap_or_default();
                let has = |x: &str| o.split(',').any(|o| o == x);
                (has("acls"), has("nfsv4acls"))
            })
            .reduce(|a, b| (a.0 || b.0, a.1 || b.1))
    }

    /// Whether an fstab line mounts the UFS on SRC with ACLs on (mount(8)'s
    /// `acls`, `nfsv4acls`): the mount stage and the restored system do too.
    fn fstab_turns_acls_on(&self, src: &str) -> bool {
        self.layout.arr(&["storage", "fstab"]).iter().any(|e| {
            s(e, "resolves_to").is_some_and(|d| super::geli::fstab_src(self.layout, e, d) == src)
                && s(e, "options")
                    .is_some_and(|o| o.split(',').any(|o| matches!(o, "acls" | "nfsv4acls")))
        })
    }

    /// HAMMER2 with the source's PFSs (`newfs_hammer2` makes LOCAL itself).
    pub(crate) fn other_newfs_hammer2(&mut self, src: &str, dev: &str) -> Vec<Cmd> {
        let pfs: Vec<String> = self
            .layout
            .device(src)
            .and_then(|v| v.get("pfs"))
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|x| x.as_str().map(str::to_string))
            .filter(|p| p != "LOCAL")
            .collect();
        let mut a = vec!["newfs_hammer2".to_string()];
        for p in &pfs {
            a.extend(["-L".into(), p.clone()]);
        }
        a.push(dev.to_string());
        vec![Cmd {
            argv: a,
            why: Some(format!("{src}: HAMMER2, with the PFSs {}", pfs.join(", "))),
            ..Cmd::default()
        }]
    }

    /// BFS (Haiku) with the source's block size and volume name.  `--`
    /// before DEV: mkfs reads its options by `getopt_long`, which would take
    /// a name starting with `-` for one (ext-audit 005).
    pub(crate) fn other_mkbfs(&mut self, src: &str, dev: &str, c: &Value) -> Vec<Cmd> {
        let name = s(c, "label").unwrap_or_else(|| "Haiku".into());
        let mut a = vec!["mkfs".to_string(), "-t".into(), "bfs".into(), "-q".into()];
        if let Some(b) = c.get("block_size").and_then(Value::as_u64) {
            a.extend(["-o".into(), format!("block_size {b}")]);
        }
        a.extend(["--".into(), dev.to_string(), name]);
        vec![Cmd {
            argv: a,
            why: Some(format!("{src}: BFS, as the source's")),
            ..Cmd::default()
        }]
    }

    /// A FAT filesystem (an ESP the dump didn't image) as the source's, by
    /// this system's own formatter: `newfs_msdos` on the BSDs, mkfs -F pcfs
    /// on illumos, mkfs -t fat on Haiku (neither of whose rescue images has
    /// `newfs_msdos`).  What illumos' or Haiku's can't be told and the boot
    /// sector holds (volume ID, media byte, OEM name, hidden sectors) is set
    /// after it by `bko-holt fat-set` (load/fatset.rs); what neither can
    /// make as the source's is said in a note.
    pub(crate) fn other_newfs_msdos(&mut self, src: &str, dev: &str, c: &Value) -> Vec<Cmd> {
        let why = format!("{src}: FAT, as the source's");
        let part = self.layout.device(src).cloned().unwrap_or(Value::Null);
        let fat = match self.fam {
            Some(Family::Illumos) => mkfs_pcfs(dev, c, &part),
            Some(Family::Haiku) => mkfs_haiku_fat(dev, c, &part),
            _ => {
                return vec![Cmd {
                    argv: newfs_msdos(dev, c, self.fam),
                    why: Some(why),
                    ..Cmd::default()
                }];
            }
        };
        let fat = match fat {
            Ok(f) => f,
            Err(e) => {
                self.problems.push(format!("{src}: {e}"));
                return vec![];
            }
        };
        let mut out = vec![fat.mkfs.why(why)];
        if let Some(args) = fat_set_args(&fat.set) {
            let exe = std::env::current_exe()
                .map_or_else(|_| "bko-holt".into(), |p| p.to_string_lossy().into_owned());
            let mut a = vec![exe, "fat-set".to_string(), fat.node.clone()];
            a.extend(args);
            out.push(Cmd {
                argv: a,
                why: Some(format!(
                    "{src}: the source's {}, which {} can't be told",
                    fat_set_words(&fat.set),
                    fat.tool
                )),
                ..Cmd::default()
            });
        }
        if !fat.lost.is_empty() {
            self.notes.push(format!(
                "{src}: {} makes its own {}, not the source's",
                fat.tool,
                fat.lost.join(", ")
            ));
        }
        self.notes.push(match self.fam {
            Some(Family::Illumos) => format!("{src}: the new FAT holds nothing of the backup (an illumos restore mounts ZFS only); an ESP gets illumos' loader from installboot"),
            _ => format!("{src}: the new FAT holds nothing of the backup (a Haiku restore puts back the boot volume only)"),
        });
        out
    }

    /// The GEOM labels (glabel) of what a pool or GELI is on, before those are
    /// made, on the label's own device (/dev/label/NAME), as the source has
    /// them: with a pool or GELI on it, the partition can't be written to, and
    /// a pool on the partition itself would take the label's sector.
    pub(crate) fn glabels_below(&mut self) -> Vec<Cmd> {
        let mut out = Vec::new();
        for (src, tgt) in self.names.mapping.pairs.clone() {
            let Some(d) = self.layout.disk(&src).cloned() else {
                continue;
            };
            let parts = d.parts.iter().map(|p| (&p.name, part_node(Family::FreeBsd, &d, &tgt, p.number)));
            for (name, node) in std::iter::once((&d.name, format!("/dev/{tgt}"))).chain(parts) {
                let Some(v) = self.layout.device(name) else {
                    continue;
                };
                let below = v.at(&["content", "type"]).and_then(Value::as_str).is_some_and(|t| t == "zfs_member" || t == "geli")
                    || v.get("geli").is_some_and(|g| !g.is_null());
                let Some((l, at)) = s(v, "glabel").filter(|_| below).and_then(|l| {
                    let at = super::freebsd::glabel_node("label/", l.as_bytes())?;
                    Some((l, format!("/dev/{at}")))
                }) else {
                    continue;
                };
                out.push(
                    Cmd::new(&["glabel", "label", &l, &node])
                        .why(format!("{name}: GEOM label {l}, as the source's, and on it what the source had there"))
                        .made_on(vec![src.clone()]),
                );
                out.push(
                    Cmd::script(
                        r#"i=0; while [ ! -c "$1" ]; do i=$((i+1)); [ $i -le 100 ] || { echo "$1 didn't appear" >&2; exit 1; }; sleep 0.1; done"#,
                        &[at.as_str()],
                    )
                    .made_on(vec![src.clone()]),
                );
                self.names.made.insert(name.clone(), at);
            }
        }
        out
    }

    /// GEOM labels (glabel) on the partitions the source had them on,
    /// after their filesystems: a label takes the last sector.
    pub(crate) fn other_glabels(&mut self) -> Vec<Cmd> {
        let mut out = Vec::new();
        for (src, tgt) in self.names.mapping.pairs.clone() {
            let Some(d) = self.layout.disk(&src).cloned() else {
                continue;
            };
            let parts = d
                .parts
                .iter()
                .map(|p| (&p.name, part_node(Family::FreeBsd, &d, &tgt, p.number)));
            // (One on the whole disk, which has no table then.)
            let whole = std::iter::once((&d.name, format!("/dev/{tgt}")));
            for (name, node) in whole.chain(parts) {
                // (Made already: `glabels_below`.)
                if self.names.made.get(name).is_some_and(|n| n.starts_with("/dev/label/")) {
                    continue;
                }
                if let Some(l) = self.layout.device(name).and_then(|v| s(v, "glabel")) {
                    out.push(
                        Cmd::new(&["glabel", "label", &l, &node])
                            .why(format!("{name}: GEOM label {l}, as the source's"))
                            .made_on(vec![src.clone()]),
                    );
                }
            }
        }
        out
    }

    /// A UEFI source's EFI partitions, looked at after the copy: one that
    /// wasn't mounted when the backup was made (a system backed up from the
    /// rescue stick with only its root mounted) comes back empty, and nothing
    /// else puts a loader there.  Only said: what goes on it is the backup's.
    fn freebsd_esp_checks(&self) -> Vec<Cmd> {
        const ESP: &str = "c12a7328-f81f-11d2-ba4b-00a0c93ec93b";
        let t = self.opts.target.trim_end_matches('/');
        let on_esp = |dev: &str| {
            let part = self.layout.device(dev);
            part.and_then(|v| v.get_str("type"))
                .is_some_and(|x| x.eq_ignore_ascii_case(ESP))
        };
        let mut out = Vec::new();
        for e in self.layout.arr(&["storage", "fstab"]) {
            let (Some(file), Some(src)) = (s(e, "file"), s(e, "resolves_to")) else {
                continue;
            };
            if !on_esp(&src) || !crate::load::commands::safe_target_subpath(&file) || self.line_off(e) {
                continue; // (Not mounted for the restore: another disk is there.)
            }
            let said = format!(
                "warning: the restored EFI partition ({file}) has no loader on it, as the backup has nothing of it: this disk won't start with UEFI. FreeBSD's loader is the restored system's /boot/loader.efi: copy it to efi/boot/bootx64.efi on that partition"
            );
            out.push(
                Cmd::script(
                    "[ -n \"$(find \"$1\" -type f -iname '*.efi' 2>/dev/null | head -1)\" ] || printf '%s\\n' \"$2\" >&2",
                    &[format!("{t}{file}"), said],
                )
                .warns()
                .why(format!("{src}: whether the EFI partition got a loader")),
            );
        }
        out
    }

    /// The boot code went on with the table (partition stage); what's left
    /// is each pool's zpool.cache where the source kept it, and load's log.
    pub(crate) fn other_boot(&mut self, fam: Family) -> Vec<Cmd> {
        let t = self.opts.target.clone();
        let pairs = &self.names.mapping.pairs;
        let disks: Vec<&str> = pairs.iter().map(|(s, _)| s.as_str()).collect();
        let boot = if freebsd::is_midnightbsd(&self.layout.v) {
            "mnbsd-boot"
        } else {
            "freebsd-boot"
        };
        let mut out = vec![Cmd::note(format!(
            "the boot code (MBR, {boot}) was written with the partition table{}",
            crate::load::bootarea::but_unread_code(&self.layout.v, &disks)
        ))];
        out.extend(self.geli_boot());
        out.extend(self.key_locations());
        if fam == Family::FreeBsd {
            let fstab = self.layout.arr(&["storage", "fstab"]);
            let named = super::geom::renamed_disks(fstab, &self.names.mapping.pairs);
            let settings = self.layout.arr(&["boot", "disk_settings"]);
            let set = super::geom::settings_of_old_disks(settings, &self.names.mapping.pairs);
            let all = named.into_iter().chain(set);
            self.notes.extend(all.map(|w| format!("WARNING: {w}")));
        }
        for e in self.layout.arr(&["storage", "fstab"]) {
            let Some(file) = s(e, "file") else {
                continue;
            };
            if let Some(w) = super::geom::by_serial(e) {
                self.notes.push(format!("WARNING: {w}"));
            }
            let snapshots = s(e, "resolves_to")
                .and_then(|d| self.layout.content(&d)?.get_u64("snapshots"));
            if let Some(n) = snapshots {
                let said = freebsd::snapshots_said(&file, n);
                self.notes.push(format!("WARNING: {said}"));
            }
            // (A mount the dump tells more of has a problem or a note of its
            // own: `unplaced_problems`.)
            let told = self.layout.arr(&["storage", "mounts"]).iter().any(|m| {
                m.get_str("target") == Some(&file) && m.get_str("not_on_disks").is_some()
            });
            // (A UFS on a ZFS volume is made again: `zvol_ufs`.)
            let on_volume = s(e, "spec").is_some_and(|x| self.zvol_ufs(&x).is_some());
            if fam == Family::FreeBsd && s(e, "resolves_to").is_none() && !told && !on_volume {
                if let Some(w) = super::geom::nowhere(e) {
                    self.notes.push(format!("WARNING: {w}"));
                }
            }
        }
        // newfs -U makes /.snap (for UFS snapshots); a source without it
        // gets none.
        for e in self.layout.arr(&["storage", "fstab"]).to_vec() {
            let (Some(file), Some(src)) = (s(&e, "file"), s(&e, "resolves_to")) else {
                continue;
            };
            if !crate::load::commands::safe_target_subpath(&file) {
                continue;
            }
            let snap_dir = self
                .layout
                .device(&src)
                .and_then(|v| v.get("snap_dir"))
                .and_then(Value::as_bool);
            // (`lines_by_a_disks_other_name`: a mounted UFS the dump gave no
            // device.  A dump of today says it for each mounted one.)
            let by_other_name = s(&e, "spec").is_some_and(|x| {
                let x = x.strip_prefix("/dev/").unwrap_or_default();
                super::freebsd::own_name(x.strip_suffix(".eli").unwrap_or(x)).as_ref() == Some(&src)
            });
            let ufs_on = |m: &Value| s(m, "device").as_ref() == Some(&src) && s(m, "fstype").as_deref() == Some("ufs");
            if snap_dir.is_none()
                && by_other_name
                && self.layout.arr(&["storage", "mounts"]).iter().any(ufs_on)
            {
                let snap = format!("{}/.snap", file.trim_end_matches('/'));
                self.notes.push(format!("{file} ({src}): this older dump doesn't say whether the source had {snap}; newfs makes that directory, and it stays (if the source had none, `rmdir {snap}` on the restored system)"));
            }
            if snap_dir == Some(false) {
                let top = format!("{t}{}", if file == "/" { "" } else { file.as_str() });
                let r = format!("{RUN_DIR}/snapref");
                out.push(Cmd::script(NO_SNAP, &[top, r, t.clone()]).warns().why(format!("{file} had no .snap on the source (its directory's times kept)")));
            }
        }
        out.extend(self.zfs_key_file_checks(&t).into_iter().map(Cmd::key_step));
        if let Some(c) = self.cache_rewrite() {
            out.push(c);
        }
        if fam == Family::FreeBsd && self.layout.uefi() {
            out.extend(self.freebsd_esp_checks());
            out.extend(self.freebsd_efi_check());
        }
        if matches!(fam, Family::NetBsd | Family::OpenBsd) {
            out.extend(self.labelled_boot(fam));
        }
        if fam == Family::Illumos {
            out.extend(self.illumos_boot());
        }
        if fam == Family::Haiku {
            // The BFS boot block (the MBR's code went on with the table).
            for (src, tgt) in self.names.mapping.pairs.clone() {
                let Some(d) = self.layout.disk(&src).cloned() else {
                    continue;
                };
                // makebootable takes the volume by a directory on it (Haiku's
                // partitions are no block devices it can open).
                let _ = (&d, &tgt);
                out.push(
                    Cmd::new(&["makebootable", &t])
                        .why("Haiku's boot block, on the restored volume"),
                );
            }
        }
        // Sculpt's partition is its data: no log goes there.
        if fam == Family::Genode {
            self.notes.push("Sculpt OS: load's log stays in the rescue system (its partition has no place for it)".into());
            return out;
        }
        // Haiku's /var is the boot volume's system/var.
        let logdir = if fam == Family::Haiku {
            format!("{t}/system/var/log/bko-holt")
        } else {
            format!("{t}/var/log/bko-holt")
        };
        out.push(
            crate::load::commands::log_copy(&t, &logdir)
                .warns()
                .why("this restore's log, on the restored system"),
        );
        out
    }

    /// A UEFI source's ESPs, once their files are back: a warning where no
    /// firmware would start them.  load makes no firmware entry on `FreeBSD`
    /// (Linux's does), so a PC that has none for the ESP starts only its
    /// EFI/BOOT/BOOTX64.EFI, which the installer writes beside its own
    /// EFI/freebsd/loader.efi, but an ESP needn't have.
    fn freebsd_efi_check(&self) -> Option<Cmd> {
        if self.layout.v.at(&["firmware", "mode"]).and_then(Value::as_str) != Some("uefi") {
            return None;
        }
        let t = self.opts.target.trim_end_matches('/');
        let mut args: Vec<String> = Vec::new();
        for e in self.layout.arr(&["storage", "fstab"]) {
            let (Some(file), Some(src)) = (s(e, "file"), s(e, "resolves_to")) else {
                continue;
            };
            if self.line_off(e) {
                continue; // (Not mounted for the restore: another disk is there.)
            }
            let p = self.layout.device(&src);
            let is_esp = p.and_then(|v| s(v, "type")).is_some_and(|ty| ty.eq_ignore_ascii_case("c12a7328-f81f-11d2-ba4b-00a0c93ec93b"));
            let Some(node) = self.names.dev(&src).filter(|_| is_esp && crate::load::commands::safe_target_subpath(&file)) else {
                continue;
            };
            args.extend([
                format!("{t}{file}"),
                node.trim_start_matches("/dev/").to_string(),
                p.and_then(|v| s(v, "uuid")).unwrap_or_default(),
            ]);
        }
        (!args.is_empty()).then(|| {
            Cmd::script(FREEBSD_EFI, &args)
                .warns()
                .may_lack(&["efibootmgr"])
                .why("whether a PC's firmware can start this: by EFI/BOOT on the ESP, or an entry it has for it")
        })
    }

    /// The restored system's zpool.cache files (/etc/zfs's, /boot/zfs's,
    /// each where the restore put the source's), written again to name the
    /// new pools: the pools the source's cache named (all made, when it
    /// named none of them).  ZFS keeps one cache file per pool, and moving
    /// a pool's cachefile rewrites the file it leaves, without the pool
    /// (removed when no pool is left in it); so every pool's cachefile is
    /// set to the first of those files, and the others get its contents
    /// (each keeps its own owner, mode and inode).  Pool by pool and file
    /// by file, both files of a source with both ended with /boot/zfs's
    /// alone, and the boot-pool layout (/boot a link into bootpool, which
    /// only /etc/zfs's names at boot) restored without its bootpool
    /// imported.  A file that leads outside the target (an absolute link
    /// on the way) is left as it is.  (`cd -P`, not realpath(1), which
    /// illumos lacks.)  `FreeBSD` and `MidnightBSD` see to it that the file is
    /// written: `FREEBSD_CACHE`.
    fn cache_rewrite(&self) -> Option<Cmd> {
        let cache = self.layout.v.at(&["storage", "zfs", "zpool_cache"]);
        if cache.is_none_or(Value::is_null) || self.pools.is_empty() {
            return None;
        }
        let pools = cache_pools(&self.pools, &self.names.mapping.pool_names, cache);
        let t = &self.opts.target;
        let qt = q(t);
        let ps = pools.iter().map(|p| q(p)).collect::<Vec<_>>().join(" ");
        let warn = if self.fam == Some(Family::FreeBsd) { "warning: " } else { "" };
        let find = format!("set --; for c in /etc/zfs/zpool.cache /boot/zfs/zpool.cache; do [ -f {qt}$c ] && [ ! -L {qt}$c ] || continue; r=$(cd -P {qt}${{c%/*}} 2>/dev/null && pwd -P) || continue; r=$r/zpool.cache; case $r in {qt}/*) ;; *) echo \"{warn}$c leads outside the target ($r): left as it is\" >&2; continue ;; esac; for o; do [ \"$o\" != \"$r\" ] || continue 2; done; set -- \"$@\" \"$r\"; done;");
        let (set, lacks): (String, &[&str]) = if self.fam == Some(Family::FreeBsd) {
            (format!("t={qt}; f={RUN_DIR}/zpool.cache; {FREEBSD_CACHE} set_cache {ps} || exit 1; bad=0; for c; do put \"$c\" || bad=1; done; exit $bad"), &["zdb"])
        } else {
            (format!("[ $# -gt 0 ] || exit 0; for p in {ps}; do zpool set cachefile=\"$1\" \"$p\" || exit 1; done; f=$1; shift; for c; do cat \"$f\" > \"$c\" || exit 1; done"), &[])
        };
        Some(
            Cmd::new(&["sh", "-c", &format!("{find} {set}")])
            .may_lack(lacks)
            .warns()
            .why(format!(
                "the restored system's zpool.cache {} the new {}",
                if pools.len() == 1 { "names" } else { "name" },
                if pools.len() == 1 { "pool" } else { "pools" }
            )),
        )
    }

    /// illumos: the boot archive remade (it holds zpool.cache, now the new
    /// pool's) and the BIOS boot blocks, pmbr and gptzfsboot, from the
    /// restored system's /boot (installboot -m); a UEFI ESP came back with
    /// the partition table, or, one format made, gets illumos' loader from
    /// installboot.
    fn illumos_boot(&mut self) -> Vec<Cmd> {
        let t = self.opts.target.clone();
        self.illumos_data_pools_note();
        // OmniOS' bootadm (the rescue system's; not upstream illumos-gate's)
        // remakes etc/versions/build in update-archive from the
        // etc/versions/build.* fragments (assemble_files), and deletes it
        // when etc/versions holds none, as OpenIndiana's does.  So a build
        // with no fragment gets one, a copy of it, for the run, and the
        // fragment goes again after (etc/versions' times kept).
        // assemble_files puts the old mtime back only when its nanoseconds
        // aren't 0 (a packaged build's are), so such a build gets 1 ns for
        // the run (the second, all bootadm's filestat compares, kept) and
        // the fragment's exact mtime (cp -p) back after.
        let v = q(&format!("{t}/etc/versions"));
        let r = format!("{RUN_DIR}/versref");
        // OmniOS has fragments: its two steps end before their GNU tools.
        let spared: &[&str] = if self.layout.str_at(&["os", "id"]) == Some("omnios") {
            &["/usr/gnu/bin/stat", "/usr/gnu/bin/touch"]
        } else {
            &[]
        };
        let mut out = vec![
            Cmd::new(&["sh", "-c", &format!("[ -f {v}/build ] && [ ! -h {v}/build ] || exit 0; for f in {v}/build.*; do if [ -e \"$f\" ] || [ -h \"$f\" ]; then exit 0; fi; done; touch -r {v} {r} && cp -p {v}/build {v}/build.bko-holt && s=$(/usr/gnu/bin/stat -c %.9Y {v}/build) && case $s in *.000000000) /usr/gnu/bin/touch -m -d @${{s%.*}}.000000001 {v}/build;; esac")])
                .why("etc/versions/build as a fragment of itself, so OmniOS' bootadm remakes it rather than deleting it").may_lack(spared),
            Cmd::new(&["bootadm", "update-archive", "-R", &t]).why("the boot archive, with the new pool's zpool.cache"),
            Cmd::new(&["sh", "-c", &format!("[ ! -f {r} ] || {{ /usr/gnu/bin/touch -m -r {v}/build.bko-holt {v}/build && rm -f {v}/build.bko-holt && touch -r {r} {v} && rm -f {r}; }}")]).why("etc/versions/build's fragment gone again, and its mtime back").may_lack(spared),
        ];
        let uefi = self.layout.uefi();
        for (src, tgt) in self.names.mapping.pairs.clone() {
            let Some(d) = self.layout.disk(&src).cloned() else {
                continue;
            };
            // On UEFI, a disk whose ESP format made (not imaged: other_newfs_msdos)
            // gets its loader from installboot too, as illumos' installer put
            // it there: EFI/Boot/bootx64.efi (and bootia32.efi), from the
            // restored /boot, with pmbr and gptzfsboot, which it always writes.
            let formatted_esp = d.parts.iter().any(|p| {
                (p.ptype.eq_ignore_ascii_case(crate::parttable::ESP)
                    || p.ptype.eq_ignore_ascii_case("0xef"))
                    && matches!(
                        p.content.get("type").and_then(Value::as_str),
                        Some("vfat" | "msdos")
                    )
                    && self
                        .layout
                        .device(&p.name)
                        .is_none_or(|v| v.get("esp_image").is_none())
            });
            if uefi && !formatted_esp {
                continue;
            }
            let why = if uefi {
                "illumos' UEFI loader on the new ESP (EFI/Boot), and gptzfsboot in the pool's boot area"
            } else {
                "illumos' gptzfsboot, in the pool's boot area"
            };
            for p in d
                .parts
                .iter()
                .filter(|p| p.content.get("type").and_then(Value::as_str) == Some("zfs_member"))
            {
                let raw = format!("/dev/rdsk/{}", super::illumos::slice_name(&tgt, p.number));
                // (No -m: the partition stage wrote the source's MBR code.)
                out.push(
                    Cmd::new(&["installboot", "-f", "-b", &format!("{t}/boot"), &raw]).why(why),
                );
            }
        }
        out
    }

    /// NetBSD's and OpenBSD's boot blocks, from the rescue system's
    /// /usr/mdec (the same system's): on BIOS, the primary bootstrap in the
    /// root partition (installboot); on UEFI, the ESP's loader.
    fn labelled_boot(&mut self, fam: Family) -> Vec<Cmd> {
        let t = self.opts.target.clone();
        let mut out = Vec::new();
        let uefi = self.layout.uefi();
        // The root filesystem's partition here.
        let root = self
            .layout
            .arr(&["storage", "fstab"])
            .iter()
            .find(|e| s(e, "file").as_deref() == Some("/"))
            .and_then(|e| s(e, "resolves_to"));
        let Some(root) = root else {
            self.problems
                .push("no fstab entry for /: no boot blocks can be installed".into());
            return out;
        };
        let Some(rdev) = self.names.dev(&root) else {
            return out;
        };
        if uefi {
            // The ESP (not mounted on the source, so not in the backup):
            // the loader on its removable path.
            for (src, _) in self.names.mapping.pairs.clone() {
                let Some(d) = self.layout.disk(&src).cloned() else {
                    continue;
                };
                for p in d
                    .parts
                    .iter()
                    .filter(|p| p.ptype.eq_ignore_ascii_case(crate::parttable::ESP))
                {
                    // One the dump has no copy of has no file system here,
                    // if the dump knows none of it: nothing to mount.
                    if p.content.is_null()
                        && self.layout.device(&p.name).is_some_and(|v| {
                            v.get("esp_image_error").is_some()
                                || v.get("esp_image_too_big").is_some()
                        })
                    {
                        continue;
                    }
                    let node = self.names.node(&p.name);
                    let mnt = format!("{RUN_DIR}/esp");
                    out.push(
                        Cmd::new(&["sh", "-c", &esp_loader(&node, &mnt)])
                            .why("the ESP's loader (BOOTX64.EFI), as the source's"),
                    );
                }
            }
        } else if fam == Family::NetBsd {
            let ffs = if self
                .layout
                .content(&root)
                .and_then(|c| s(c, "version"))
                .as_deref()
                == Some("1")
            {
                "ffsv1"
            } else {
                "ffsv2"
            };
            let raw = rdev.replacen("/dev/", "/dev/r", 1);
            out.push(
                Cmd::new(&[
                    "installboot",
                    "-v",
                    &raw,
                    &format!("/usr/mdec/bootxx_{ffs}"),
                ])
                .why("NetBSD's primary bootstrap, in the root partition"),
            );
        } else if let Some(find) = self.softraid_of(&root) {
            // / in a softraid volume: installboot on the volume writes
            // biosboot to its chunk's disk and /boot to the chunk's boot area.
            out.push(
                Cmd::new(&["sh", "-c", &format!("{find}installboot -v -r {} \"$v\" /usr/mdec/biosboot /usr/mdec/boot", q(&t))])
                    .why("OpenBSD's biosboot, and /boot it loads, through the softraid volume / is in (onto its chunk)"),
            );
        } else {
            let disk = rdev
                .trim_start_matches("/dev/")
                .trim_end_matches(|c: char| c.is_ascii_lowercase())
                .to_string();
            out.push(
                Cmd::new(&[
                    "installboot",
                    "-v",
                    "-r",
                    &t,
                    &disk,
                    "/usr/mdec/biosboot",
                    "/usr/mdec/boot",
                ])
                .why("OpenBSD's biosboot, and /boot it loads"),
            );
        }
        out
    }

    pub(crate) fn other_close(&mut self, _fam: Family) -> Vec<Cmd> {
        let mut out = Vec::new();
        let mut mps = self.mount_points.clone();
        mps.sort_by_key(|m| std::cmp::Reverse(m.matches('/').count()));
        let t = self.opts.target.clone();
        if _fam.on_linux() {
            out.push(Cmd::new(&["umount", "--recursive", &t]).why("the restored tree"));
            out.extend(self.closers.iter().rev().cloned());
            return out;
        }
        if _fam == Family::Haiku {
            out.push(Cmd::new(&["unmount", &t]).why("the restored volume"));
            out.extend(self.closers.iter().rev().cloned());
            return out;
        }
        let list = match _fam {
            Family::Illumos => "awk '{ print $2 }' /etc/mnttab".to_string(),
            Family::NetBsd | Family::OpenBsd => {
                "mount | sed -n 's/^.* on \\(.*\\) type .*/\\1/p'".to_string()
            }
            // (Not `mount -p`'s second word: a name with a space is two.  In
            // C.UTF-8, or FreeBSD's mount changes an accent: sys::locale_for.)
            _ => "LC_ALL=C.UTF-8 mount | sed -n 's/^.* on \\(\\/.*\\) ([^()]*)$/\\1/p'".to_string(),
        };
        // On a softraid volume (OpenBSD), umount can find the restored
        // tree busy with no file open on it, fstat showing nothing: a
        // reference the kernel holds, seen twice in HoltTest1's
        // openbsd8-crypt runs and not reproduced on demand.  Then, and only
        // then, it unmounts with -f, which still writes everything out.
        let softraid = _fam == Family::OpenBsd
            && !self.layout.arr(&["storage", "softraid_volumes"]).is_empty();
        let umount = if softraid {
            super::softraid::UMOUNT_BUSY
        } else {
            "umount \"$m\" || exit"
        };
        // A target with a character to quote can't go in awk's program: it
        // goes to the shell's case as a quoted word instead.
        let script = if q(&t) == t {
            format!(
                "{list} | awk '$0 == \"{t}\" || index($0, \"{t}/\") == 1' | sort -r | while read -r m; do {umount}; done"
            )
        } else {
            format!(
                "t={}; {list} | sort -r | while read -r m; do case $m in \"$t\" | \"$t\"/*) {umount};; esac; done",
                q(&t)
            )
        };
        out.push(
            // (fstat: UMOUNT_BUSY's, for a tree found busy.)
            Cmd::new(&["sh", "-c", &script])
                .why("everything under the target, deepest first")
                .may_lack(&["fstat"]),
        );
        let _ = mps;
        out.extend(self.closers.iter().rev().cloned());
        out
    }
}

/// The pools whose cachefile `cache_rewrite` sets: those of the made pools
/// (`made`, each by its name here, as zpool knows it now) the source's
/// zpool.cache named, or all made when it named none.  The cache's names
/// are the source's: a pool renamed here (`pool_names`, a pool of its name
/// imported on the rescuer) is looked up by its source name, or it would
/// drop out of the cache whenever some other pool is in it.
fn cache_pools(
    made: &[String],
    pool_names: &[(String, String)],
    cache: Option<&Value>,
) -> Vec<String> {
    let named: Vec<String> = made
        .iter()
        .filter(|h| {
            let src = pool_names
                .iter()
                .find(|(_, here)| here == *h)
                .map_or(h.as_str(), |(s, _)| s.as_str());
            cache.and_then(|c| c.get(src)).is_some()
        })
        .cloned()
        .collect();
    if named.is_empty() {
        made.to_vec()
    } else {
        named
    }
}

/// `cache_rewrite` on `FreeBSD` and `MidnightBSD`.  On a UFS, where the directory's entry
/// for a new file isn't on the disk yet, the kernel's fsync gives ZFS `ERELOOKUP`; ZFS
/// then deletes the file, and `zpool set` ends well (tester U, 2026-12-29: 8 of 8 times;
/// `sync` doesn't help).  A second pool isn't imported at the start then.  So ZFS writes
/// $f, in load's own directory in the rescue system, and the restored files get its
/// contents: ZFS never has one of those to delete, and whatever fails or stops, each is
/// there for the step to run again.
///
/// $f may be on a UFS too (it is in memory on our rescue images alone): fsync(1), which goes on until the entry is there, comes first.
/// Then $f must have each pool's GUID, by zdb, which reads the file alone; where zdb can't
/// say, that it isn't empty will do, as ZFS writes all of it or deletes it.  Else once
/// more.  On a root on ZFS too, where it does no harm.
///
/// `put` writes one restored file, whatever flags the source's had (`flags::unheld`).  No
/// signal ends it in between; a power cut can, and SIGKILL.  A folder's own flags don't
/// matter to a write in place.
const FREEBSD_CACHE: &str = concat!(unheld!(), r#" [ $# -gt 0 ] || { echo "warning: the restored system has no zpool.cache that this step can write, though the source had one (it isn't in the backup, or it is a link, or its folder leads outside the restored system): the restored system may not find its pools at its start, but for the one it starts from. If so, import each once in it: zpool import -f POOL" >&2; exit 0; }; alone="start the restored system: it stops at its start (single-user mode), or starts without the files of a pool. In both cases, run there: mount -u / && zpool import -f POOL, for each pool that zpool list doesn't show"; next="run this step again. If it fails again, $alone"; has_all() { [ -s "$f" ] || return 1; has=$(zdb -C -U "$f" 2>/dev/null); case $has in *pool_guid:*) ;; *) return 0 ;; esac; for g in $guids; do printf '%s\n' "$has" | grep -q "pool_guid: $g\$" || return 1; done; }; set_cache() { guids=; for p; do guids="$guids $(zpool get -H -o value guid "$p")"; for try in 1 2; do true > "$f" && fsync "$f" "${f%/*}" && zpool set cachefile="$f" "$p" || { echo "ZFS couldn't write its cache file ($f), for the reason above, so the restored system's zpool.cache still names the old pools: it wouldn't find these at its start: $*. Put that right (is there room? df $f), then $next" >&2; return 1; }; has_all && continue 2; done; echo "ZFS didn't write its cache file ($f), though zpool set reported no error, so the restored system's zpool.cache still names the old pools: it wouldn't find these at its start: $*. To put it right, $next" >&2; return 1; done; }; fill() { cat "$f" > "$1" && fsync "$1"; }; put() { trap '' HUP INT QUIT TERM; unheld "$1" fill "$1"; r=$?; trap - HUP INT QUIT TERM; [ $r = 0 ] || { if stuck "$1"; then what="Do as said above, or $alone"; else what="Put that right (is there room? df $(quoted "$1"); does a flag stop it? ls -lo $(quoted "$1")), then $next"; fi; echo "The restored system's zpool.cache ($1) couldn't be written, for the reason above, so that system may not find its pools at its start. $what" >&2; }; return $r; };"#);

/// `freebsd_efi_check`: for each ESP, $1 its directory, $2 its partition and $3
/// that's GUID.  Silent where there is no loader to start.
const FREEBSD_EFI: &str = r#"d=$1 p=$2; while [ $# -ge 3 ]; do for f in "$1"/[Ee][Ff][Ii]/[Bb][Oo][Oo][Tt]/[Bb][Oo][Oo][Tt]*.[Ee][Ff][Ii]; do [ ! -f "$f" ] || exit 0; done; [ -z "$3" ] || ! efibootmgr -v 2>/dev/null | grep -qiF "$3" || exit 0; shift 3; done; l=$(cd "$d" && find . -type f -name '[Ll][Oo][Aa][Dd][Ee][Rr]*.[Ee][Ff][Ii]' | head -n 1); [ -n "$l" ] || exit 0; echo "warning: this PC's firmware won't start the restored system by itself: its EFI partition ($p) has no EFI/BOOT/BOOTX64.EFI, and the firmware no entry for it. Make one, from this rescue system with that partition mounted: efibootmgr -a -c -l $p:${l#.} -L FreeBSD" >&2"#;

/// `newfs_msdos`'s words for FAT content C on DEV (FreeBSD, NetBSD,
/// OpenBSD and `DragonFly` read them alike): the source's FAT size, volume
/// ID, label, cluster size and media byte (the dump's hex text, read as
/// Linux's mkfs.fat -M reads it: `RustAudit1` H7-09; `newfs_msdos` -m takes
/// 0x hex).  FreeBSD's (FAM) is told the reserved sectors, the number of FATs
/// and, for FAT12 and FAT16, the root directory's entries too: without -r it
/// takes as many as align the clusters, 30 where `MidnightBSD`'s installer had
/// 1 (the X13, 2026-12-28).  The other BSDs' take the same letters, untried.
fn newfs_msdos(dev: &str, c: &Value, fam: Option<Family>) -> Vec<String> {
    let mut a = vec!["newfs_msdos".to_string()];
    if let Some(b) = c.get("fat_bits").and_then(Value::as_u64) {
        a.extend(["-F".into(), b.to_string()]);
    }
    if let Some(id) = s(c, "uuid").map(|u| u.replace('-', "")) {
        a.extend(["-I".into(), format!("0x{id}")]);
    }
    if let Some(l) = s(c, "label") {
        a.extend(["-L".into(), l]);
    }
    if let Some(n) = c.get("cluster_size").and_then(Value::as_u64) {
        a.extend([
            "-c".into(),
            (n / c
                .get("bytes_per_sector")
                .and_then(Value::as_u64)
                .unwrap_or(512)
                .max(1))
            .to_string(),
        ]);
    }
    if let Some(m) = c.get_u64_lenient("media") {
        a.extend(["-m".into(), format!("0x{m:02x}")]);
    }
    if fam == Some(Family::FreeBsd) {
        let fat32 = num(c, "fat_bits") == Some(32);
        for (k, f) in [("reserved_sectors", "-r"), ("fats", "-n"), ("root_entries", "-e")] {
            // (FAT32 has no fixed root directory: 0 entries.)
            // Nor does it take fewer than 3 reserved sectors for FAT32 ("too few
            // reserved sectors (need 3 have 2)"), which would stop the restore
            // after the erase: without -r it takes 32.
            let least = if k == "reserved_sectors" && fat32 { 3 } else { 1 };
            if let Some(n) = num(c, k).filter(|&n| n >= least && !(fat32 && k == "root_entries")) {
                a.extend([f.into(), n.to_string()]);
            }
        }
    }
    a.push(dev.to_string());
    a
}

/// A FAT as illumos' or Haiku's formatter makes it: the command, the node
/// `bko-holt fat-set` then writes, what that sets, and the source's fields
/// neither keeps (the note's words).
#[derive(Debug)]
struct FatMake {
    tool: &'static str,
    mkfs: Cmd,
    node: String,
    set: crate::load::fatset::Set,
    lost: Vec<String>,
}

fn num(c: &Value, k: &str) -> Option<u64> {
    c.get(k).and_then(Value::as_u64)
}

/// The source FAT's bytes per sector: 512, the only size either formatter
/// is given here (both take the device's own).
fn fat_512(c: &Value, tool: &str) -> Result<(), String> {
    match num(c, "bytes_per_sector") {
        Some(b) if b != 512 => Err(format!(
            "its FAT has {b}-byte sectors; {tool} makes the device's own, and bko-holt load gives it 512-byte ones only"
        )),
        _ => Ok(()),
    }
}

/// The source's volume ID, media byte and OEM name where they differ from
/// what the formatter writes (ID, MEDIA, OEM; None: one it can't foretell),
/// for fat-set; LOST gets an OEM name fat-set can't write.
fn fat_fields(
    c: &Value,
    id: Option<u32>,
    media: Option<u8>,
    oem: Option<&str>,
    lost: &mut Vec<String>,
) -> crate::load::fatset::Set {
    use crate::load::fatset::{Set, parse_id, parse_oem};
    let mut set = Set::default();
    match s(c, "uuid").map(|u| (parse_id(&u), u)) {
        Some((Some(v), _)) if Some(v) != id => set.id = Some(v),
        Some((None, u)) => lost.push(format!(
            "volume ID (the source's {u:?} isn't a FAT volume ID)"
        )),
        _ => {}
    }
    if let Some(m) = c
        .get_u64_lenient("media")
        .and_then(|m| u8::try_from(m).ok())
        .filter(|&m| Some(m) != media)
    {
        set.media = Some(m);
    }
    if let Some(o) = s(c, "oem_name").filter(|o| Some(o.as_str()) != oem) {
        match parse_oem(&o) {
            Some(b) => set.oem = Some(b),
            None => lost.push(format!("OEM name (the source's {o:?})")),
        }
    }
    set
}

/// The FAT's size in 512-byte sectors: the source's filesystem's, within
/// its partition (fit can only have made that bigger).
fn fat_sectors(c: &Value, part: &Value) -> Option<u64> {
    let p = num(part, "sectors").or_else(|| num(part, "size_bytes").map(|b| b / 512));
    match (num(c, "total_sectors"), p) {
        (Some(t), Some(p)) => Some(t.min(p)),
        (t, p) => t.or(p),
    }
}

/// illumos' mkfs -F pcfs (`mkfs_pcfs(8)`, illumos-gate's
/// usr/src/cmd/fs.d/pcfs/mkfs) on DEV's raw node: on the slice itself
/// (nofdisk, so its size= the source FAT's sectors), with the source's FAT
/// type (fat=), sectors per cluster (spc=), reserved sectors (reserve=) and
/// label (b=).  It writes volume ID 0, media 0xF8, OEM name "MSWIN4.1", no
/// hidden sectors, 2 FATs and, for FAT12/16, 512 root entries, and asks
/// nothing when its standard input isn't a terminal (an empty one here).
/// Never hidden=: `mkfs_pcfs`'s `seek_nofdisk()` also seeks that many sectors
/// into DEV and makes the FAT there (hidden=40 on the `OmniOS` rescue: the
/// boot sector at sector 40, sector 0 left as it was), so the source's
/// hidden sectors are fat-set's, like its volume ID.
fn mkfs_pcfs(dev: &str, c: &Value, part: &Value) -> Result<FatMake, String> {
    const TOOL: &str = "mkfs -F pcfs";
    fat_512(c, TOOL)?;
    let node = dev.replacen("/dev/dsk/", "/dev/rdsk/", 1);
    let size = fat_sectors(c, part).ok_or("its FAT's size isn't in the dump")?;
    let mut o = vec!["nofdisk".to_string(), format!("size={size}")];
    let mut lost = Vec::new();
    let bits = num(c, "fat_bits");
    if let Some(b) = bits {
        o.push(format!("fat={b}"));
    }
    match num(c, "sectors_per_cluster") {
        Some(n) if n.is_power_of_two() && n <= 128 => o.push(format!("spc={n}")),
        Some(n) => lost.push(format!("cluster size ({n} sectors)")),
        None => {}
    }
    match num(c, "reserved_sectors") {
        Some(r) if (if bits == Some(32) { 32 } else { 1 }..=0xffff).contains(&r) => {
            o.push(format!("reserve={r}"));
        }
        Some(r) => lost.push(format!("reserved sectors ({r})")),
        None => {}
    }
    match s(c, "label") {
        // getsubopt(3C) ends a value at a comma; mkfs_pcfs upper-cases it
        // (b=esp writes "ESP" on the OmniOS rescue), so a lower-case one
        // keeps its letters, not its case.
        Some(l)
            if l.len() <= 11
                && !l.contains(',')
                && l.bytes().all(|b| (0x20..0x7f).contains(&b)) =>
        {
            let up = l.to_ascii_uppercase();
            if up != l {
                lost.push(format!("label's case ({l:?}: it writes {up:?})"));
            }
            o.push(format!("b={up}"));
        }
        Some(l) => lost.push(format!(
            "label ({l:?}: it writes labels of up to 11 characters, without a comma)"
        )),
        None => lost.push("label (the source's FAT has none; it writes NONAME)".into()),
    }
    if let Some(n) = num(c, "fats").filter(|&n| n != 2) {
        lost.push(format!("FAT count ({n}; it makes 2)"));
    }
    if let Some(n) = num(c, "root_entries").filter(|&n| n != 512 && bits != Some(32)) {
        lost.push(format!("root directory size ({n} entries; it makes 512)"));
    }
    let mut set = fat_fields(c, Some(0), Some(0xf8), Some("MSWIN4.1"), &mut lost);
    set.hidden = num(c, "hidden_sectors")
        .filter(|&h| h > 0)
        .and_then(|h| u32::try_from(h).ok());
    let mkfs = Cmd {
        argv: vec![
            "mkfs".into(),
            "-F".into(),
            "pcfs".into(),
            "-o".into(),
            o.join(","),
            node.clone(),
        ],
        stdin: Some(String::new()),
        ..Cmd::default()
    };
    Ok(FatMake {
        tool: TOOL,
        mkfs,
        node,
        set,
        lost,
    })
}

/// Haiku's fat add-on's sectors per cluster for a FAT of BITS bits on a
/// partition of BYTES (mkdos.cpp's _`dosfs_initialize`, Microsoft's size
/// cutoffs), 512-byte sectors: 0 for a size it refuses.
fn haiku_fat_spc(bits: u64, bytes: u64) -> u64 {
    const GIB: u64 = 1 << 30;
    const MIB: u64 = 1 << 20;
    const FLOPPY_MAX: u64 = 2 * 80 * 36 * 512;
    // Each table ascends: the first cutoff the size is within.
    let cut = |table: &[(u64, u64)], default: u64| {
        table
            .iter()
            .find(|(max, _)| bytes <= *max)
            .map_or(default, |x| x.1)
    };
    match bits {
        12 if bytes >= 16 * MIB => 0,
        12 => cut(&[(737_280, 2), (1_474_560, 1), (2_949_120, 2)], 8),
        16 => cut(
            &[
                (FLOPPY_MAX, 0),
                (16 * MIB, 2),
                (128 * MIB, 4),
                (256 * MIB, 8),
                (512 * MIB, 16),
                (GIB, 32),
                (2 * GIB, 64),
            ],
            0,
        ),
        _ => cut(
            &[
                (66_600 * 512, 0),
                (532_480 * 512, 1),
                (8 * GIB, 8),
                (16 * GIB, 16),
                (32 * GIB, 32),
            ],
            64,
        ),
    }
}

/// Haiku's mkfs -t fat (its fat add-on's initialize: mkdos.cpp) on DEV,
/// the whole partition: the source's FAT type (`-o 'fat N'`) and label
/// (its volume name, which it needs).  It writes a volume ID from the
/// clock, media 0xF8 (0xF0 on a removable disk), OEM name "Haiku", the
/// partition's size as its hidden sectors, 2 FATs, 32 (FAT32) or 1
/// reserved sectors, 512 root entries (FAT12/16) and its own cluster size
/// for the partition's size.  -q: it asks nothing.
fn mkfs_haiku_fat(dev: &str, c: &Value, part: &Value) -> Result<FatMake, String> {
    const TOOL: &str = "Haiku's mkfs -t fat";
    fat_512(c, TOOL)?;
    let bytes = num(part, "size_bytes")
        .or_else(|| num(part, "sectors").map(|s| s * 512))
        .ok_or("its partition's size isn't in the dump")?;
    let bits = num(c, "fat_bits").unwrap_or(32);
    let spc = haiku_fat_spc(bits, bytes);
    if spc == 0 {
        return Err(format!(
            "{TOOL} can't make FAT{bits} on a partition of {bytes} bytes"
        ));
    }
    let mut lost = Vec::new();
    if let Some(n) = num(c, "sectors_per_cluster").filter(|&n| n != spc) {
        lost.push(format!("cluster size ({n} sectors; it makes {spc})"));
    }
    if let Some(r) = num(c, "reserved_sectors").filter(|&r| r != if bits == 32 { 32 } else { 1 }) {
        lost.push(format!("reserved sectors ({r})"));
    }
    if let Some(n) = num(c, "fats").filter(|&n| n != 2) {
        lost.push(format!("FAT count ({n}; it makes 2)"));
    }
    if let Some(n) = num(c, "root_entries").filter(|&n| n != 512 && bits != 32) {
        lost.push(format!("root directory size ({n} entries; it makes 512)"));
    }
    if num(c, "total_sectors").is_some_and(|t| t * 512 < bytes) {
        lost.push("size (it fills the partition)".into());
    }
    let label = match s(c, "label").or_else(|| s(c, "boot_sector_label")) {
        // Its name may not be empty or start with a space; it is made a
        // FAT label, upper-cased ('efi' writes "EFI" on the Haiku rescue),
        // so a lower-case one keeps its letters, not its case.
        Some(l)
            if !l.starts_with(' ')
                && l.len() <= 11
                && l.bytes().all(|b| (0x20..0x7f).contains(&b)) =>
        {
            let up = l.to_ascii_uppercase();
            if up != l {
                lost.push(format!("label's case ({l:?}: it writes {up:?})"));
            }
            up
        }
        Some(l) => {
            lost.push(format!("label ({l:?})"));
            "NO NAME".into()
        }
        None => {
            lost.push("label (the source's FAT has none; it needs one: NO NAME)".into());
            "NO NAME".into()
        }
    };
    if s(c, "uuid").is_none() {
        lost.push("volume ID (the source's FAT has none)".into());
    }
    // Its volume ID and (on a removable disk) media byte can't be foretold:
    // the source's are always set.
    let mut set = fat_fields(c, None, None, Some("Haiku"), &mut lost);
    set.hidden = num(c, "hidden_sectors").and_then(|h| u32::try_from(h).ok());
    let mut argv: Vec<String> = vec!["mkfs".into(), "-t".into(), "fat".into(), "-q".into()];
    if let Some(b) = num(c, "fat_bits") {
        argv.extend(["-o".into(), format!("fat {b}")]);
    }
    // `--` before DEV, as other_mkbfs's: the label may start with `-`.
    argv.extend(["--".into(), dev.to_string(), label]);
    Ok(FatMake {
        tool: TOOL,
        mkfs: Cmd {
            argv,
            ..Cmd::default()
        },
        node: dev.to_string(),
        set,
        lost,
    })
}

/// fat-set's arguments for S, or None when there's nothing to set.
fn fat_set_args(s: &crate::load::fatset::Set) -> Option<Vec<String>> {
    let mut a = Vec::new();
    if let Some(id) = s.id {
        a.extend([
            "--id".into(),
            format!("{:04X}-{:04X}", id >> 16, id & 0xffff),
        ]);
    }
    if let Some(m) = s.media {
        a.extend(["--media".into(), format!("0x{m:02x}")]);
    }
    if let Some(o) = &s.oem {
        a.extend([
            "--oem".into(),
            String::from_utf8_lossy(o).trim_end().to_string(),
        ]);
    }
    if let Some(h) = s.hidden {
        a.extend(["--hidden".into(), h.to_string()]);
    }
    (!a.is_empty()).then_some(a)
}

/// What S sets, as words for the step's comment.
fn fat_set_words(s: &crate::load::fatset::Set) -> String {
    let w: Vec<&str> = [
        (s.id.is_some(), "volume ID"),
        (s.media.is_some(), "media byte"),
        (s.oem.is_some(), "OEM name"),
        (s.hidden.is_some(), "hidden sectors"),
    ]
    .iter()
    .filter(|x| x.0)
    .map(|x| x.1)
    .collect();
    match w.as_slice() {
        [] => String::new(),
        [one] => one.to_string(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

/// The `sh -c` script that puts the rescue system's BOOTX64.EFI on the ESP
/// NODE (a NetBSD wedge by its GPT name, NAME=EFI system), mounted at MNT.
fn esp_loader(node: &str, mnt: &str) -> String {
    let (node, mnt) = (q(node), q(mnt));
    format!(
        "mkdir -p {mnt} && mount -t msdos {node} {mnt} && mkdir -p {mnt}/EFI/BOOT && cp /usr/mdec/bootx64.efi {mnt}/EFI/BOOT/BOOTX64.EFI; s=$?; umount {mnt}; exit $s"
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parttable::build::mbr_entry;
    use crate::sys::FakeRunner;
    use crate::testutil::Tree;

    const ROOT_LABEL: &str = "BACKOTTER-0123abcd";
    const L64_NAME: &str = "BKO_0123456789abcdef0123456789abcdef";

    fn opts() -> Options {
        match crate::load::parse_args(&["l.json".to_string()]).unwrap() {
            crate::load::Parsed::Run(o) => o,
            _ => unreachable!(),
        }
    }

    /// FreeBSD's rescue image as its build.sh lays it out, shrunk: slice 2 a
    /// bsdlabel whose "a", 16 sectors in, is the UFS2 root; slice 3 the
    /// config partition (with `config`).  1 MiB.
    fn freebsd_stick(config: bool) -> Vec<u8> {
        let mut img = vec![0u8; 2048 * 512];
        mbr_entry(&mut img[..512], 1, 0x80, 0xa5, 64, 400);
        let l = &mut img[65 * 512..66 * 512];
        l[0..4].copy_from_slice(&0x8256_4557u32.to_le_bytes());
        l[40..44].copy_from_slice(&512u32.to_le_bytes());
        l[132..136].copy_from_slice(&0x8256_4557u32.to_le_bytes());
        l[138..140].copy_from_slice(&8u16.to_le_bytes());
        l[148..152].copy_from_slice(&384u32.to_le_bytes());
        l[152..156].copy_from_slice(&16u32.to_le_bytes());
        l[180..184].copy_from_slice(&400u32.to_le_bytes());
        let ufs = crate::probe::ufs::sample::image(ROOT_LABEL);
        img[80 * 512..80 * 512 + ufs.len()].copy_from_slice(&ufs);
        if config {
            mbr_entry(&mut img[..512], 2, 0, 0x06, 1024, 1024);
            let fat = crate::probe::fat::sample::fat16(1024, 0x3f2a_9c71, STICK_CONFIG_LABEL);
            img[1024 * 512..].copy_from_slice(&fat);
        }
        img
    }

    fn freebsd_sys(t: &Tree, mounts: &str) -> Sys {
        let info = |n: &str| {
            format!(
                "{n}\n\t512         \t# sectorsize\n\t1048576     \t# mediasize in bytes (1.0M)\n"
            )
        };
        let r = FakeRunner::default()
            .with("sysctl -n kern.disks", "vtbd1 vtbd0")
            .with("diskinfo -v vtbd0", &info("vtbd0"))
            .with("diskinfo -v vtbd1", &info("vtbd1"))
            .with("swapctl -l", "")
            .with("mount -p", mounts);
        Sys::new(t.root(), Box::new(r), true)
    }

    #[test]
    fn the_freebsd_stick_holds_root_and_is_the_boot_medium() {
        // Its / is /dev/ufs/BACKOTTER-...: the bsdlabel's "a" (defect d), and
        // its config partition says it's the stick (defect b).
        let t = Tree::new("other-load-fbsd");
        t.file("/dev/vtbd0", freebsd_stick(true))
            .file("/dev/vtbd1", vec![0u8; 2048 * 512]);
        let s = freebsd_sys(
            &t,
            &format!(
                "/dev/ufs/{ROOT_LABEL}\t/\tufs\tro,noatime\t1 1\ntmpfs\t/tmp\ttmpfs\trw\t0 0\n"
            ),
        );
        let sys = scan(&s, Family::FreeBsd, &opts(), &[]);
        let stick = sys.disk("vtbd0").unwrap();
        assert!(stick.holds_root, "{:?}", stick.in_use);
        assert!(stick.boot_medium);
        assert!(
            stick.in_use.iter().any(|u| u == "vtbd0s2a is mounted at /"),
            "{:?}",
            stick.in_use
        );
        // The bsdlabel's partition isn't one of the disk's own.
        assert!(stick.parts.iter().all(|p| p.name != "vtbd0s2a"));
        let other = sys.disk("vtbd1").unwrap();
        assert!(!other.holds_root && !other.boot_medium && other.blank());
    }

    /// Off Linux too, a disk with a read error, or that can't be opened,
    /// isn't blank though nothing is found on it.
    #[test]
    fn a_disk_with_a_read_error_is_never_blank() {
        let t = Tree::new("other-load-unread");
        t.file("/dev/vtbd0", vec![0u8; 2048 * 512])
            .file("/dev/vtbd1", vec![0u8; 2048 * 512]);
        let s = freebsd_sys(&t, "");
        let unread = |n: &str| {
            let sys = scan(&s, Family::FreeBsd, &opts(), &[]);
            let d = sys.disk(n).unwrap();
            assert_eq!(d.blank(), d.unread.is_none());
            d.unread.clone()
        };
        assert_eq!((unread("vtbd0"), unread("vtbd1")), (None, None));
        // Its last sector, where GPT, GEOM and ZFS keep something too.
        crate::bytes::fail_read(&s.p("/dev/vtbd1"), 2048 * 512 - 1);
        let why = unread("vtbd1").unwrap();
        assert!(why.starts_with("vtbd1 can't be read at byte "), "{why}");
        std::fs::remove_file(t.p("/dev/vtbd0")).unwrap();
        let why = unread("vtbd0").unwrap();
        assert!(why.starts_with("vtbd0 can't be opened ("), "{why}");
    }

    #[test]
    fn the_config_partition_alone_makes_the_stick() {
        // As on illumos, whose / is a RAM disk: nothing mounted names the
        // stick, and its config partition still does.
        let t = Tree::new("other-load-cfg");
        t.file("/dev/vtbd0", freebsd_stick(true))
            .file("/dev/vtbd1", vec![0u8; 2048 * 512]);
        let s = freebsd_sys(&t, "/dev/md0\t/\tufs\trw\t0 0\n");
        let sys = scan(&s, Family::FreeBsd, &opts(), &[]);
        let stick = sys.disk("vtbd0").unwrap();
        assert!(stick.boot_medium && !stick.holds_root);
        assert!(!sys.disk("vtbd1").unwrap().boot_medium);
        // No config partition: not the stick (and / still found, by its label).
        let t = Tree::new("other-load-nocfg");
        t.file("/dev/vtbd0", freebsd_stick(false))
            .file("/dev/vtbd1", vec![0u8; 2048 * 512]);
        let s = freebsd_sys(&t, &format!("/dev/ufs/{ROOT_LABEL}\t/\tufs\tro\t1 1\n"));
        let sys = scan(&s, Family::FreeBsd, &opts(), &[]);
        let d = sys.disk("vtbd0").unwrap();
        assert!(!d.boot_medium && d.holds_root);
        // A FAT with a label that only starts so isn't the config partition.
        let mut img = freebsd_stick(false);
        mbr_entry(&mut img[..512], 2, 0, 0x06, 1024, 1024);
        img[1024 * 512..].copy_from_slice(&crate::probe::fat::sample::fat16(1024, 1, "BACKOTTERX"));
        let t = Tree::new("other-load-otherfat");
        t.file("/dev/vtbd0", img)
            .file("/dev/vtbd1", vec![0u8; 2048 * 512]);
        let s = freebsd_sys(&t, "");
        assert!(
            !scan(&s, Family::FreeBsd, &opts(), &[])
                .disk("vtbd0")
                .unwrap()
                .boot_medium
        );
    }

    /// dumpfs -m's -s counts 512-byte units and newfs the device's own
    /// sectors: on a 4096-byte-sector provider (freebsd15-geli-ufs's p3,
    /// geli2.md) the source's 28819448 is 3602431 of them, which is what
    /// newfs's "maximum file system size" says there.
    #[test]
    fn newfs_size_is_the_devices_own_sectors() {
        let words = |t: &str| {
            t.split_whitespace()
                .map(str::to_string)
                .collect::<Vec<String>>()
        };
        let size = |t: &str, sector: u64| {
            let mut w = words(t);
            let why = newfs_size_in_sectors(&mut w, sector);
            (w.join(" "), why)
        };
        let (cmd, why) = size("newfs -O 2 -f 4096 -s 28819448 /dev/vtbd1p3.eli", 4096);
        assert_eq!(cmd, "newfs -O 2 -f 4096 -s 3602431 /dev/vtbd1p3.eli");
        assert_eq!(
            why.unwrap(),
            "dumpfs's -s 28819448 is in 512-byte units, and newfs counts this device's 4096-byte sectors: -s 3602431"
        );
        // 512-byte sectors (the guest's p4): the source's own number.
        assert_eq!(
            size("newfs -O 2 -U -s 1050616 /dev/vtbd1p4.eli", 512),
            (
                "newfs -O 2 -U -s 1050616 /dev/vtbd1p4.eli".to_string(),
                None
            )
        );
        // Not a whole number of sectors: down, never up.
        let (cmd, why) = size("newfs -s 28819455 /dev/vtbd1p3.eli", 4096);
        assert_eq!(cmd, "newfs -s 3602431 /dev/vtbd1p3.eli");
        assert!(why.unwrap().ends_with("-s 3602431, rounded down (28819455 of them isn't a whole number of 4096-byte sectors, and newfs must not be given more than the device holds)"));
        // Nothing to change: no -s, no number after it, not a number.
        for t in [
            "newfs -O 2 -U /dev/vtbd1p3.eli",
            "newfs -O 2 -s",
            "newfs -s all /dev/vtbd1p3.eli",
        ] {
            assert_eq!(size(t, 4096), (t.to_string(), None), "{t}");
        }
    }

    /// `DragonFly`'s rescue image, shrunk: slice 2 a disklabel64 (in its second
    /// sector) named NAME.
    fn dragonfly_stick() -> Vec<u8> {
        let mut img = vec![0u8; 2048 * 512];
        mbr_entry(&mut img[..512], 1, 0x80, 0x6c, 64, 1024);
        let l = &mut img[65 * 512..66 * 512];
        l[0..4].copy_from_slice(&0xc446_4c59u32.to_le_bytes());
        l[72..72 + L64_NAME.len()].copy_from_slice(L64_NAME.as_bytes());
        img
    }

    #[test]
    fn the_dragonfly_stick_holds_root_by_its_label() {
        // Its / is /dev/part-by-label/NAME.a (defect c).
        let t = Tree::new("other-load-dfly");
        t.file("/dev/vbd0", dragonfly_stick())
            .file("/dev/vbd1", vec![0u8; 2048 * 512]);
        let info = |n: &str| {
            format!(
                "/dev/{n}        blksize=512  offset=0x000000000000 size=0x000000100000 1.00 MB\n"
            )
        };
        let r = FakeRunner::default()
            .with("sysctl -n kern.disks", "vbd0 vbd1")
            .with("diskinfo /dev/vbd0", &info("vbd0"))
            .with("diskinfo /dev/vbd1", &info("vbd1"))
            .with("mount -p", &format!("/dev/part-by-label/{L64_NAME}.a\t/\tufs\tro,noatime\t0 0\ntmpfs\t/tmp\ttmpfs\trw\t0 0\n"));
        let s = Sys::new(t.root(), Box::new(r), true);
        let sys = scan(&s, Family::DragonFly, &opts(), &[]);
        let stick = sys.disk("vbd0").unwrap();
        assert!(stick.holds_root, "{:?}", stick.in_use);
        assert!(
            stick.in_use.iter().any(|u| u == "vbd0s2a is mounted at /"),
            "{:?}",
            stick.in_use
        );
        assert!(!sys.disk("vbd1").unwrap().holds_root);
    }

    #[test]
    fn the_illumos_stick_is_the_boot_medium_by_its_config_partition() {
        // illumos' rescue image: an EFI label (GPT) whose 4th entry, slice
        // s3, is the config partition, and / the RAM disk, so nothing
        // mounted names the stick (defect b).
        use crate::parttable::build::{GptSpec, write_gpt};
        let mut img = vec![0u8; 2048 * 512];
        const DATA: &str = "ebd0a0a2-b9e5-4433-87c0-68b6b72699c7";
        write_gpt(
            &mut img,
            512,
            &GptSpec {
                disk_guid: "11111111-2222-3333-4444-555555555555",
                parts: vec![
                    (
                        "c12a7328-f81f-11d2-ba4b-00a0c93ec93b",
                        "00000000-0000-0000-0000-000000000001",
                        34,
                        99,
                        0,
                        "esp",
                    ),
                    (
                        DATA,
                        "00000000-0000-0000-0000-000000000002",
                        100,
                        199,
                        0,
                        "two",
                    ),
                    (
                        DATA,
                        "00000000-0000-0000-0000-000000000003",
                        200,
                        899,
                        0,
                        "three",
                    ),
                    (
                        DATA,
                        "00000000-0000-0000-0000-000000000004",
                        900,
                        1923,
                        0,
                        "config",
                    ),
                ],
            },
        );
        img[900 * 512..1924 * 512].copy_from_slice(&crate::probe::fat::sample::fat16(
            1024,
            0x0123_4567,
            STICK_CONFIG_LABEL,
        ));
        let t = Tree::new("other-load-illumos");
        t.file("/dev/rdsk/c1t0d0p0", img)
            .file("/dev/rdsk/c2t0d0p0", vec![0u8; 2048 * 512]);
        let r = FakeRunner::default()
            .with("diskinfo -Hp", "SCSI\tc1t0d0\tQEMU\tHARDDISK\t1048576\tno\tno\nSCSI\tc2t0d0\tQEMU\tHARDDISK\t1048576\tno\tno\n");
        t.file(
            "/etc/mnttab",
            "/devices/ramdisk:a\t/\tufs\trw,nologging\t0\nswap\t/tmp\ttmpfs\txattr\t0\n",
        );
        let s = Sys::new(t.root(), Box::new(r), true);
        let sys = scan(&s, Family::Illumos, &opts(), &[]);
        let stick = sys.disk("c1t0d0").unwrap();
        assert!(
            stick.parts.iter().any(|p| p.name == "c1t0d0s3"),
            "{:?}",
            stick.parts.iter().map(|p| &p.name).collect::<Vec<_>>()
        );
        assert!(
            stick
                .signatures
                .iter()
                .any(|s| s.starts_with("c1t0d0s3: vfat")),
            "{:?}",
            stick.signatures
        );
        assert!(stick.boot_medium && !stick.holds_root, "{:?}", stick.in_use);
        let other = sys.disk("c2t0d0").unwrap();
        assert!(!other.boot_medium && !other.holds_root && other.blank());
    }

    /// What a shell makes of SCRIPT: its syntax checked (sh -n).
    fn parses(script: &str) -> bool {
        std::process::Command::new("sh")
            .arg("-n")
            .arg("-c")
            .arg(script)
            .status()
            .unwrap()
            .success()
    }

    /// `RustAudit1` H9-04: a --target with a space, quotes, $, a backtick and
    /// a newline, planned for each BSD's and illumos' corpus dump, is quoted
    /// in every sh -c script: no script holds it raw (quoted, its ' is
    /// '\'') and each one parses.  A UFS without .snap (ghostbsd26) has its
    /// .snap command so, a geli guest its passphrase prompt, and illumos its
    /// inactive boot environments' unmounts and a pending activation (the
    /// corpus' dumps given the sources a dump of now has).
    #[test]
    fn sh_scripts_quote_a_hostile_target() {
        use crate::load::{Parsed, Stage, commands, target::Mapping};
        let hostile = "/mnt/new d'isk\"$x`y`\nz";
        for g in [
            "freebsd15",
            "freebsd15-geli",
            "freebsd15-geli-ufs",
            "freebsd15-mirror",
            "ghostbsd26",
            "netbsd11",
            "openbsd8",
            "omnios58",
            "omnios60",
            "oi2610",
            "oi2610-bios",
            "dragonfly6",
            "alpinebsd",
        ] {
            let text = std::fs::read_to_string(format!(
                "{}/tests/corpus/{g}/src.json",
                env!("CARGO_MANIFEST_DIR")
            ))
            .unwrap();
            let mut v = crate::json::parse(&text).unwrap();
            if Family::of_layout(&v) == Some(Family::Illumos) {
                let st = v.get_mut("storage").unwrap();
                let (_, src, _) = crate::zfs_be::dump_sources_illumos(st);
                if let Some(b) = src.first() {
                    st.at_mut(&["zfs", "tools", "imported_pools"])
                        .and_then(|p| match p {
                            Value::Arr(a) => a[0].get_mut("properties"),
                            _ => None,
                        })
                        .unwrap()
                        .put("bootfs", b.source.as_str());
                    let list: Vec<Value> = src.iter().map(|b| b.to_json()).collect();
                    st.put("backup_sources", list);
                }
            }
            let l = Layout::from_json(v).unwrap();
            let pairs = l
                .disks
                .iter()
                .map(|d| (d.name.clone(), d.name.clone()))
                .collect();
            let Ok(Parsed::Run(o)) =
                crate::load::parse_args(&["l.json".into(), "--target".into(), hostile.into()])
            else {
                unreachable!()
            };
            let b = commands::build(
                &l,
                &o,
                &Mapping {
                    pairs,
                    ..Mapping::default()
                },
            );
            let mut n = 0;
            for s in Stage::ALL {
                for c in b
                    .stage(s)
                    .iter()
                    .filter(|c| c.argv.len() > 2 && c.argv[0] == "sh" && c.argv[1] == "-c")
                {
                    let script = &c.argv[2];
                    assert!(!script.contains(hostile), "{g} {}: {script}", s.name());
                    assert!(parses(script), "{g} {}: {script}", s.name());
                    n += usize::from(script.contains("new d"));
                }
            }
            assert!(n > 0, "{g}: no sh -c script names the target");
        }
        // NetBSD's ESP by its GPT name.
        let e = esp_loader("NAME=EFI sys'part", "/var/run/bko-holt/esp");
        assert!(
            e.contains("mount -t msdos 'NAME=EFI sys'\\''part' /var/run/bko-holt/esp &&"),
            "{e}"
        );
        assert!(parses(&e));
        assert_eq!(
            esp_loader("NAME=EFI", "/m"),
            "mkdir -p /m && mount -t msdos NAME=EFI /m && mkdir -p /m/EFI/BOOT && cp /usr/mdec/bootx64.efi /m/EFI/BOOT/BOOTX64.EFI; s=$?; umount /m; exit $s"
        );
    }

    /// alpinebsd's corpus dump: NetBSD on a GPT (ld0: EFI, swap, `AlpineBSD`).
    fn alpinebsd() -> Layout {
        let text = std::fs::read_to_string(format!(
            "{}/tests/corpus/alpinebsd/src.json",
            env!("CARGO_MANIFEST_DIR")
        ))
        .unwrap();
        Layout::from_json(crate::json::parse(&text).unwrap()).unwrap()
    }

    /// `RustAudit1` H9-03: a NetBSD GPT entry with no name is its wedge's
    /// GUID-named node (`dkwedge_gpt.c`), in lower case, never /dev/wd1mbrN;
    /// a named one is NAME=its name, and an MBR's partition stays as it was.
    #[test]
    fn an_unnamed_gpt_entry_is_its_guid() {
        let mut l = alpinebsd();
        let d = &mut l.disks[0];
        assert_eq!(part_node(Family::NetBsd, d, "wd1", 3), "NAME=AlpineBSD");
        d.parts[2].label = None;
        d.parts[2].uuid = Some("BC000000-0000-4000-8000-000000000004".into());
        assert_eq!(
            part_node(Family::NetBsd, d, "wd1", 3),
            "NAME=bc000000-0000-4000-8000-000000000004"
        );
        // Format and mount go there too.
        use crate::load::{Stage, commands, target::Mapping};
        let b = commands::build(
            &l,
            &opts(),
            &Mapping {
                pairs: vec![("ld0".into(), "wd1".into())],
                ..Mapping::default()
            },
        );
        let words: Vec<String> = [Stage::Format, Stage::Mount]
            .iter()
            .flat_map(|s| b.stage(*s).iter().map(|c| c.argv.join(" ")))
            .collect();
        assert!(
            words.iter().any(|w| w.starts_with("newfs ")
                && w.ends_with(" NAME=bc000000-0000-4000-8000-000000000004")),
            "{words:?}"
        );
        assert!(words.iter().all(|w| !w.contains("mbr")), "{words:?}");
        // Neither a name nor a GUID: as before.
        l.disks[0].parts[2].uuid = None;
        assert_eq!(
            part_node(Family::NetBsd, &l.disks[0], "wd1", 3),
            "/dev/wd1mbr3"
        );
    }

    /// `RustAudit1` H9-02: a disk that isn't a target with a wedge of the name
    /// a target partition is to have (the source's own wd0, attached) is a
    /// problem; the target's own wedges, another name, or a layout that
    /// isn't NetBSD's are none.
    #[test]
    fn a_wedge_name_on_another_disk_is_refused() {
        let l = alpinebsd();
        let pairs = vec![("ld0".to_string(), "wd1".to_string())];
        let wedges = "/dev/rwd0: 3 wedges:\ndk0: EFI, 262144 blocks at 2048, type: msdos\ndk1: swap, 1048576 blocks at 264192, type: swap\ndk2: AlpineBSD, 31457280 blocks at 1312768, type: ffs\n";
        let sys = |w0: &str, w1: &str| {
            let r = FakeRunner::default()
                .with("sysctl -n hw.disknames", "wd0 wd1 dk0 dk1 dk2 cd0")
                .with("dkctl wd0 listwedges", w0)
                .with("dkctl wd1 listwedges", w1);
            Sys::new("/nonexistent", Box::new(r), true)
        };
        let p = wedge_clashes(&l, &pairs, &sys(wedges, ""));
        assert_eq!(p.len(), 3, "{p:?}");
        assert!(p[2].starts_with("ld0 -> /dev/wd1: dk2's wedge is to be named AlpineBSD, and wd0, which isn't a target, has a wedge of that name (dk2): "), "{p:?}");
        assert!(
            p.iter()
                .all(|x| x.code == crate::load::codes::ProblemCode::WedgeClash
                    && x.str_field("disk") == Some("ld0")
                    && x.str_field("target") == Some("wd1")),
            "{p:?}"
        );
        // On the target itself: an earlier run's, or what --erase deletes.
        assert!(wedge_clashes(&l, &pairs, &sys("", wedges)).is_empty());
        assert!(
            wedge_clashes(
                &l,
                &pairs,
                &sys("dk0: other, 2048 blocks at 2048, type: ffs\n", "")
            )
            .is_empty()
        );
        // Not NetBSD's layout.
        let mut fb = l.clone();
        fb.v = crate::json::parse(r#"{"os": {"family": "freebsd"}}"#).unwrap();
        assert!(wedge_clashes(&fb, &pairs, &sys(wedges, "")).is_empty());
    }

    /// A listing that gives no answer isn't "no wedge of that name": a disk
    /// dkctl doesn't answer for, a cgd, ccd, raid or vnd unit too, and
    /// hw.disknames without an answer are refused.  A CD, floppy or RAM disk,
    /// an LVM or ZFS volume, a snapshot, a drive with no medium, and a system
    /// without dkctl (not NetBSD) aren't.
    #[test]
    fn wedges_that_cant_be_listed_are_refused() {
        let l = alpinebsd();
        let pairs = vec![("ld0".to_string(), "wd1".to_string())];
        let clashes = |r: FakeRunner| {
            let calls = r.calls.clone();
            let p = wedge_clashes(&l, &pairs, &Sys::new("/nonexistent", Box::new(r), true));
            let asked = |cmd: &str| calls.borrow().iter().filter(|c| *c == cmd).count();
            (
                p,
                asked("sysctl -n hw.disknames"),
                asked("dkctl cd0 listwedges"),
            )
        };
        let none = "no wedges configured\n";
        let named = |names: &str| FakeRunner::default().with("sysctl -n hw.disknames", names);
        for (disk, way) in [
            ("wd0", "disconnect wd0"),
            ("sd10", "disconnect sd10"),
            ("ld0", "disconnect ld0"),
            ("cgd0", "close cgd0 (cgdconfig -u cgd0)"),
            ("ccd0", "close ccd0 (ccdconfig -u ccd0)"),
            ("raid1", "close raid1 (raidctl -u raid1)"),
            ("vnd0", "close vnd0 (vndconfig -u vnd0)"),
        ] {
            let r = named(&format!(
                "{disk} wd1 wd2 dk0 cd0 fd0 md0 dm0 vg0-data vg0-lv1 tank/vol tank/vol1 fss0"
            ));
            let r = r.with("dkctl wd2 listwedges", none);
            let (p, _, cd) = clashes(r.exits(&format!("dkctl {disk} listwedges"), 1));
            assert_eq!(p.len(), 1, "{disk}: {p:?}");
            assert!(
                p[0].starts_with(&format!(
                    "ld0 -> /dev/wd1: `dkctl {disk} listwedges` gives no answer, so {disk}, which isn't a target, may have a wedge "
                )) && p[0].ends_with(&format!("; {way}, or try again, first")),
                "{p:?}"
            );
            assert!(
                p[0].code == crate::load::codes::ProblemCode::WedgeClash
                    && p[0].str_field("disk") == Some("ld0")
                    && p[0].str_field("target") == Some("wd1"),
                "{p:?}"
            );
            // Not asked again where no answer doesn't count.
            assert_eq!(cd, 1, "{disk}");
        }
        // The disks that do answer are still looked at.
        let r = named("wd0 wd1 sd0").with(
            "dkctl sd0 listwedges",
            "dk0: AlpineBSD, 2048 blocks at 2048, type: ffs\n",
        );
        let (p, ..) = clashes(r);
        assert_eq!(p.len(), 2, "{p:?}");
        assert!(
            p.iter()
                .any(|x| x.contains("sd0, which isn't a target, has a wedge of that name (dk0)"))
        );
        // No list of the disks at all, asked twice.
        let (p, asked, _) = clashes(FakeRunner::default());
        assert_eq!((p.len(), asked), (1, 2), "{p:?}");
        assert!(
            p[0].starts_with("ld0 -> /dev/wd1: `sysctl -n hw.disknames` gives no answer, so "),
            "{p:?}"
        );
        // A card reader with no card; a disk that fails.
        for (why, refused) in [
            ("Operation not supported by device", 0),
            ("Device not configured", 1),
            ("Input/output error", 1),
        ] {
            let mut r = named("wd1 sd0").exits("dkctl sd0 listwedges", 1);
            r.errs.insert(
                "dkctl sd0 listwedges".into(),
                format!("dkctl: sd0: {why}\n"),
            );
            assert_eq!(clashes(r).0.len(), refused, "{why}");
        }
        // No dkctl: not NetBSD, whatever sysctl says.
        assert!(clashes(named("wd0 wd1").without("dkctl")).0.is_empty());
        assert!(clashes(FakeRunner::default().without("dkctl")).0.is_empty());
    }

    /// `RustAudit1` HD3-02: GPT names needn't be unique.  On one disk the
    /// kernel names the first entry by its name and a later one of the same
    /// name by its GUID (dk.c refuses, EEXIST; `dkwedge_gpt.c` retries), so
    /// that later one's node is its GUID-named wedge, and format and mount go
    /// there, not to the first entry's.  Across two targets which wedge gets
    /// the name depends on the order the disks' wedges are made: refused, one
    /// problem per clash; so is a later entry with no GUID to fall back on.
    #[test]
    fn duplicate_gpt_names_are_told_apart_or_refused() {
        use crate::load::{Stage, commands, target::Mapping};
        let sys = || {
            let r = FakeRunner::default()
                .with("sysctl -n hw.disknames", "wd0 wd1 wd2 cd0")
                .with("dkctl wd0 listwedges", "")
                .with("dkctl wd2 listwedges", "");
            Sys::new("/nonexistent", Box::new(r), true)
        };
        // One disk: the ESP's name on the FFS root too.
        let mut l = alpinebsd();
        l.disks[0].parts[2].label = l.disks[0].parts[0].label.clone();
        let d = &l.disks[0];
        assert_eq!(part_node(Family::NetBsd, d, "wd1", 1), "NAME=EFI");
        assert_eq!(
            part_node(Family::NetBsd, d, "wd1", 3),
            "NAME=bc000000-0000-4000-8000-000000000004"
        );
        let pairs = vec![("ld0".to_string(), "wd1".to_string())];
        assert!(wedge_clashes(&l, &pairs, &sys()).is_empty());
        let b = commands::build(
            &l,
            &opts(),
            &Mapping {
                pairs: pairs.clone(),
                ..Mapping::default()
            },
        );
        let words: Vec<String> = [Stage::Format, Stage::Mount]
            .iter()
            .flat_map(|s| b.stage(*s).iter().map(|c| c.argv.join(" ")))
            .collect();
        assert!(
            words.iter().any(|w| w.starts_with("newfs ")
                && w.ends_with(" NAME=bc000000-0000-4000-8000-000000000004")),
            "{words:?}"
        );
        assert!(
            words
                .iter()
                .all(|w| !(w.starts_with("newfs ") && w.ends_with(" NAME=EFI"))),
            "{words:?}"
        );
        // And the root is mounted from that wedge, not from the ESP's.
        assert!(
            words.iter().any(|w| w.starts_with("mount -t ffs ")
                && w.contains(" NAME=bc000000-0000-4000-8000-000000000004 /mnt/bko-target")),
            "{words:?}"
        );
        assert!(
            words
                .iter()
                .all(|w| !(w.starts_with("mount -t ffs ") && w.contains(" NAME=EFI "))),
            "{words:?}"
        );
        // A later entry of that name with no GUID: no wedge at all.
        l.disks[0].parts[2].uuid = None;
        let p = wedge_clashes(&l, &pairs, &sys());
        assert_eq!(p.len(), 1, "{p:?}");
        assert!(
            p[0].starts_with(
                "ld0 -> /dev/wd1: dk2's GPT name is EFI, as dk0's is, and it has no GUID"
            ),
            "{p:?}"
        );
        // Two targets sharing a name: one problem, for the second.
        let mut l = alpinebsd();
        let mut d1 = l.disks[0].clone();
        d1.name = "ld1".into();
        for (p, (name, label)) in
            d1.parts
                .iter_mut()
                .zip([("dk3", "EFI1"), ("dk4", "swap1"), ("dk5", "AlpineBSD")])
        {
            p.name = name.into();
            p.label = Some(label.into());
            p.uuid = p.uuid.as_ref().map(|u| u.replacen("bc", "bd", 1));
        }
        l.disks.push(d1);
        let pairs = vec![
            ("ld0".to_string(), "wd1".to_string()),
            ("ld1".to_string(), "wd2".to_string()),
        ];
        let p = wedge_clashes(&l, &pairs, &sys());
        assert_eq!(p.len(), 1, "{p:?}");
        assert!(
            p[0].starts_with(
                "ld1 -> /dev/wd2: dk5's wedge is to be named AlpineBSD, as dk2's on /dev/wd1 is"
            ),
            "{p:?}"
        );
        assert!(
            p[0].code == crate::load::codes::ProblemCode::WedgeClash
                && p[0].str_field("disk") == Some("ld1")
                && p[0].str_field("target") == Some("wd2"),
            "{p:?}"
        );
        // Distinct names on the two: none.
        l.disks[1].parts[2].label = Some("AlpineBSD1".into());
        assert!(wedge_clashes(&l, &pairs, &sys()).is_empty());
    }

    /// A GPT entry's GUID, first sector, sectors and name.
    type Entry = (&'static str, u64, u64, &'static str);

    const EFI: Entry = ("bc000000-0000-4000-8000-000000000002", 34, 2_097_152, "EFI");
    const SWAP: Entry = (
        "bc000000-0000-4000-8000-000000000003",
        2_097_186,
        2_097_152,
        "swap",
    );
    const ROOT: Entry = (
        "bc000000-0000-4000-8000-000000000004",
        6_291_490,
        27_262_909,
        "AlpineBSD",
    );
    const NONE: &str = "00000000-0000-0000-0000-000000000000";
    /// One made since the dump, in an entry that was empty, with ROOT's name.
    const NEW: Entry = (
        "bc000000-0000-4000-8000-000000000005",
        4_194_338,
        2_097_152,
        "AlpineBSD",
    );

    /// alpinebsd's dump with an empty third entry, whose place NEW takes, of a
    /// disk with the entries EFI, SWAP and ROOT.
    fn alpinebsd_with_room() -> Layout {
        let mut v = alpinebsd().v;
        let parts = v.at_mut(&["storage", "disks", "0", "partitions"]);
        let parts = parts.and_then(Value::as_array_mut).unwrap();
        for (p, (n, e)) in parts.iter_mut().zip([(1_u64, EFI), (2, SWAP), (4, ROOT)]) {
            p.put("number", n);
            p.put("sectors", e.2);
            p.put("end_lba", p.get_u64("start_lba").unwrap() + e.2 - 1);
            p.put("uuid", e.0);
        }
        Layout::from_json(v).unwrap()
    }

    /// What dkctl lists for the wedges (name, sectors, first sector).
    fn listed(wedges: &[(&str, u64, u64)]) -> String {
        let n = wedges.len();
        let line = |(i, (name, len, at)): (usize, &(&str, u64, u64))| {
            format!("dk{i}: {name}, {len} blocks at {at}, type: ffs\n")
        };
        let lines: String = wedges.iter().enumerate().map(line).collect();
        format!("/dev/rsdq: {n} wedges:\n{lines}")
    }

    /// `load --only ONLY --erase` of L in place, on a disk with the GPT
    /// entries NOW, by number (none: a blank one), whose wedges dkctl says are
    /// SAID: the steps of that stage, and the plan's problems.
    fn on_wedges(
        l: &Layout,
        now: &[(u32, Entry)],
        said: &str,
        only: crate::load::Stage,
    ) -> (Vec<String>, Vec<String>) {
        use crate::parttable::build::{GptSpec, write_gpt};
        // (An entry of no type is empty.)
        let part = |n: u32| match now.iter().find(|e| e.0 == n) {
            Some((_, e)) => {
                let ty = l.disks[0].parts[(n as usize - 1).min(2)].ptype.as_str();
                (ty, e.0, e.1, e.1 + e.2 - 1, 0, e.3)
            }
            None => (NONE, NONE, 0, 0, 0, ""),
        };
        let parts = (1..=now.iter().map(|e| e.0).max().unwrap_or(0)).map(part);
        let parts = parts.collect();
        let disk_guid = "bc000000-0000-4000-8000-000000000001";
        let mut img = vec![0; 1 << 20];
        if !now.is_empty() {
            write_gpt(&mut img, 512, &GptSpec { disk_guid, parts });
        }
        let t = Tree::new("wedge-in-place");
        t.file("/proc/self/mountinfo", "")
            .file("/proc/swaps", "Filename\tType\tSize\tUsed\tPriority\n")
            .disk("sdq", "8:0", &img, 512)
            .file("/sys/block/sdq/size", "33554432\n");
        // (As NetBSD's scan names them.)
        for (n, e) in now {
            t.partition(
                "sdq",
                &format!("sdq:{n}"),
                &format!("8:{n}"),
                *n,
                e.1,
                e.2,
                &[],
            );
        }
        let r = FakeRunner::default()
            .with("sysctl -n hw.disknames", "sdq")
            .with("dkctl sdq listwedges", said);
        let sys = Sys::new(t.root(), Box::new(r), true);
        let mut o = opts();
        o.maps = vec![("ld0".into(), "sdq".into())];
        (o.only, o.erase) = (Some(only), vec!["sdq".into()]);
        let p = crate::load::plan::check(l, &o, &sys);
        let steps = p.built.stage(only).iter().map(|c| c.argv.join(" "));
        // (Of the table and its wedges, not of tools this machine lacks.)
        let problems = p.problems.iter().map(ToString::to_string);
        let problems = problems.filter(|p| p.starts_with("ld0 -> /dev/sdq: "));
        (steps.collect(), problems.collect())
    }

    /// A new partition can have the GPT name of one of the dump's, and so its
    /// wedge name, and the kernel can still have the wedges of an older table
    /// (QA 28).  So a run that leaves the table as it is needs the dump's
    /// there, and its wedges; where dkctl doesn't say, only the table.
    #[test]
    fn a_table_that_stays_has_to_be_the_dumps_with_its_wedges() {
        use crate::load::Stage;
        let l = alpinebsd_with_room();
        let dumps = vec![(1, EFI), (2, SWAP), (4, ROOT)];
        let with = |more: (u32, Entry)| {
            let mut t = dumps.clone();
            t.retain(|e| e.0 != more.0);
            t.push(more);
            t
        };
        let by = |e: Entry| (e.3, e.2, e.1);
        let wedges = listed(&[by(EFI), by(SWAP), by(ROOT)]);
        let table = Some("its partition table isn't the dump's");
        let stale = Some("NetBSD's wedges of it aren't those of its partition table");
        let mut wrong = Vec::new();
        for (what, now, said, want) in [
            ("the dump's", dumps.clone(), wedges.clone(), None),
            ("dkctl doesn't say", dumps.clone(), String::new(), None),
            (
                "a blank disk",
                vec![],
                "/dev/rsdq: no wedges configured\n".into(),
                None,
            ),
            (
                "a new one of root's name",
                with((3, NEW)),
                listed(&[
                    by(EFI),
                    by(SWAP),
                    by(NEW),
                    (ROOT.0, ROOT.2, ROOT.1),
                ]),
                table,
            ),
            (
                "root moved",
                with((4, (ROOT.0, 10_485_760, 4096, ROOT.3))),
                wedges.clone(),
                table,
            ),
            (
                "root resized",
                with((4, (ROOT.0, ROOT.1, 4096, ROOT.3))),
                wedges.clone(),
                table,
            ),
            (
                "root deleted",
                vec![(1, EFI), (2, SWAP)],
                wedges.clone(),
                table,
            ),
            (
                "root's name changed",
                with((4, (ROOT.0, ROOT.1, ROOT.2, "bsd"))),
                wedges.clone(),
                table,
            ),
            (
                "another partition where root was",
                with((4, (NEW.0, ROOT.1, ROOT.2, ROOT.3))),
                wedges.clone(),
                table,
            ),
            (
                "root's wedge is of an older table",
                dumps.clone(),
                listed(&[by(EFI), by(SWAP), (ROOT.3, 4096, ROOT.1)]),
                stale,
            ),
            (
                "a wedge of root's name elsewhere",
                dumps.clone(),
                listed(&[by(EFI), by(SWAP), by(NEW)]),
                stale,
            ),
            (
                "no wedges",
                dumps.clone(),
                "/dev/rsdq: no wedges configured\n".into(),
                stale,
            ),
        ] {
            for only in [Stage::Format, Stage::Mount, Stage::Restore, Stage::Boot] {
                let (steps, problems) = on_wedges(&l, &now, &said, only);
                let as_wanted = match want {
                    None => {
                        let named = |c: &String| c.contains("NAME=AlpineBSD");
                        problems.is_empty()
                            && (steps.iter().any(named)
                                || matches!(only, Stage::Restore | Stage::Boot))
                    }
                    Some(why) => problems.len() == 1 && problems[0].contains(why),
                };
                if !as_wanted {
                    wrong.push(format!("{what}, {only:?}: {problems:?}, {steps:?}"));
                }
            }
            for only in [Stage::Status, Stage::Close, Stage::Partition] {
                let problems = on_wedges(&l, &now, &said, only).1;
                if !problems.is_empty() {
                    wrong.push(format!("{what}, {only:?}: {problems:?}"));
                }
            }
        }
        assert!(wrong.is_empty(), "{wrong:#?}");
    }

    /// OG4 C-NAMES (and `RustAudit1` H6-04's note): NetBSD's GPT partitions
    /// are named by their wedge names, NAME=W, which `part_node` gives as
    /// they are.  With hostile GPT names (a double quote, ", ", a space,
    /// '$', a backtick, a newline, a single quote, non-ASCII), every sh -c
    /// script of the plan parses and none holds a name raw; a command run
    /// as argv gets NAME=W as one word, the name as it is.  And a wedge of
    /// that name on a disk that isn't a target (dkctl's "dkN: NAME, N
    /// blocks at N, type: T", the name with its ", ") is still refused.
    #[test]
    fn hostile_wedge_names_are_quoted() {
        use crate::load::{Stage, commands, target::Mapping};
        let hostile = ["EFI \"sys\", 1", "sw$x `y`\nz", "root d'isk ☃, $HOME"];
        let mut l = alpinebsd();
        for (p, n) in l.disks[0].parts.iter_mut().zip(hostile) {
            p.label = Some(n.to_string());
        }
        let d = &l.disks[0];
        for (i, n) in hostile.iter().enumerate() {
            assert_eq!(
                part_node(Family::NetBsd, d, "wd1", i as u32 + 1),
                format!("NAME={n}")
            );
        }
        let pairs = vec![("ld0".to_string(), "wd1".to_string())];
        let b = commands::build(
            &l,
            &opts(),
            &Mapping {
                pairs: pairs.clone(),
                ..Mapping::default()
            },
        );
        let (mut scripts, mut argv_names) = (0, Vec::new());
        for s in Stage::ALL {
            for c in b.stage(s) {
                if c.argv.len() > 2 && c.argv[0] == "sh" && c.argv[1] == "-c" {
                    let script = &c.argv[2];
                    // Raw only inside its own quoting, and never with its '.
                    for n in hostile {
                        assert!(
                            !script.contains(n) || script.contains(&q(&format!("NAME={n}"))),
                            "{}: {script}",
                            s.name()
                        );
                    }
                    assert!(!script.contains(hostile[2]), "{}: {script}", s.name());
                    assert!(parses(script), "{}: {script}", s.name());
                    scripts += usize::from(script.contains("NAME="));
                } else {
                    argv_names.extend(
                        c.argv
                            .iter()
                            .filter_map(|a| a.strip_prefix("NAME="))
                            .map(str::to_string),
                    );
                }
            }
        }
        assert!(scripts > 0, "no sh -c script names a wedge");
        assert!(!argv_names.is_empty(), "no argv names a wedge");
        assert!(
            argv_names.iter().all(|a| hostile.contains(&a.as_str())),
            "{argv_names:?}"
        );
        // Another disk's wedge of the root's name: refused, by its name.
        let w0 = format!(
            "/dev/rwd0: 1 wedge:\ndk2: {}, 31457280 blocks at 1312768, type: ffs\n",
            hostile[2]
        );
        let r = FakeRunner::default()
            .with("sysctl -n hw.disknames", "wd0 wd1 dk2")
            .with("dkctl wd0 listwedges", &w0)
            .with("dkctl wd1 listwedges", "");
        let p = wedge_clashes(&l, &pairs, &Sys::new("/nonexistent", Box::new(r), true));
        assert_eq!(p.len(), 1, "{p:?}");
        assert!(
            p[0].text.contains(&format!(
                "dk2's wedge is to be named {}, and wd0, which isn't a target, has a wedge of that name (dk2)",
                hostile[2]
            )),
            "{p:?}"
        );
    }

    #[test]
    fn label64_names() {
        use crate::bytes::MemSource;
        let img = dragonfly_stick();
        assert_eq!(
            label64_name(&MemSource(img[64 * 512..1088 * 512].to_vec())).as_deref(),
            Some(L64_NAME)
        );
        assert_eq!(label64_name(&MemSource(vec![0u8; 8192])), None);
    }

    /// The source's FAT media byte (dump's hex text, "0xf0" on FreeBSD's
    /// ESPs) is kept, as Linux's mkfs.fat -M keeps it (`RustAudit1` H7-09);
    /// a dump without one adds nothing.
    #[test]
    fn newfs_msdos_keeps_the_sources_media_byte() {
        let c = crate::json::parse(r#"{"type": "vfat", "fat_bits": 32, "uuid": "BC00-0001", "cluster_size": 512, "bytes_per_sector": 512, "media": "0xf0"}"#).unwrap();
        assert_eq!(
            newfs_msdos("/dev/vtbd0p1", &c, None).join(" "),
            "newfs_msdos -F 32 -I 0xBC000001 -c 1 -m 0xf0 /dev/vtbd0p1"
        );
        let c = crate::json::parse(r#"{"type": "vfat", "fat_bits": 16, "media": 248}"#).unwrap();
        assert_eq!(
            newfs_msdos("/dev/dk0", &c, None).join(" "),
            "newfs_msdos -F 16 -m 0xf8 /dev/dk0"
        );
        let c =
            crate::json::parse(r#"{"type": "vfat", "fat_bits": 32, "uuid": "BC00-0001"}"#).unwrap();
        assert_eq!(
            newfs_msdos("/dev/vtbd0p1", &c, None).join(" "),
            "newfs_msdos -F 32 -I 0xBC000001 /dev/vtbd0p1"
        );
    }

    /// `MidnightBSD`'s installer's ESP as the X13's dump has it (2026-12-28):
    /// told only its size, `newfs_msdos` chose other reserved sectors.
    #[test]
    fn newfs_msdos_keeps_the_reserved_sectors_on_freebsd() {
        let c = crate::json::parse(r#"{"type": "vfat", "fat_bits": 16, "uuid": "E9D5-081D", "label": null, "bytes_per_sector": 512, "sectors_per_cluster": 32, "cluster_size": 16384, "reserved_sectors": 1, "fats": 2, "media": "0xf0", "root_entries": 512}"#).unwrap();
        assert_eq!(
            newfs_msdos("/dev/nda0p1", &c, Some(Family::FreeBsd)).join(" "),
            "newfs_msdos -F 16 -I 0xE9D5081D -c 32 -m 0xf0 -r 1 -n 2 -e 512 /dev/nda0p1"
        );
        let c = crate::json::parse(r#"{"type": "vfat", "fat_bits": 32, "cluster_size": 512, "bytes_per_sector": 512, "reserved_sectors": 32, "fats": 2, "root_entries": 0}"#).unwrap();
        assert_eq!(
            newfs_msdos("/dev/nda0p1", &c, Some(Family::FreeBsd)).join(" "),
            "newfs_msdos -F 32 -c 1 -r 32 -n 2 /dev/nda0p1"
        );
        // What FreeBSD's refuses for FAT32 (15.2, on the X13), and what it takes.
        for (n, r) in [(1, ""), (2, ""), (3, "-r 3 ")] {
            let c = crate::json::parse(&format!(r#"{{"type": "vfat", "fat_bits": 32, "reserved_sectors": {n}, "fats": 2}}"#)).unwrap();
            assert_eq!(
                newfs_msdos("/dev/nda0p1", &c, Some(Family::FreeBsd)).join(" "),
                format!("newfs_msdos -F 32 {r}-n 2 /dev/nda0p1")
            );
        }
    }

    /// The boot stage's word on an ESP no firmware would start: silent with
    /// EFI/BOOT there, in any case, or a firmware entry for its GUID.
    #[test]
    fn an_esp_no_firmware_would_start_is_said() {
        let t = std::env::temp_dir().join(format!("bko-bsd-efi-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&t);
        std::fs::create_dir_all(t.join("bin")).unwrap();
        for d in ["a/efi/freebsd", "b/EFI/Boot", "c"] {
            std::fs::create_dir_all(t.join(d)).unwrap();
        }
        std::fs::write(t.join("a/efi/freebsd/loader.efi"), "x").unwrap();
        std::fs::write(t.join("b/EFI/Boot/bootx64.efi"), "x").unwrap();
        let tool = t.join("bin/efibootmgr");
        std::fs::write(&tool, "#!/bin/sh\necho ' Boot0001* FreeBSD HD(1,GPT,cc06ee16-0258-11f2-9483-84a9389f6652,0x28,0x82000)'\n").unwrap();
        std::fs::set_permissions(&tool, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
        let path = format!("{}:{}", t.join("bin").display(), std::env::var("PATH").unwrap());
        let said = |esps: &[(&str, &str)]| {
            let mut c = std::process::Command::new("sh");
            c.args(["-c", FREEBSD_EFI, "sh"]).env("PATH", &path);
            for (d, guid) in esps {
                c.arg(t.join(d)).args(["nda0p1", guid]);
            }
            let o = c.output().unwrap();
            assert!(o.status.success());
            String::from_utf8(o.stderr).unwrap()
        };
        let w = said(&[("a", "11111111-0258-11f2-9483-84a9389f6652")]);
        assert!(w.starts_with("warning: ") && w.ends_with("efibootmgr -a -c -l nda0p1:/efi/freebsd/loader.efi -L FreeBSD\n"), "{w}");
        assert_eq!(said(&[("a", "CC06EE16-0258-11F2-9483-84A9389F6652")]), "");
        // (No loader at all: nothing to make an entry for.)
        assert_eq!(said(&[("c", "11111111-0258-11f2-9483-84a9389f6652")]), "");
        assert_eq!(said(&[("b", "11111111-0258-11f2-9483-84a9389f6652")]), "");
        assert_eq!(said(&[("a", "11111111-0258-11f2-9483-84a9389f6652"), ("b", "2222")]), "");
        std::fs::remove_dir_all(&t).unwrap();
    }

    /// `OmniOS`' and `OpenIndiana`'s ESP (the corpus dumps' content): mkfs -F
    /// pcfs makes it as the source's, nothing to set after and nothing lost;
    /// FreeBSD's (`newfs_msdos`'s: volume ID, media 0xF0, OEM name BSD4.4, no
    /// label, 40 hidden sectors) gets those four set by fat-set, the label
    /// said.
    #[test]
    fn mkfs_pcfs_makes_illumos_own_esp_and_sets_the_rest() {
        let omnios = crate::json::parse(r#"{"type": "vfat", "uuid": "0000-0000", "label": "NONAME", "version": "FAT32", "fat_bits": 32, "bytes_per_sector": 512, "sectors_per_cluster": 1, "cluster_size": 512, "reserved_sectors": 32, "fats": 2, "fat_sectors": 4064, "total_sectors": 524288, "size_bytes": 268435456, "hidden_sectors": 0, "media": "0xf8", "oem_name": "MSWIN4.1", "backup_boot_sector": 6, "boot_sector_label": "NONAME"}"#).unwrap();
        let part = crate::json::parse(r#"{"sectors": 524288, "size_bytes": 268435456}"#).unwrap();
        let f = mkfs_pcfs("/dev/dsk/c3t0d0s0", &omnios, &part).unwrap();
        assert_eq!(
            f.mkfs.argv.join(" "),
            "mkfs -F pcfs -o nofdisk,size=524288,fat=32,spc=1,reserve=32,b=NONAME /dev/rdsk/c3t0d0s0"
        );
        assert_eq!(
            f.mkfs.stdin.as_deref(),
            Some(""),
            "not a terminal: mkfs_pcfs asks nothing"
        );
        assert_eq!(
            (fat_set_args(&f.set), f.lost.len()),
            (None, 0),
            "{:?}",
            f.lost
        );
        let freebsd = crate::json::parse(r#"{"type": "vfat", "fat_bits": 32, "uuid": "BC00-0001", "label": null, "bytes_per_sector": 512, "sectors_per_cluster": 1, "reserved_sectors": 32, "fats": 2, "total_sectors": 532480, "hidden_sectors": 40, "media": "0xf0", "oem_name": "BSD4.4"}"#).unwrap();
        let f = mkfs_pcfs(
            "/dev/dsk/c3t0d0s0",
            &freebsd,
            &crate::json::parse(r#"{"sectors": 532480}"#).unwrap(),
        )
        .unwrap();
        // Its hidden sectors by fat-set, not hidden=, which moves the FAT.
        assert_eq!(
            f.mkfs.argv[4],
            "nofdisk,size=532480,fat=32,spc=1,reserve=32"
        );
        assert_eq!(
            fat_set_args(&f.set).unwrap().join(" "),
            "--id BC00-0001 --media 0xf0 --oem BSD4.4 --hidden 40"
        );
        assert_eq!(
            (f.node.as_str(), fat_set_words(&f.set).as_str()),
            (
                "/dev/rdsk/c3t0d0s0",
                "volume ID, media byte, OEM name and hidden sectors"
            )
        );
        assert_eq!(
            f.lost,
            ["label (the source's FAT has none; it writes NONAME)"]
        );
        // What it can't be told: a comma or lower case in the label, 1 FAT.
        let odd = crate::json::parse(r#"{"type": "vfat", "fat_bits": 16, "label": "a,b", "fats": 1, "root_entries": 256, "total_sectors": 9000, "bytes_per_sector": 512}"#).unwrap();
        let f = mkfs_pcfs(
            "/dev/dsk/c1t0d0s1",
            &odd,
            &crate::json::parse(r#"{"sectors": 8192}"#).unwrap(),
        )
        .unwrap();
        assert_eq!(f.mkfs.argv[4], "nofdisk,size=8192,fat=16");
        assert_eq!(f.lost.len(), 3, "{:?}", f.lost);
        // A lower-case label: its letters, upper-cased as mkfs_pcfs would.
        let lower = crate::json::parse(r#"{"type": "vfat", "fat_bits": 16, "label": "esp", "total_sectors": 8192, "bytes_per_sector": 512}"#).unwrap();
        let f = mkfs_pcfs("/dev/dsk/c1t0d0s1", &lower, &Value::Null).unwrap();
        assert_eq!(
            (f.mkfs.argv[4].as_str(), f.lost.as_slice()),
            (
                "nofdisk,size=8192,fat=16,b=ESP",
                &["label's case (\"esp\": it writes \"ESP\")".to_string()][..]
            )
        );
        let big = crate::json::parse(
            r#"{"type": "vfat", "fat_bits": 32, "bytes_per_sector": 4096, "total_sectors": 9000}"#,
        )
        .unwrap();
        assert!(
            mkfs_pcfs("/dev/dsk/c1t0d0s1", &big, &Value::Null)
                .unwrap_err()
                .contains("4096-byte sectors")
        );
    }

    /// Haiku's fat add-on picks the cluster size by the partition's size,
    /// as mkdos.cpp does, and refuses a FAT32 under 32.5 MB.
    #[test]
    fn haiku_fat_cluster_sizes() {
        const M: u64 = 1 << 20;
        assert_eq!(haiku_fat_spc(32, 260 * M), 1);
        assert_eq!(haiku_fat_spc(32, 532_480 * 512 + 512), 8);
        assert_eq!(haiku_fat_spc(32, 9 << 30), 16);
        assert_eq!(haiku_fat_spc(32, 64 << 30), 64);
        assert_eq!(haiku_fat_spc(32, 32 * M), 0);
        assert_eq!(haiku_fat_spc(16, 100 * M), 4);
        assert_eq!(haiku_fat_spc(16, 3 << 30), 0);
        assert_eq!(haiku_fat_spc(12, 1_000_000), 1);
        assert_eq!(haiku_fat_spc(12, 700_000), 2);
        assert_eq!(haiku_fat_spc(12, 20 * M), 0);
    }

    /// Haiku's mkfs -t fat upper-cases a volume name: a lower-case label
    /// keeps its letters (the note says its case), one with a leading space
    /// or none at all is NO NAME.
    #[test]
    fn haiku_fat_label_is_upper_cased() {
        let part = crate::json::parse(r#"{"sectors": 524288, "size_bytes": 268435456}"#).unwrap();
        let fat = |label: &str| {
            crate::json::parse(&format!(r#"{{"type": "vfat", "fat_bits": 32, "uuid": "1A2B-3C4D", "label": {label}, "bytes_per_sector": 512, "sectors_per_cluster": 1, "reserved_sectors": 32, "fats": 2, "total_sectors": 524288}}"#)).unwrap()
        };
        for (label, word, lost) in [
            (r#""EFI""#, "EFI", 0),
            (r#""efi""#, "EFI", 1),
            (r#"" efi""#, "NO NAME", 1),
            ("null", "NO NAME", 1),
        ] {
            let f = mkfs_haiku_fat("/dev/disk/scsi/0/0/0/1", &fat(label), &part).unwrap();
            assert_eq!(
                (f.mkfs.argv.last().map(String::as_str), f.lost.len()),
                (Some(word), lost),
                "{label}: {:?}",
                f.lost
            );
        }
    }

    /// A Haiku volume name or FAT label starting with `-` is the source's,
    /// kept; `--` before DEV stops mkfs's `getopt_long` reading it as an
    /// option (ext-audit 005).
    #[test]
    fn haiku_mkfs_names_after_double_dash() {
        use crate::load::layout::Layout;
        use crate::load::target::Mapping;
        let part = crate::json::parse(r#"{"sectors": 524288, "size_bytes": 268435456}"#).unwrap();
        let c = crate::json::parse(r#"{"type": "vfat", "fat_bits": 32, "uuid": "1A2B-3C4D", "label": "-X", "bytes_per_sector": 512, "sectors_per_cluster": 1, "reserved_sectors": 32, "fats": 2, "total_sectors": 524288}"#).unwrap();
        let f = mkfs_haiku_fat("/dev/disk/scsi/0/0/0/1", &c, &part).unwrap();
        assert_eq!(
            f.mkfs.argv,
            [
                "mkfs",
                "-t",
                "fat",
                "-q",
                "-o",
                "fat 32",
                "--",
                "/dev/disk/scsi/0/0/0/1",
                "-X"
            ]
        );
        let src = include_str!("../../tests/corpus/haiku6/src.json")
            .replace(r#""label": "Haiku","#, r#""label": "-q","#);
        assert!(src.contains(r#""label": "-q","#));
        let l = Layout::from_json(crate::json::parse(&src).unwrap()).unwrap();
        let b = crate::load::commands::build(
            &l,
            &opts(),
            &Mapping {
                pairs: vec![("scsi_2_0_0".into(), "scsi_3_0_0".into())],
                ..Mapping::default()
            },
        );
        let mkfs: Vec<&Vec<String>> = b
            .stages
            .iter()
            .flat_map(|(_, c)| c.iter().map(|c| &c.argv))
            .filter(|a| a.first().map(String::as_str) == Some("mkfs"))
            .collect();
        assert_eq!(
            mkfs,
            [&[
                "mkfs",
                "-t",
                "bfs",
                "-q",
                "-o",
                "block_size 2048",
                "--",
                "/dev/disk/scsi/3/0/0/0",
                "-q"
            ]
            .map(String::from)
            .to_vec()],
            "{:?}",
            b.problems
        );
    }

    /// haiku6's dump with a 256 MiB ESP after its BFS volume, unimaged
    /// (as the dump leaves a mounted one): the format stage makes it with Haiku's
    /// mkfs -t fat, then fat-set gives it the source's volume ID, media
    /// byte and hidden sectors; no `newfs_msdos`, which Haiku has none of.
    #[test]
    fn haiku_formats_fat_with_its_own_mkfs() {
        use crate::load::layout::Layout;
        use crate::load::target::Mapping;
        let mut v = crate::json::parse(include_str!("../../tests/corpus/haiku6/src.json")).unwrap();
        let parts = v
            .at_mut(&["storage", "disks", "0", "partitions"])
            .and_then(Value::as_array_mut)
            .unwrap();
        let esp_start = 2048 + 33_552_384 - 524_288;
        parts[0].put("sectors", 33_552_384u64 - 524_288);
        parts.push(crate::json::parse(&format!(
            r#"{{"name": "scsi_2_0_0_1", "number": 2, "start_lba": {esp_start}, "sectors": 524288, "size_bytes": 268435456, "type": "0xef", "bootable": false, "logical": false, "extended": false, "uuid": "00000000-02", "mounted_at": [],
                "content": {{"type": "vfat", "usage": "filesystem", "uuid": "1A2B-3C4D", "label": "EFI", "fat_bits": 32, "bytes_per_sector": 512, "sectors_per_cluster": 1, "cluster_size": 512, "reserved_sectors": 32, "fats": 2, "total_sectors": 524288, "hidden_sectors": {esp_start}, "media": "0xf8", "oem_name": "mkfs.fat"}}}}"#
        )).unwrap());
        let l = Layout::from_json(v).unwrap();
        let b = crate::load::commands::build(
            &l,
            &opts(),
            &Mapping {
                pairs: vec![("scsi_2_0_0".into(), "scsi_3_0_0".into())],
                ..Mapping::default()
            },
        );
        let format: Vec<String> = b
            .stages
            .iter()
            .filter(|(s, _)| *s == crate::load::Stage::Format)
            .flat_map(|(_, c)| c.iter().map(|c| c.argv.join(" ")))
            .collect();
        let exe = std::env::current_exe()
            .unwrap()
            .to_string_lossy()
            .into_owned();
        assert!(
            format.contains(&"mkfs -t fat -q -o fat 32 -- /dev/disk/scsi/3/0/0/1 EFI".to_string()),
            "{format:?}"
        );
        assert!(format.contains(&format!("{exe} fat-set /dev/disk/scsi/3/0/0/1 --id 1A2B-3C4D --media 0xf8 --oem mkfs.fat --hidden {esp_start}")), "{format:?}");
        assert!(
            !format.iter().any(|c| c.contains("newfs_msdos")),
            "{format:?}"
        );
        assert!(b.problems.is_empty(), "{:?}", b.problems);
        assert!(b.notes.iter().any(|n| n == "scsi_2_0_0_1: the new FAT holds nothing of the backup (a Haiku restore puts back the boot volume only)"), "{:?}", b.notes);
    }

    #[test]
    fn newfs_rejects_arbitrary_or_empty_commands() {
        for ok in [
            "newfs -O 2 -U -a 32 -b 32768 -d 32768 -e 4096 -f 4096 -g 16384 -h 64 -i 8192 -j -k 6400 -m 8 -o time -s 29359024 -t DEVICE",
            "newfs -O 2ea -b 16384 -f 2048 -n 1654272 -m 5 -o time DEVICE",
            "newfs -O 2 -U -n -L rootfs DEVICE",
        ] {
            let raw: Vec<&str> = ok.split_whitespace().collect();
            assert!(valid_newfs_words(&raw), "{ok}");
        }
        for bad in [
            "",
            "   ",
            "sh -c id DEVICE",
            "/sbin/newfs -O 2 DEVICE",
            "newfs",
            "newfs -O 2",
            "newfs -N DEVICE",
            "newfs /dev/sda1 DEVICE",
            "newfs DEVICE DEVICE",
            "newfs -s DEVICE",
            "newfs -o fast DEVICE",
        ] {
            let raw: Vec<&str> = bad.split_whitespace().collect();
            assert!(!valid_newfs_words(&raw), "{bad}");
        }
    }

    /// The source's zpool.cache names pools by their source names; a pool
    /// renamed here (tank as tank_bko) is still one it named.
    #[test]
    fn cache_pools_maps_renamed_pools_back() {
        let v = |x: &[&str]| x.iter().map(ToString::to_string).collect::<Vec<_>>();
        let cache = crate::json::parse(r#"{"zroot":{},"tank":{}}"#).unwrap();
        let renamed = vec![("tank".to_string(), "tank_bko".to_string())];
        assert_eq!(
            cache_pools(&v(&["zroot", "tank_bko"]), &renamed, Some(&cache)),
            v(&["zroot", "tank_bko"])
        );
        // A pool the cache didn't name stays out of it, renamed or not.
        let only = crate::json::parse(r#"{"zroot":{}}"#).unwrap();
        assert_eq!(
            cache_pools(&v(&["zroot", "tank_bko"]), &renamed, Some(&only)),
            v(&["zroot"])
        );
        let zr = vec![("zroot".to_string(), "zroot_bko".to_string())];
        assert_eq!(
            cache_pools(&v(&["zroot_bko", "tank"]), &zr, Some(&only)),
            v(&["zroot_bko"])
        );
        // A cache naming none of them: all of them.
        let none = crate::json::parse(r#"{"other":{}}"#).unwrap();
        assert_eq!(
            cache_pools(&v(&["zroot", "tank_bko"]), &renamed, Some(&none)),
            v(&["zroot", "tank_bko"])
        );
    }

    /// load's plan of `l` onto PAIRS, its boot stage's ESP scripts run by sh
    /// against fake ESPs: each of ESPS is (its node, its EFI/BOOT/BOOTX64.EFI,
    /// or None for a file system with nothing on it).  mount and umount are
    /// shell functions that copy an ESP's files in and out; the rescue
    /// system's loader is "NetBSD's loader".  Each ESP's loader after.
    fn boot_the_esps(
        l: &Layout,
        pairs: &[(&str, &str)],
        esps: &[(&str, Option<&str>)],
    ) -> (Vec<Option<String>>, Vec<String>) {
        use crate::load::{Stage, commands, target::Mapping};
        let pairs = pairs
            .iter()
            .map(|(s, t)| ((*s).to_string(), (*t).to_string()))
            .collect();
        let b = commands::build(
            l,
            &opts(),
            &Mapping {
                pairs,
                ..Mapping::default()
            },
        );
        assert_eq!(b.problems, Vec::<String>::new());
        let t = Tree::new("boot-esps");
        t.file("/mdec/bootx64.efi", "NetBSD's loader");
        let dir = |node: &str| {
            let word: String = node
                .chars()
                .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
                .collect();
            format!("/esps/{word}")
        };
        for (node, loader) in esps {
            t.dir(&dir(node));
            if let Some(l) = loader {
                t.file(&format!("{}/EFI/BOOT/BOOTX64.EFI", dir(node)), l);
            }
        }
        let fakes = format!(
            "mount() {{ n=; d=; for a; do n=$d; d=$a; done; e={esps}/$(printf %s \"$n\" | tr -c 'A-Za-z0-9' _); [ -d \"$e\" ] && cp -a \"$e/.\" \"$d/\" && M=$e; }}\nmount_msdos() {{ mount \"$@\"; }}\numount() {{ rm -rf \"$M\" && mkdir \"$M\" && cp -a \"$1/.\" \"$M/\" && rm -rf \"$1\" && mkdir \"$1\"; }}\n",
            esps = t.p("/esps").display()
        );
        let mut ran = Vec::new();
        for c in b
            .stage(Stage::Boot)
            .iter()
            .filter(|c| c.argv.len() > 2 && c.argv[0] == "sh" && c.argv[2].contains("msdos"))
        {
            let script = c.argv[2]
                .replace(RUN_DIR, &t.p("/run").display().to_string())
                .replace("/usr/mdec", &t.p("/mdec").display().to_string());
            let out = std::process::Command::new("sh")
                .arg("-c")
                .arg(format!("{fakes}{script}"))
                .output()
                .unwrap();
            assert!(out.status.success(), "{script}: {out:?}");
            ran.push(c.argv[2].clone());
        }
        let after = esps
            .iter()
            .map(|(node, _)| {
                std::fs::read_to_string(t.p(&format!("{}/EFI/BOOT/BOOTX64.EFI", dir(node)))).ok()
            })
            .collect();
        (after, ran)
    }

    /// Audit r2bsd-2: on NetBSD UEFI, an ESP load writes as the source's
    /// bytes keeps the loader it had on the removable path (a shared ESP's
    /// rEFInd, GRUB or Windows fallback; another disk's).  Only an ESP made
    /// empty needs NetBSD's.
    #[test]
    #[ignore = "r2bsd-2: an imaged ESP's fallback loader is overwritten"]
    fn audit_r2bsd_2_an_imaged_esps_fallback_loader_is_not_overwritten() {
        // The control: an ESP the dump didn't image is made empty, and gets
        // NetBSD's loader.
        let mut empty = alpinebsd();
        empty
            .v
            .at_mut(&["storage", "disks", "0", "partitions", "0"])
            .and_then(|p| match p {
                Value::Obj(o) => {
                    o.retain(|(k, _)| k != "esp_image");
                    Some(())
                }
                _ => None,
            })
            .unwrap();
        let (after, _) = boot_the_esps(&empty, &[("ld0", "ld0")], &[("NAME=EFI", None)]);
        assert_eq!(after, [Some("NetBSD's loader".to_string())]);

        // alpinebsd with a second disk, another system's: its own ESP alone.
        let l = alpinebsd();
        let mut v = l.v.clone();
        let mut second = v.at(&["storage", "disks", "0"]).unwrap().clone();
        second.put("name", "ld1");
        second.put("path", "/dev/rld1d");
        let mut esp = second.at(&["partitions", "0"]).unwrap().clone();
        assert!(esp.get("esp_image").is_some(), "the corpus changed");
        for (k, x) in [
            ("name", "dk3"),
            ("partlabel", "EFI system partition"),
            ("wedge_name", "EFI system partition"),
            ("uuid", "bc000000-0000-4000-8000-000000000012"),
        ] {
            esp.put(k, x);
        }
        second.put("partitions", vec![esp]);
        second
            .at_mut(&["partition_table"])
            .unwrap()
            .put("disk_guid", "bc000000-0000-4000-8000-000000000011");
        match v.at_mut(&["storage", "disks"]).unwrap() {
            Value::Arr(a) => a.push(second),
            _ => panic!("no disks"),
        }
        let two = Layout::from_json(v).unwrap();
        let (after, ran) = boot_the_esps(
            &two,
            &[("ld0", "ld0"), ("ld1", "ld1")],
            &[
                ("NAME=EFI", Some("rEFInd")),
                ("NAME=EFI system partition", Some("Windows Boot Manager")),
            ],
        );
        assert_eq!(
            after,
            [
                Some("rEFInd".to_string()),
                Some("Windows Boot Manager".to_string())
            ],
            "EFI/BOOT/BOOTX64.EFI of the two ESPs written as the source's, after the boot stage ran {ran:#?}"
        );
    }

    /// Audit r2bsd-4: a NetBSD or OpenBSD MBR disk with a FAT partition
    /// beside the BSD slice (dual boot, shared data, /boot): load refuses it
    /// before writing, or makes the FAT on a node that exists, not on
    /// /dev/ld4mbr1 or /dev/sd11.
    #[test]
    #[ignore = "r2bsd-4: a FAT beside a BSD slice is made on a missing node"]
    fn audit_r2bsd_4_a_fat_beside_the_bsd_slice_is_not_made_on_a_missing_node() {
        use crate::other::labelled::tests as fix;
        let root = crate::probe::ufs::sample::image("");
        let mut wrong = Vec::new();
        let mut check =
            |what: &str, b: &crate::load::commands::Built, lines: &[String], node: [&str; 2]| {
                let bad: Vec<&String> = lines
                    .iter()
                    .filter(|l| node.iter().any(|n| l.contains(n)))
                    .collect();
                if b.problems.is_empty() && !bad.is_empty() {
                    wrong.push(format!("{what}: no problem, and {bad:#?}"));
                }
            };
        for e in [true, false] {
            let (t, r) = fix::netbsd_mbr(
                "netbsd-fat",
                true,
                e,
                &root,
                &fix::netbsd_dumpfs("FFSv2", "19540119", "wapbl "),
            );
            let (v, b, lines) = fix::dump_and_plan(Family::NetBsd, &t, r, &["ld4"]);
            // The fixture: the FAT is the MBR's first partition.
            assert_eq!(
                v.at(&[
                    "storage",
                    "disks",
                    "0",
                    "partitions",
                    "0",
                    "content",
                    "type"
                ])
                .and_then(Value::as_str),
                Some("vfat")
            );
            let what = if e {
                "NetBSD, the FAT in the disklabel as e"
            } else {
                "NetBSD, the FAT in the MBR alone"
            };
            check(what, &b, &lines, ["/dev/ld4mbr", "/dev/rld4mbr"]);
        }
        // OpenBSD, which spoofs a FAT slice into the disklabel as "i".
        let dos = crate::probe::fat::sample::fat16(2048, 0x1a2b_3c4d, "DOS");
        let duid = "1111111111111111";
        let t = Tree::new("openbsd-fat");
        t.file(
            "/dev/rsd0c",
            fix::bsd_disk(
                &[(0, 0x0e, 64, 2048), (3, 0xa6, 4096, 12288)],
                &[(64, &dos), (4096, &root)],
            ),
        )
        .file("/etc/fstab", format!("{duid}.a / ffs rw 1 1\n"));
        let r = FakeRunner::default()
            .with("dmesg", "OpenBSD 8.0 (GENERIC)\nbios0 at mainbus0\n")
            .with("sysctl -n hw.disknames", &format!("sd0:{duid}"))
            .with(
                "disklabel sd0",
                &fix::disklabel(
                    16384,
                    Some(duid),
                    &[
                        ('a', 12288, 4096, "4.2BSD"),
                        ('c', 16384, 0, "unused"),
                        ('i', 2048, 64, "MSDOS"),
                    ],
                ),
            )
            .with("mount", "/dev/sd0a on / type ffs (local)\n");
        let (_, b, lines) = fix::dump_and_plan(Family::OpenBsd, &t, r, &["sd1"]);
        check("OpenBSD", &b, &lines, ["/dev/sd11", "/dev/rsd11"]);
        assert!(wrong.is_empty(), "{wrong:#?}");
    }

    /// An NTFS boot sector of an MBR partition of 2048 sectors.
    fn ntfs() -> Vec<u8> {
        let mut b = vec![0u8; 512];
        b[3..11].copy_from_slice(b"NTFS    ");
        b[11..13].copy_from_slice(&512u16.to_le_bytes());
        b[13] = 8;
        b[0x28..0x30].copy_from_slice(&2047u64.to_le_bytes());
        b[0x48..0x50].copy_from_slice(&0x0123_4567_89ab_cdef_u64.to_le_bytes());
        b[510..512].copy_from_slice(&[0x55, 0xaa]);
        b
    }

    /// The system of family FAM with an NTFS (at sector 64) before its own partition on
    /// its one disk, which is IMG: the disk's name, the node that is read, and its machine.  LETTER: the NTFS was mounted by its letter in the disklabel.
    fn beside_an_ntfs(
        fam: Family,
        img: &[u8],
        letter: bool,
    ) -> (&'static str, &'static str, Tree, Sys) {
        use crate::other::labelled::tests as fix;
        let label = |c: char, own: u64| {
            let parts = [
                ('a', 12288, 4096, "4.2BSD"),
                ('c', own, 0, "unused"),
                (c, 2048, 64, "NTFS"),
            ];
            fix::disklabel(16384, None, &parts)
        };
        let t = Tree::new("beside-an-ntfs");
        let r = FakeRunner::default();
        let by = |root: &str, ntfs: &str| {
            let own = format!("/dev/{root} on / type ffs (local)\n");
            let its = format!("/dev/{ntfs} on /win type ntfs (local, read-only)\n");
            own + if letter { &its } else { "" }
        };
        let (disk, node, r) = match fam {
            Family::OpenBsd => {
                let r = r
                    .with("sysctl -n hw.disknames", "sd0:")
                    .with("disklabel sd0", &label('i', 16384))
                    .with("mount", &by("sd0a", "sd0i"));
                ("sd0", "/dev/rsd0c", r)
            }
            Family::NetBsd => {
                let r = r
                    .with("sysctl -n machdep.bootmethod", "BIOS\n")
                    .with("sysctl -n hw.disknames", "ld0")
                    .with("disklabel ld0", &label('e', 16384))
                    .with("mount", &by("ld0a", "ld0e"));
                ("ld0", "/dev/rld0d", r)
            }
            Family::Haiku => {
                let df = "/boot\n bfs 1.0 MiB 0.5 MiB QAM-P-W 50% /dev/disk/scsi/2/0/0/1\n";
                ("scsi_2_0_0", "/dev/disk/scsi/2/0/0/raw", r.with("df", df))
            }
            Family::Illumos => {
                let disks = "-\tc2t0d0\tVirtio\tBlock Device\t8388608\tno\tno\n";
                t.file("/etc/mnttab", "rpool/ROOT/omnios\t/\tzfs\tdev=4310002\t0\n");
                let r = r.with("diskinfo -Hp", disks).with("prtconf -v", "");
                ("c2t0d0", "/dev/rdsk/c2t0d0p0", r)
            }
            _ => unreachable!(),
        };
        t.file(node, img);
        let sys = Sys::new(t.root(), Box::new(r), true);
        (disk, node, t, sys)
    }

    /// An NTFS that nothing had mounted on the BSDs that name partitions by letters, Haiku
    /// and illumos, where a partition of load's scan has no node: refused on the disk that
    /// holds it, as found; on one that can't be read, as unread; not on a blank one or
    /// after a restore, which leaves its place empty.  And one mounted by its letter,
    /// which the MBR's own entry doesn't say, is no such one.
    #[test]
    fn an_idle_ntfs_is_looked_for_off_linux() {
        use crate::load::{Parsed, commands, parse_args, target::Mapping, unbacked};
        use crate::other::labelled::tests as fix;
        let ufs = crate::probe::ufs::sample::image("");
        let bfs = crate::probe::bfs::sample::image("Haiku");
        for fam in [
            Family::OpenBsd,
            Family::NetBsd,
            Family::Haiku,
            Family::Illumos,
        ] {
            let (ty, own, id) = match fam {
                Family::OpenBsd => (0xa6, &ufs[..], "openbsd\nVERSION_ID=8.0"),
                Family::NetBsd => (0xa9, &ufs[..], "netbsd\nVERSION_ID=11.1"),
                Family::Haiku => (0xeb, &bfs[..], "haiku"),
                _ => (0xbf, &[][..], "omnios\nVERSION_ID=r151058y"),
            };
            let mbr = [(0, 0x07, 64, 2048), (1, ty, 4096, 12288)];
            let img = fix::bsd_disk(&mbr, &[(64, &ntfs()), (4096, own)]);
            let restored = fix::bsd_disk(&mbr, &[(4096, own)]);
            let blank = vec![0u8; img.len()];
            let os = crate::osrel::parse(&format!("ID={id}\n"));
            let dump = |letter: bool| {
                let (_, _, _t, sys) = beside_an_ntfs(fam, &img, letter);
                let at = "2026-12-28T00:00:00Z";
                match fam {
                    Family::Haiku => crate::other::haiku::report(&sys, fam, Some(&os), at),
                    Family::Illumos => crate::other::illumos::report(&sys, fam, Some(&os), at),
                    _ => crate::other::labelled::report(&sys, fam, Some(&os), at),
                }
            };
            let problems = |v: &Value, now: &[u8], bad: Option<u64>| {
                let l = Layout::from_json(v.clone()).unwrap();
                let (disk, node, t, sys) = beside_an_ntfs(fam, now, false);
                if let Some(at) = bad {
                    crate::bytes::fail_read(&t.p(node), at);
                }
                let args = format!("l.json --map {disk}={disk} --erase {disk}");
                let args: Vec<String> = args.split(' ').map(String::from).collect();
                let Ok(Parsed::Run(o)) = parse_args(&args) else {
                    unreachable!()
                };
                let system = scan(&sys, fam, &o, &[]);
                let m = Mapping {
                    pairs: vec![(disk.into(), disk.into())],
                    ..Mapping::default()
                };
                let b = commands::build(&l, &o, &m);
                unbacked::only_copy_problems(Some(fam), &l, &o, &sys, &system, &m, &b)
            };
            let v = dump(false);
            let p = problems(&v, &img, None);
            assert_eq!(p.len(), 1, "{fam:?}: {p:?}");
            assert_eq!([p[0].field("unread"), p[0].field("undated")], [None, None]);
            assert_eq!(p[0].field("left_empty"), Some(&Value::Bool(true)));
            let found = "right now, as the dump found it, but it was mounted nowhere when the dump was made";
            assert!(p[0].text.contains(found), "{fam:?}: {}", p[0].text);
            let p = problems(&v, &img, Some(64 * 512));
            assert_eq!(p.len(), 1, "{fam:?}: {p:?}");
            assert!(p[0].str_field("unread").is_some(), "{fam:?}: {p:?}");
            for (what, now) in [("a blank disk", &blank), ("after a restore", &restored)] {
                let p = problems(&v, now, None);
                assert!(p.is_empty(), "{fam:?}, {what}: {p:?}");
            }
            if matches!(fam, Family::OpenBsd | Family::NetBsd) {
                let v = dump(true);
                let p = problems(&v, &img, None);
                assert!(p.is_empty(), "{fam:?}: {p:?}");
            }
        }
    }

    /// Audit r2bsd-8: an OpenBSD disk with a disklabel and no MBR
    /// (disklabel -E alone) gets its disklabel back before newfs runs on its
    /// partitions, or load refuses it.
    #[test]
    #[ignore = "r2bsd-8: an OpenBSD disklabel without an MBR is not written"]
    fn audit_r2bsd_8_a_disklabel_without_an_mbr_is_written() {
        use crate::other::labelled::tests as fix;
        let ufs = crate::probe::ufs::sample::image("");
        let (root, data) = ("1111111111111111", "2222222222222222");
        let t = Tree::new("openbsd-no-mbr");
        t.file(
            "/dev/rsd0c",
            fix::bsd_disk(&[(3, 0xa6, 64, 16320)], &[(64, &ufs)]),
        )
        .file("/dev/rsd1c", fix::bsd_disk(&[], &[(64, &ufs)]))
        .file(
            "/etc/fstab",
            format!("{root}.a / ffs rw 1 1\n{data}.a /data ffs rw,nodev 1 2\n"),
        );
        let label = |duid| {
            fix::disklabel(
                16384,
                Some(duid),
                &[('a', 16320, 64, "4.2BSD"), ('c', 16384, 0, "unused")],
            )
        };
        let r = FakeRunner::default()
            .with("dmesg", "OpenBSD 8.0 (GENERIC)\nbios0 at mainbus0\n")
            .with("sysctl -n hw.disknames", &format!("sd0:{root},sd1:{data}"))
            .with("disklabel sd0", &label(root))
            .with("disklabel sd1", &label(data))
            .with(
                "mount",
                "/dev/sd0a on / type ffs (local)\n/dev/sd1a on /data type ffs (local, nodev)\n",
            );
        let (v, b, lines) = fix::dump_and_plan(Family::OpenBsd, &t, r, &["sd2", "sd3"]);
        // The fixture: sd1 has no table, and its disklabel is in the dump.
        let sd1 = v.at(&["storage", "disks", "1"]).unwrap();
        assert_eq!(sd1.get("partition_table"), Some(&Value::Null));
        assert!(sd1.get("disklabel").and_then(Value::as_str).is_some());
        let at = |words: &[&str]| {
            lines
                .iter()
                .position(|l| words.iter().all(|w| l.contains(w)))
        };
        // sd0, with an MBR, has its disklabel written.
        assert!(at(&["disklabel -R sd2 "]).is_some(), "{lines:#?}");
        let written = at(&["disklabel -R sd3 "]);
        let newfs = at(&["newfs ", "/dev/rsd3a"]);
        assert!(
            !b.problems.is_empty()
                || (written.is_some() && newfs.is_none_or(|n| written < Some(n))),
            "no problem, no disklabel -R on sd3 before newfs (it is at {written:?}, newfs /dev/rsd3a at {newfs:?}): notes {:?}, {lines:#?}",
            b.notes
        );
    }

    // ---- Audit 2026-12-14, integer math and sizes (r2numbers) --------------

    /// Audit r2numbers-3: NetBSD's disklabel counts a disk's sectors in 32
    /// bits (`d_secperunit`; a bigger disk's "total sectors" is capped at
    /// 4294967295), while its GPT and wedges are 64-bit.  A 4 TB disk with a
    /// root partition reaching past sector 2^32 is to be dumped, seen as a
    /// target and written at its real size.  The fake NetBSD also answers
    /// drvctl's sectors-per-unit, the 64-bit count (not tried on a real
    /// NetBSD): a fix that asks something else adds that answer here.
    #[test]
    #[ignore = "r2numbers-3: a NetBSD disk over 2 TiB loses its size"]
    fn audit_r2numbers3_a_netbsd_disk_over_2_tib_keeps_its_size() {
        use crate::load::{Stage, commands, target::Mapping, writetable};
        use std::os::unix::fs::FileExt;
        // What the dump, the target scan and the partition stage's SIZE say
        // of a disk of SECTORS 512-byte sectors, and write-table's answer to
        // the dump's disk at that SIZE: empty when all four are right.
        let wrong_about = |sectors: u64| -> Vec<String> {
            let bytes = sectors * 512;
            // The disk: a sparse file with its GPT, swap then the root, to
            // the last usable sector.
            let gpt = crate::json::parse(&format!(
                r#"{{"size_bytes": {bytes}, "partition_table": {{"type": "gpt", "sector_size": 512, "disk_guid": "0a1b2c3d-4e5f-4061-8293-a4b5c6d7e8f9"}},
                  "partitions": [
                    {{"number": 1, "start_lba": 2048, "sectors": 8388608, "type": "49f48d32-b10e-11dc-b99b-0019d1879648", "uuid": "11111111-2222-4333-8444-555555555555", "partlabel": "swap0"}},
                    {{"number": 2, "start_lba": 8390656, "end_lba": {}, "type": "49f48d5a-b10e-11dc-b99b-0019d1879648", "uuid": "66666666-7777-4888-9999-aaaaaaaaaaaa", "partlabel": "root"}}]}}"#,
                sectors - 34
            ))
            .unwrap();
            let t = Tree::new("audit-r2numbers3");
            t.file("/dev/rsd0d", []).file(
                "/etc/fstab",
                "NAME=root / ffs rw 1 1\nNAME=swap0 none swap sw 0 0\n",
            );
            let disk = std::fs::OpenOptions::new()
                .write(true)
                .open(t.p("/dev/rsd0d"))
                .unwrap();
            disk.set_len(bytes).unwrap();
            for (off, b) in writetable::plan(&gpt, bytes).unwrap() {
                disk.write_all_at(&b, off).unwrap();
            }
            let label = format!(
                "# /dev/rsd0d:\ntype: SCSI\nbytes/sector: 512\ntotal sectors: {}\n\n4 partitions:\n#        size    offset     fstype [fsize bsize cpg/sgs]\n d: {0}         0     unused      0     0\n",
                sectors.min(u64::from(u32::MAX))
            );
            let wedges = format!(
                "/dev/rsd0d: 2 wedges:\ndk0: swap0, 8388608 blocks at 2048, type: swap\ndk1: root, {} blocks at 8390656, type: ffs\n",
                sectors - 34 - 8_390_656 + 1
            );
            let r = FakeRunner::default()
                .with("uname -s", "NetBSD")
                .with("uname -r", "11.0")
                .with("sysctl -n machdep.bootmethod", "bios")
                .with("sysctl -n hw.disknames", "sd0 dk0 dk1 cd0")
                .with("disklabel sd0", &label)
                .with("dkctl sd0 listwedges", &wedges)
                .with(
                    "drvctl -p sd0 disk-info/geometry/sectors-per-unit",
                    &format!("{sectors}\n"),
                );
            let sys = Sys::new(t.root(), Box::new(r), true);
            let mut wrong = Vec::new();

            let v = crate::other::dump(&sys, Family::NetBsd, "2026-12-14T00:00:00Z", &[]).unwrap();
            let d = v.at(&["storage", "disks", "0"]).unwrap();
            // Control: the table and both partitions were read.
            assert_eq!(
                d.get("partitions").and_then(Value::as_array).map(Vec::len),
                Some(2),
                "{}",
                d.compact()
            );
            let dumped = d.get_u64_lenient("size_bytes").unwrap();
            if dumped != bytes {
                wrong.push(format!(
                    "the dump says {dumped} bytes, the disk has {bytes}"
                ));
            }
            let scanned = raw_disks(&sys, Family::NetBsd)[0].size;
            if scanned != bytes {
                wrong.push(format!(
                    "the target scan says {scanned} bytes, the disk has {bytes}"
                ));
            }

            // The partition stage's write-table, its SIZE worked out by sh
            // on the target (a disk like the source's).
            let l = Layout::from_json(v.clone()).unwrap();
            let b = commands::build(
                &l,
                &opts(),
                &Mapping {
                    pairs: vec![("sd0".into(), "sd1".into())],
                    ..Mapping::default()
                },
            );
            let script = b
                .stage(Stage::Partition)
                .iter()
                .filter_map(|c| c.argv.get(2))
                .find_map(|s| s.split_once(" write-table ").map(|(_, rest)| rest))
                .unwrap_or_else(|| panic!("no write-table: {:?}", b.problems));
            // The target's disklabel and drvctl, programs on PATH.  Each is
            // written by a child process, so that no fd of this one is open
            // for writing when another test's thread forks (ETXTBSY).
            for (name, body) in [
                ("disklabel", format!("printf '%s' '{label}'")),
                ("drvctl", format!("echo {sectors}")),
            ] {
                let st = std::process::Command::new("/bin/sh")
                    .args([
                        "-c",
                        "printf '#!/bin/sh\\n%s\\n' \"$2\" >\"$1\" && chmod 755 \"$1\"",
                        "sh",
                    ])
                    .arg(t.p(name))
                    .arg(body)
                    .status()
                    .unwrap();
                assert!(st.success());
            }
            let out = std::process::Command::new("/bin/sh")
                .args(["-c", &format!("echo {script}")])
                .env("PATH", format!("{}:/usr/bin:/bin", t.root().display()))
                .output()
                .unwrap();
            let words = String::from_utf8(out.stdout).unwrap();
            let size: u64 = words.split_whitespace().last().unwrap().parse().unwrap();
            if size != bytes {
                wrong.push(format!(
                    "write-table is given {size} bytes, the disk has {bytes}"
                ));
            }
            if let Err(e) = writetable::plan(d, size) {
                wrong.push(format!("write-table of the dump's disk: {e}"));
            }
            wrong
        };
        // Control: 1 TB, all of it within disklabel's 32 bits.
        assert_eq!(wrong_about(1_953_525_168), Vec::<String>::new());
        let wrong = wrong_about(7_814_037_168);
        assert!(wrong.is_empty(), "a 4 TB disk:\n{}", wrong.join("\n"));
    }

    // ---- RT14 review: the backup's disk under what's stacked on it ------

    /// Each disk scan finds on SYS (FAM), with its refusal's code when the
    /// repository is REPO, and its in-use reasons.
    fn refusals_with_repo(
        s: &Sys,
        fam: Family,
        repo: &str,
    ) -> Vec<(String, Option<&'static str>, Vec<String>)> {
        let o = match crate::load::parse_args(&["l.json".into(), "--repo".into(), repo.into()])
            .unwrap()
        {
            crate::load::Parsed::Run(o) => o,
            _ => unreachable!(),
        };
        let layout = Layout::from_json(
            crate::json::parse(&crate::load::layout::sample::bios_mbr()).unwrap(),
        )
        .unwrap();
        let sy = scan(s, fam, &o, &[]);
        sy.disks
            .iter()
            .map(|d| {
                let code = target::refusal(&layout, &o, &sy, s, d).map(|(c, _)| c.as_str());
                (d.b.name.clone(), code, d.in_use.clone())
            })
            .collect()
    }

    fn code_of<'a>(
        r: &'a [(String, Option<&'static str>, Vec<String>)],
        disk: &str,
    ) -> (Option<&'static str>, &'a [String]) {
        let (_, c, u) = r
            .iter()
            .find(|(n, _, _)| n == disk)
            .unwrap_or_else(|| panic!("no {disk} in {r:?}"));
        (*c, u)
    }

    /// OpenBSD: a repository on a softraid CRYPTO volume (sd2) whose chunk
    /// is sd1a, on the USB disk sd1.  sd1 holds the repository's mount
    /// through the volume (backup_drive, as sd2 does), the bystander sd3
    /// is offered, and the chunk of a volume mounted elsewhere is in use.
    #[test]
    fn openbsd_a_softraid_chunks_disk_holds_the_backup() {
        use crate::other::labelled::tests as fix;
        let t = Tree::new("other-load-softraid");
        let label = |duid: &str| {
            fix::disklabel(
                16384,
                Some(duid),
                &[('a', 16320, 64, "4.2BSD"), ('c', 16384, 0, "unused")],
            )
        };
        let mut r = FakeRunner::default().with(
            "sysctl -n hw.disknames",
            "sd0:1111111111111111,sd1:2222222222222222,sd2:3333333333333333,sd3:4444444444444444,sd4:5555555555555555,sd5:6666666666666666",
        );
        for (n, d) in [
            ("sd0", '1'),
            ("sd1", '2'),
            ("sd2", '3'),
            ("sd3", '4'),
            ("sd4", '5'),
            ("sd5", '6'),
        ] {
            r = r.with(&format!("disklabel {n}"), &label(&d.to_string().repeat(16)));
        }
        let r = r
            .with("swapctl -l", "")
            .with(
                "mount",
                "/dev/sd0a on / type ffs (local)\n/dev/sd2a on /mnt/usb type ffs (local, nodev)\n/dev/sd5a on /mnt/other type ffs (local)\n",
            )
            .with(
                "bioctl softraid0",
                concat!(
                    "Volume      Status               Size Device  \n",
                    "softraid0 0 Online        17179566080 sd2     CRYPTO\n",
                    "          0 Online        17179566080 0:0.0   noencl <sd1a>\n",
                    "softraid0 1 Online        17179566080 sd5     RAID1\n",
                    "          0 Online        17179566080 1:0.0   noencl <sd4a>\n",
                ),
            );
        let s = Sys::new(t.root(), Box::new(r), true);
        let got = refusals_with_repo(&s, Family::OpenBsd, "/mnt/usb/repo");
        assert_eq!(code_of(&got, "sd0").0, Some("running_root"), "{got:?}");
        assert_eq!(code_of(&got, "sd1").0, Some("backup_drive"), "{got:?}");
        assert_eq!(code_of(&got, "sd2").0, Some("backup_drive"), "{got:?}");
        assert_eq!(code_of(&got, "sd3").0, None, "{got:?}");
        let (c, u) = code_of(&got, "sd4");
        assert_eq!(c, Some("in_use"), "{got:?}");
        assert_eq!(u, ["sd5a is mounted at /mnt/other"]);
    }

    /// NetBSD: a repository on cgd0a, a cgd on the wedge dk1 of the USB
    /// disk sd1, and a cgd on a RAIDframe unit's partition (raid0a) whose
    /// components are wedges of sd2 and sd3, mounted elsewhere.  Neither
    /// cgd nor raid is a disk scan lists; sd1 is the backup's disk
    /// (backup_drive), sd2 and sd3 in use, the bystander sd4 offered.
    #[test]
    fn netbsd_cgd_and_raidframe_disks_hold_their_mounts() {
        use crate::other::labelled::tests as fix;
        let t = Tree::new("other-load-cgd");
        let label = fix::disklabel(16384, None, &[('d', 16384, 0, "unused")]);
        let mut r = FakeRunner::default().with(
            "sysctl -n hw.disknames",
            "wd0 sd1 sd2 sd3 sd4 raid0 cgd0 cgd1 dk0 dk1 dk2 dk3 dk4",
        );
        for n in ["wd0", "sd1", "sd2", "sd3", "sd4"] {
            r = r.with(&format!("disklabel {n}"), &label);
        }
        let wedge = |disk: &str, dk: &str, name: &str| {
            format!("/dev/r{disk}: 1 wedges:\n{dk}: {name}, 16000 blocks at 64, type: ffs\n")
        };
        let r = r
            .with("dkctl wd0 listwedges", &wedge("wd0", "dk0", "root"))
            .with("dkctl sd1 listwedges", &wedge("sd1", "dk1", "usbcrypt"))
            .with("dkctl sd2 listwedges", &wedge("sd2", "dk2", "r0"))
            .with("dkctl sd3 listwedges", &wedge("sd3", "dk3", "r1"))
            .with("swapctl -l", "")
            .with("cgdconfig -l", "cgd0: dk1\ncgd1: raid0a\ncgd2: not in use\n")
            .with(
                "raidctl -s raid0",
                concat!(
                    "Components:\n",
                    "            /dev/dk2: optimal\n",
                    "            /dev/dk3: optimal\n",
                    "No spares.\n",
                    "Component label for /dev/dk2:\n",
                    "   Row: 0, Column: 0, Num Rows: 1, Num Columns: 2\n",
                ),
            )
            .with(
                "mount",
                "/dev/dk0 on / type ffs (local)\n/dev/cgd0a on /mnt/usb type ffs (local)\n/dev/cgd1a on /mnt/other type ffs (local)\n",
            );
        let s = Sys::new(t.root(), Box::new(r), true);
        let got = refusals_with_repo(&s, Family::NetBsd, "/mnt/usb/repo");
        assert_eq!(code_of(&got, "wd0").0, Some("running_root"), "{got:?}");
        assert_eq!(code_of(&got, "sd1").0, Some("backup_drive"), "{got:?}");
        for d in ["sd2", "sd3"] {
            let (c, u) = code_of(&got, d);
            assert_eq!(c, Some("in_use"), "{got:?}");
            assert_eq!(u, ["cgd1a is mounted at /mnt/other"]);
        }
        assert_eq!(code_of(&got, "sd4").0, None, "{got:?}");
        assert!(
            got.iter()
                .all(|(n, _, _)| !n.starts_with("cgd") && !n.starts_with("raid"))
        );
    }

    /// FreeBSD: a repository on a ZFS dataset of the pool backup, whose
    /// vdev is /dev/gpt/usbbk (a GEOM label on the USB disk da1: a device
    /// node, so its resolved name is the label's alone), and a UFS on GELI
    /// on a label of da2 mounted elsewhere.  da1 holds the repository's
    /// mount (backup_drive), da2 is in use, the bystander da3 offered.
    #[test]
    fn freebsd_a_pool_on_a_gpt_label_holds_the_backup() {
        let t = Tree::new("other-load-gptzfs");
        let info = |n: &str| {
            format!(
                "{n}\n\t512         \t# sectorsize\n\t1048576     \t# mediasize in bytes (1.0M)\n"
            )
        };
        let mut r = FakeRunner::default().with("sysctl -n kern.disks", "da0 da1 da2 da3");
        for n in ["da0", "da1", "da2", "da3"] {
            r = r.with(&format!("diskinfo -v {n}"), &info(n));
        }
        let r = r
            .with(
                "mount -p",
                "/dev/md0\t/\tufs\trw\t0 0\nbackup\t/backup\tzfs\trw\t0 0\nbackup/r\t/backup/r\tzfs\trw\t0 0\n/dev/gpt/other.eli\t/mnt/o\tufs\trw\t2 2\n",
            )
            .with("swapctl -l", "")
            .with("zpool list -H -o name,altroot", "backup\t-\n")
            .with(
                "zpool status -P",
                "  pool: backup\n state: ONLINE\nconfig:\n\n\tNAME              STATE     READ WRITE CKSUM\n\tbackup            ONLINE       0     0     0\n\t  /dev/gpt/usbbk  ONLINE       0     0     0\n\nerrors: No known data errors\n",
            )
            .with(
                "sysctl -n kern.geom.conftxt",
                concat!(
                    "0 DISK da1 1048576 512 hd 16 sc 63\n",
                    "1 PART da1p1 1000000 512 i 1 o 20480 ty freebsd-zfs xs GPT\n",
                    "2 LABEL gpt/usbbk 1000000 512 i 0 o 0\n",
                    "0 DISK da2 1048576 512 hd 16 sc 63\n",
                    "1 PART da2p1 1000000 512 i 1 o 20480 ty freebsd-ufs xs GPT\n",
                    "2 LABEL gpt/other 1000000 512 i 0 o 0\n",
                    "3 ELI gpt/other.eli 1000000 4096\n",
                    "0 DISK da3 1048576 512 hd 16 sc 63\n",
                    "0 MD md0 1048576 512\n",
                ),
            );
        let s = Sys::new(t.root(), Box::new(r), true);
        let got = refusals_with_repo(&s, Family::FreeBsd, "/backup/r/repo");
        let (c, u) = code_of(&got, "da1");
        assert_eq!(c, Some("backup_drive"), "{got:?}");
        assert_eq!(u, ["da1 is a vdev of the imported pool backup"]);
        let (c, u) = code_of(&got, "da2");
        assert_eq!(c, Some("in_use"), "{got:?}");
        assert_eq!(u, ["gpt/other.eli is mounted at /mnt/o"]);
        assert_eq!(code_of(&got, "da0").0, None, "{got:?}");
        assert_eq!(code_of(&got, "da3").0, None, "{got:?}");
    }

    /// `DragonFly`: a repository mounted by /dev/serno/SERIAL.s1d, devfs's
    /// link to da1s1d (a disklabel letter of da1's slice 1): da1 holds it
    /// (backup_drive), da2 is offered.
    #[test]
    fn dragonfly_a_serno_mount_holds_the_backup() {
        let t = Tree::new("other-load-serno");
        t.file("/dev/da1s1d", "")
            .symlink("/dev/serno/USB1.s1d", "../da1s1d");
        let info = |n: &str| {
            format!(
                "/dev/{n}        blksize=512  offset=0x000000000000 size=0x000000100000 1.00 MB\n"
            )
        };
        let r = FakeRunner::default()
            .with("sysctl -n kern.disks", "vbd0 da1 da2")
            .with("diskinfo /dev/vbd0", &info("vbd0"))
            .with("diskinfo /dev/da1", &info("da1"))
            .with("diskinfo /dev/da2", &info("da2"))
            .with("swapctl -l", "")
            .with(
                "mount -p",
                "/dev/vbd0s1a\t/\tufs\trw\t0 0\n/dev/serno/USB1.s1d\t/mnt/usb\tufs\trw\t0 0\n",
            );
        let s = Sys::new(t.root(), Box::new(r), true);
        let got = refusals_with_repo(&s, Family::DragonFly, "/mnt/usb/repo");
        let (c, u) = code_of(&got, "da1");
        assert_eq!(c, Some("backup_drive"), "{got:?}");
        assert_eq!(u, ["serno/USB1.s1d is mounted at /mnt/usb"]);
        assert_eq!(code_of(&got, "vbd0").0, Some("running_root"), "{got:?}");
        assert_eq!(code_of(&got, "da2").0, None, "{got:?}");
    }

    /// Another disk's tree at --target (an earlier restore's, left mounted) is that
    /// disk's off Linux too, not the target's own: on a FreeBSD guest `--through restore`
    /// found the mount stage done and left the target empty, and `--only restore` wrote
    /// into the other disk (2026-12-29).  The target's own mounts are never another's:
    /// not over the other's tree, through what's stacked on the disk, nor where a listing
    /// gives no answer.
    #[test]
    #[allow(clippy::too_many_lines)]
    fn another_disks_tree_is_told_off_linux() {
        use crate::other::labelled::tests as fix;
        use crate::parttable::build::{GptSpec, write_gpt};
        // What the scan of FAM has for the places /t and /t/var where /t's disk is ON.
        let told = |t: &Tree, r: FakeRunner, fam: Family, on: &str| {
            let s = Sys::new(t.root(), Box::new(r.with("swapctl -l", "")), true);
            let sy = scan(
                &s,
                fam,
                &Options {
                    target: "/t".into(),
                    ..opts()
                },
                &[],
            );
            assert!(sy.disk(on).is_some(), "{fam:?}: no {on}");
            let places = ["/t".to_string(), "/t/var".to_string()];
            let all = target::foreign_tree(&s, &sy, &[on.to_string()], "/t", &places);
            let all: Vec<String> = all.iter().map(|(p, d)| format!("{p}={d}")).collect();
            all.join(" ")
        };

        // FreeBSD: da1 is the target.  UFS, a GPT label, GELI, and da2's pool.
        let t = Tree::new("other-load-foreign");
        let freebsd = |mounts: &str| {
            let mut r = FakeRunner::default().with("sysctl -n kern.disks", "da0 da1 da2 da10");
            for n in ["da0", "da1", "da2", "da10"] {
                let size = "512\t# sectorsize\n\t1048576\t# mediasize in bytes (1.0M)";
                r = r.with(&format!("diskinfo -v {n}"), &format!("{n}\n\t{size}\n"));
            }
            let vdev = |n: &str, dev: &str| {
                format!("  pool: {n}\nconfig:\n\n\tNAME STATE\n\t{n} ONLINE\n\t  {dev} ONLINE\n\n")
            };
            let geom = "0 DISK da1 1048576 512 hd 16 sc 63\n1 PART da1p3 1000000 512 i 3 o 20480 ty freebsd-ufs xs GPT\n2 LABEL gpt/var 1000000 512 i 0 o 0\n3 ELI gpt/var.eli 1000000 4096\n0 DISK da2 1048576 512 hd 16 sc 63\n1 PART da2p4 1000000 512 i 4 o 20480 ty freebsd-zfs xs GPT\n2 LABEL gpt/pool 1000000 512 i 0 o 0\n";
            let pools = vdev("own", "/dev/da1p4") + &vdev("other", "/dev/gpt/pool");
            let r = r
                .with("mount -p", &format!("/dev/md0\t/\tufs\trw\t0 0\n{mounts}"))
                .with("zpool list -H -o name,altroot", "own\t/t\nother\t/t\n")
                .with("zpool status -P", &pools)
                .with("sysctl -n kern.geom.conftxt", geom);
            told(&t, r, Family::FreeBsd, "da1")
        };
        let line = |dev: &str, at: &str| {
            let kind = if dev.starts_with('/') { "ufs" } else { "zfs" };
            format!("{dev}\t{at}\t{kind}\trw\t0 0\n")
        };
        let own = line("/dev/da1p2", "/t") + &line("/dev/gpt/var.eli", "/t/var");
        let other = line("/dev/da2p2", "/t") + &line("/dev/da2p3", "/t/var");
        let both = "/t=da2 /t/var=da2";
        assert_eq!(freebsd(""), "", "nothing mounted");
        assert_eq!(freebsd(&own), "");
        assert_eq!(freebsd(&other), both);
        assert_eq!(freebsd(&line("/dev/da10p2", "/t")), "/t=da10 /t/var=da10");
        // Over the target's own, which are listed still; and under them, after the mount
        // stage, also where the target has nothing mounted at /t/var.
        assert_eq!(freebsd(&(own.clone() + &line("/dev/da2p2", "/t"))), both);
        assert_eq!(
            freebsd(&(own.clone() + &line("/dev/da2p3", "/t/var"))),
            "/t/var=da2"
        );
        assert_eq!(freebsd(&(other.clone() + &own)), "");
        assert_eq!(freebsd(&(other + &line("/dev/da1p2", "/t"))), "");
        // Pools by their vdevs.
        let set = |pool: &str| {
            line(&format!("{pool}/ROOT"), "/t") + &line(&format!("{pool}/var"), "/t/var")
        };
        assert_eq!(freebsd(&set("own")), "");
        assert_eq!(freebsd(&set("other")), both);
        // What no disk here is known to have is taken as before.
        for dev in [
            "/dev/md1",
            "/dev/gone0p2",
            "/usr/t",
            "unknown/ROOT",
            "host:/t",
        ] {
            assert_eq!(freebsd(&line(dev, "/t")), "", "{dev}");
        }
        // A label that both disks have is the one's that GEOM lists it on; without
        // that listing, the first disk's.
        for n in ["da1", "da2"] {
            let disk_guid = "11111111-2222-4333-8444-555555555555";
            let ufs = "516e7cb6-6ecf-11d6-8ff8-00022d09712b";
            let parts = vec![(ufs, disk_guid, 64, 1023, 0, "rootfs")];
            let mut img = vec![0u8; 2048 * 512];
            write_gpt(&mut img, 512, &GptSpec { disk_guid, parts });
            t.file(&format!("/dev/{n}"), img);
        }
        let label = |on: &str| {
            let r = "2 LABEL gpt/rootfs 1000000 512 i 0 o 0\n";
            let geom = ["da1", "da2"].map(|n| {
                let has = if n == on { r } else { "" };
                format!("0 DISK {n} 1048576 512 hd 16 sc 63\n1 PART {n}p1 491520 512 i 1 o 32768 ty freebsd-ufs xs GPT\n{has}")
            });
            let geom = if on.is_empty() { String::new() } else { geom.concat() };
            let mounts = line("/dev/md0", "/") + &line("/dev/gpt/rootfs", "/t");
            let mut r = FakeRunner::default()
                .with("sysctl -n kern.disks", "da1 da2")
                .with("mount -p", &mounts)
                .with("sysctl -n kern.geom.conftxt", &geom);
            for n in ["da1", "da2"] {
                let size = "512\t# sectorsize\n\t1048576\t# mediasize in bytes (1.0M)";
                r = r.with(&format!("diskinfo -v {n}"), &format!("{n}\n\t{size}\n"));
            }
            r
        };
        let das = "/t=da1 /t/var=da1";
        for (on, first, second) in [("da1", "", das), ("da2", both, ""), ("", "", das)] {
            assert_eq!(told(&t, label(on), Family::FreeBsd, "da1"), first, "{on}");
            assert_eq!(told(&t, label(on), Family::FreeBsd, "da2"), second, "{on}");
        }

        // DragonFly: HAMMER2's PFSs.
        let dfly = |mounts: &str| {
            let mut r = FakeRunner::default().with("sysctl -n kern.disks", "vbd0 vbd1 vbd2");
            for n in ["vbd0", "vbd1", "vbd2"] {
                let size = "blksize=512  offset=0x000000000000 size=0x000000100000 1.00 MB";
                r = r.with(
                    &format!("diskinfo /dev/{n}"),
                    &format!("/dev/{n}  {size}\n"),
                );
            }
            let mounts = format!("/dev/vbd0s1a\t/\tufs\trw\t0 0\n{mounts}");
            told(&t, r.with("mount -p", &mounts), Family::DragonFly, "vbd1")
        };
        let pfs = |disk: &str| line(&format!("/dev/{disk}s1d@ROOT"), "/t");
        assert_eq!(dfly(&pfs("vbd1")), "");
        assert_eq!(dfly(&pfs("vbd2")), "/t=vbd2 /t/var=vbd2");
        assert_eq!(dfly(&(pfs("vbd1") + &pfs("vbd2"))), "/t=vbd2 /t/var=vbd2");

        // OpenBSD: sd1's softraid volume is sd3, a disk itself.
        let openbsd = |dev: &str, bioctl: bool| {
            let mut r = FakeRunner::default().with("sysctl -n hw.disknames", "sd0:,sd1:,sd2:,sd3:");
            for (n, kind) in [
                ("sd0", "4.2BSD"),
                ("sd1", "RAID"),
                ("sd2", "4.2BSD"),
                ("sd3", "4.2BSD"),
            ] {
                let parts = [('a', 16320, 64, kind), ('c', 16384, 0, "unused")];
                r = r.with(
                    &format!("disklabel {n}"),
                    &fix::disklabel(16384, None, &parts),
                );
            }
            if bioctl {
                r = r.with("bioctl softraid0", "Volume      Status               Size Device  \nsoftraid0 0 Online        17179566080 sd3     CRYPTO\n          0 Online        17179566080 0:0.0   noencl <sd1a>\n");
            }
            let mounts =
                format!("/dev/sd0a on / type ffs (local)\n/dev/{dev} on /t type ffs (local)\n");
            told(&t, r.with("mount", &mounts), Family::OpenBsd, "sd1")
        };
        assert_eq!(openbsd("sd2a", true), "/t=sd2 /t/var=sd2");
        for (dev, bioctl) in [("sd1d", true), ("sd3a", true), ("sd3a", false)] {
            assert_eq!(openbsd(dev, bioctl), "", "{dev} {bioctl}");
        }

        // NetBSD: a wedge, and a cgd on one.
        let netbsd = |dev: &str| {
            let label = fix::disklabel(16384, None, &[('d', 16384, 0, "unused")]);
            let mut r = FakeRunner::default()
                .with("sysctl -n hw.disknames", "ld0 ld1 ld2 cgd0 dk0 dk1 dk2 dk3")
                .with("cgdconfig -l", "cgd0: dk2\n");
            for (n, dks) in [
                ("ld0", &["dk0"][..]),
                ("ld1", &["dk1", "dk2"]),
                ("ld2", &["dk3"]),
            ] {
                let dks = dks
                    .iter()
                    .map(|d| format!("{d}: n{d}, 16000 blocks at 64, type: ffs\n"));
                let list = format!("/dev/r{n}: wedges:\n{}", dks.collect::<String>());
                r = r.with(&format!("disklabel {n}"), &label);
                r = r.with(&format!("dkctl {n} listwedges"), &list);
            }
            let mounts =
                format!("/dev/dk0 on / type ffs (local)\n/dev/{dev} on /t type ffs (local)\n");
            told(&t, r.with("mount", &mounts), Family::NetBsd, "ld1")
        };
        assert_eq!(netbsd("dk3"), "/t=ld2 /t/var=ld2");
        for dev in ["dk1", "cgd0a", "ld1a"] {
            assert_eq!(netbsd(dev), "", "{dev}");
        }

        // illumos: a pool's datasets, and a UFS on a slice.
        let t = Tree::new("other-load-foreign-illumos");
        let illumos = |mounts: &str| {
            t.file(
                "/etc/mnttab",
                format!("/devices/ramdisk:a\t/\tufs\trw\t0\n{mounts}"),
            );
            let disks = ["c1t0d0", "c1t1d0"].map(|d| {
                t.file(&format!("/dev/rdsk/{d}p0"), vec![0u8; 2048 * 512]);
                format!("SCSI\t{d}\tQEMU\tHARDDISK\t1048576\tno\tno\n")
            });
            let vdev = |n: &str, dev: &str| {
                format!("  pool: {n}\nconfig:\n\n\tNAME STATE\n\t{n} ONLINE\n\t  {dev} ONLINE\n\n")
            };
            let r = FakeRunner::default()
                .with("diskinfo -Hp", &disks.concat())
                .with("zpool list -H -o name,altroot", "own\t/t\nother\t/t\n")
                .with(
                    "zpool status -P",
                    &(vdev("own", "c1t0d0s0") + &vdev("other", "c1t1d0s0")),
                )
                .exits("swap -l", 1);
            told(&t, r, Family::Illumos, "c1t0d0")
        };
        for (dev, kind, want) in [
            ("own/ROOT/omnios", "zfs", ""),
            ("other/ROOT/omnios", "zfs", "/t=c1t1d0 /t/var=c1t1d0"),
            ("/dev/dsk/c1t0d0s3", "ufs", ""),
            ("/dev/dsk/c1t1d0s3", "ufs", "/t=c1t1d0 /t/var=c1t1d0"),
        ] {
            assert_eq!(
                illumos(&format!("{dev}\t/t\t{kind}\trw\t0\n")),
                want,
                "{dev}"
            );
        }

        // Haiku: df's names.
        let t = Tree::new("other-load-foreign-haiku");
        for n in 0..3 {
            t.file(
                &format!("/dev/disk/virtual/virtio_block/{n}/raw"),
                vec![0u8; 2048 * 512],
            );
        }
        let haiku = |dev: &str| {
            let dir = "/dev/disk/virtual/virtio_block";
            let row = |at: &str, dev: &str| {
                format!("{at}\n   bfs      1.0 GiB   1.0 GiB  QAM-P-W {dir}/{dev}\n")
            };
            let df = " Type  Total  Free  Flags  Device\n".to_string()
                + &row("/boot", "0/0")
                + &row("/t", dev);
            told(
                &t,
                FakeRunner::default().with("df", &df),
                Family::Haiku,
                "virtual_virtio_block_1",
            )
        };
        let other = "virtual_virtio_block_2";
        for (dev, want) in [
            ("1/0", String::new()),
            ("1/raw", String::new()),
            ("2/0", format!("/t={other} /t/var={other}")),
            ("2/raw", format!("/t={other} /t/var={other}")),
        ] {
            assert_eq!(haiku(dev), want, "{dev}");
        }
    }

    /// A listing without an answer isn't "nothing is in use" (audit
    /// 2026-12-22): without the mounts or swap every disk is refused, with
    /// --erase too; without the pools, while ZFS is loaded, those that may
    /// hold a vdev; without what stands on what, only when something in use
    /// is on no disk here.
    #[test]
    fn a_listing_without_an_answer_refuses_the_disks_in_doubt() {
        const UNKNOWN: Option<&str> = Some("use_unknown");
        let t = Tree::new("other-load-noanswer");
        // A blank disk, and one with a LUKS container.
        let mut luks = vec![0u8; 2048 * 512];
        let head = crate::probe::luks::sample::luks2("0a1b2c3d-0000-4000-8000-000000000001", "");
        luks[..head.len()].copy_from_slice(&head);
        t.file("/dev/vtbd0", vec![0u8; 2048 * 512])
            .file("/dev/vtbd1", luks);
        let info = "x\n\t512\t# sectorsize\n\t1048576\t# mediasize in bytes (1.0M)\n";
        let root = "/dev/md0\t/\tufs\trw\t0 0\n";
        let mirror = format!("{root}/dev/mirror/gm0\t/mnt\tufs\trw\t0 0\n");
        let sys = |mounts: &str, lost: &[&str]| {
            let mut r = FakeRunner::default()
                .with("sysctl -n kern.disks", "vtbd0 vtbd1")
                .with("diskinfo -v vtbd0", info)
                .with("diskinfo -v vtbd1", info)
                .with("mount -p", mounts)
                .with("swapctl -l", "")
                .with("sysctl -n kern.geom.conftxt", "")
                .with("zpool list -H -o name,altroot", "")
                .with("zpool status -P", "no pools available\n");
            for l in lost {
                r.answers.remove(*l);
            }
            Sys::new(t.root(), Box::new(r), true)
        };
        let codes = |mounts: &str, lost: &[&str]| {
            let got = refusals_with_repo(&sys(mounts, lost), Family::FreeBsd, "/tmp/repo");
            [code_of(&got, "vtbd0").0, code_of(&got, "vtbd1").0]
        };
        let zpool = "zpool list -H -o name,altroot";
        assert_eq!(codes(root, &[]), [None; 2]);
        assert_eq!(codes(root, &["mount -p"]), [UNKNOWN; 2]);
        assert_eq!(codes("tmpfs\t/tmp\ttmpfs\trw\t0 0\n", &[]), [UNKNOWN; 2]);
        assert_eq!(codes(root, &["swapctl -l"]), [UNKNOWN; 2]);
        assert_eq!(codes(root, &["sysctl -n kern.geom.conftxt"]), [None; 2]);
        assert_eq!(
            codes(&mirror, &["sysctl -n kern.geom.conftxt"]),
            [UNKNOWN; 2]
        );
        // ZFS isn't loaded: no pool is imported.
        assert_eq!(codes(root, &[zpool]), [None; 2]);
        t.file("/dev/zfs", "");
        assert_eq!(codes(root, &[zpool]), [None, UNKNOWN]);
        // No pool, so none whose disks to ask for (NetBSD's has no -P).
        assert_eq!(codes(root, &["zpool status -P"]), [None; 2]);
        // An unreadable disk may hold one too.
        crate::bytes::fail_read(&t.p("/dev/vtbd0"), 0);
        assert_eq!(codes(root, &[zpool]), [UNKNOWN; 2]);

        let s = sys(root, &["mount -p"]);
        let args = ["l.json", "--map", "vda=vtbd0", "--erase", "/dev/vtbd0"].map(String::from);
        let crate::load::Parsed::Run(o) = crate::load::parse_args(&args).unwrap() else {
            unreachable!()
        };
        let layout = Layout::from_json(
            crate::json::parse(&crate::load::layout::sample::bios_mbr()).unwrap(),
        )
        .unwrap();
        let m = target::map(&layout, &o, &scan(&s, Family::FreeBsd, &o, &[]), &s);
        let unknown = crate::load::codes::ProblemCode::UseUnknown;
        let p = m.problems.iter().find(|p| p.code == unknown).unwrap();
        assert!(p.text.starts_with("vda -> /dev/vtbd0: `mount -p` doesn't say what is mounted at /, so it isn't known whether this disk is in use "), "{}", p.text);
    }

    /// illumos lists its swap with `swap -l`: a disk with a slice in use as
    /// swap is refused.  A volume's or a file's swap is no disk's; no swap
    /// (exit 1) leaves no disk in doubt, no answer leaves all of them.
    #[test]
    fn illumos_swap_is_in_use() {
        const HEAD: &str = "swapfile             dev    swaplo   blocks     free\n";
        let t = Tree::new("other-load-illumos-swap");
        for d in ["c1t0d0", "c1t1d0"] {
            t.file(&format!("/dev/rdsk/{d}p0"), vec![0u8; 2048 * 512]);
        }
        t.file("/etc/mnttab", "/devices/ramdisk:a\t/\tufs\trw\t0\n");
        let disks = "SCSI\tc1t0d0\tQEMU\tHARDDISK\t1048576\tno\tno\nSCSI\tc1t1d0\tQEMU\tHARDDISK\t1048576\tno\tno\n";
        let got = |swap: Result<&str, i32>| {
            let r = FakeRunner::default()
                .with("diskinfo -Hp", disks)
                .with("zpool list -H -o name,altroot", "");
            let r = match swap {
                Ok(lines) => r.with("swap -l", &format!("{HEAD}{lines}")),
                Err(code) => r.exits("swap -l", code),
            };
            let s = Sys::new(t.root(), Box::new(r), true);
            let got = refusals_with_repo(&s, Family::Illumos, "/tmp/repo");
            let (code, uses) = code_of(&got, "c1t0d0");
            (code, uses.to_vec(), code_of(&got, "c1t1d0").0)
        };
        let slice = "/dev/dsk/c1t0d0s1   102,1         8  2097144  2097144\n";
        let volume = "/dev/zvol/dsk/rpool/swap 90,1         8  2097144  2097144\n";
        let file = "/export/swapfile       -         8   204792   204792\n";
        let used = vec!["c1t0d0s1 is in use as swap".to_string()];
        assert_eq!(got(Ok(slice)), (Some("in_use"), used.clone(), None));
        let all = format!("{volume}{file}{slice}");
        assert_eq!(got(Ok(&all)), (Some("in_use"), used, None));
        assert_eq!(got(Ok(&format!("{volume}{file}"))), (None, vec![], None));
        assert_eq!(got(Err(1)), (None, vec![], None));
        let unknown = Some("use_unknown");
        assert_eq!(got(Err(2)), (unknown, vec![], unknown));
    }

    /// OpenBSD's softraid volumes are disks here themselves: without
    /// bioctl's answer, the disks with a chunk are in doubt.
    #[test]
    fn a_softraid_chunk_without_bioctl_is_in_doubt() {
        use crate::other::labelled::tests as fix;
        let t = Tree::new("other-load-nobioctl");
        let label = |fs: &str| {
            let parts = [('a', 16320, 64, fs), ('c', 16384, 0, "unused")];
            fix::disklabel(16384, None, &parts)
        };
        let r = FakeRunner::default()
            .with("sysctl -n hw.disknames", "sd0:,sd1:,sd2:,sd3:")
            .with("disklabel sd0", &label("4.2BSD"))
            .with("disklabel sd1", &label("RAID"))
            .with("disklabel sd2", &label("4.2BSD"))
            .with("disklabel sd3", &label("4.2BSD"))
            .with("swapctl -l", "")
            .with(
                "mount",
                "/dev/sd0a on / type ffs (local)\n/dev/sd2a on /mnt/usb type ffs (local)\n",
            );
        let s = Sys::new(t.root(), Box::new(r), true);
        let got = refusals_with_repo(&s, Family::OpenBsd, "/mnt/usb/repo");
        let codes = ["sd0", "sd1", "sd2", "sd3"].map(|d| code_of(&got, d).0);
        let want = [
            Some("running_root"),
            Some("use_unknown"),
            Some("backup_drive"),
            None,
        ];
        assert_eq!(codes, want, "{got:?}");
    }

    /// The units' names and what they stand on, as the tools print them.
    #[test]
    fn stacked_unit_names() {
        assert!(unit_part("sd2", "sd2") && unit_part("sd2", "sd2a"));
        assert!(
            !unit_part("sd2", "sd20") && !unit_part("sd2", "sd2ab") && !unit_part("cgd1", "cgd10a")
        );
        assert!(is_unit("raid0", "raid") && !is_unit("raid", "raid") && !is_unit("raidx", "raid"));
        assert_eq!(
            raid_components(
                "Components:\n           /dev/wd0e: optimal\n          component1: failed\nSpares:\n           /dev/wd2e: spare\nComponent label for /dev/wd0e:\n   Row: 0, Column: 0\n"
            ),
            ["/dev/wd0e", "/dev/wd2e"]
        );
    }

    /// BackShot2 openbsd8-495b8c69e4020c85 (cinqcent, tier 1, a target
    /// 750 MB bigger): "disklabel: DIOCWDINFO: Device busy".  The source's
    /// prototype gets the target's own sector count in c and total sectors
    /// before `disklabel -R`; its other lines stay the source's, and on a
    /// target of the source's size the prototype is unchanged.  The script
    /// runs under sh with a stand-in disklabel.
    #[test]
    fn openbsd_label_takes_the_target_s_whole_disk() {
        let t = Tree::new("openbsd-whole-disk");
        let proto = t.p("/run/sd0.disklabel").to_string_lossy().into_owned();
        let src = "# /dev/rsd0c:\ntype: SCSI\nduid: 1a4a1728e6a303a2\nbytes/sector: 512\ntotal sectors: 33554432\nboundstart: 64\nboundend: 33554432\n\n16 partitions:\n#                size           offset  fstype [fsize bsize   cpg]\n  a:         29360064               64  4.2BSD   2048 16384 12960 # /\n  b:          4194304         29360128    swap                    # none\n  c:         33554432                0  unused                    \n";
        let bin = t.p("/bin").to_string_lossy().into_owned();
        std::fs::create_dir_all(&bin).unwrap();
        let run = |total: u64| -> (bool, String) {
            std::fs::create_dir_all(std::path::Path::new(&proto).parent().unwrap()).unwrap();
            std::fs::write(&proto, src).unwrap();
            let fake = format!("{bin}/disklabel");
            std::fs::write(
                &fake,
                format!("#!/bin/sh\n[ \"$1\" = sd1 ] || exit 1\nprintf 'bytes/sector: 512\\ntotal sectors: {total}\\nboundstart: 64\\n'\n"),
            )
            .unwrap();
            crate::testutil::executable(&fake);
            let c = openbsd_whole_disk("sd1", &proto, 33_554_432);
            assert_eq!(c.argv[..2], ["sh", "-c"]);
            let ok = std::process::Command::new("sh")
                .arg("-c")
                .arg(&c.argv[2])
                .env("PATH", format!("{bin}:/usr/bin:/bin"))
                .status()
                .unwrap()
                .success();
            (ok, std::fs::read_to_string(&proto).unwrap())
        };
        // The bigger target: c and total sectors are its own, the rest the source's.
        let (ok, got) = run(35_022_848);
        assert!(ok, "{got}");
        let want = src
            .replace("total sectors: 33554432", "total sectors: 35022848")
            .replace("  c:         33554432", "  c:         35022848");
        assert_eq!(got, want);
        assert!(got.contains("boundend: 33554432\n"), "{got}");
        assert!(
            got.contains("  a:         29360064               64  4.2BSD"),
            "{got}"
        );
        // The source's size: unchanged.
        let (ok, got) = run(33_554_432);
        assert!(ok);
        assert_eq!(got, src);
        // A smaller target: the prototype it always got.
        let (ok, got) = run(30_000_000);
        assert!(ok);
        assert_eq!(got, src);
        // No count read: it stops, the prototype as it was.
        std::fs::write(format!("{bin}/disklabel"), "#!/bin/sh\nexit 1\n").unwrap();
        crate::testutil::executable(format!("{bin}/disklabel"));
        let c = openbsd_whole_disk("sd1", &proto, 33_554_432);
        let ok = std::process::Command::new("sh")
            .arg("-c")
            .arg(&c.argv[2])
            .env("PATH", format!("{bin}:/usr/bin:/bin"))
            .status()
            .unwrap()
            .success();
        assert!(!ok);
        assert_eq!(std::fs::read_to_string(&proto).unwrap(), src);
    }
}
