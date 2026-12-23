//! fstab, mounts, swaps, and every other name of a device: each must be found
//! in the layout.

use super::facts::Facts;
use super::make::{Words, Work, guid};
use super::tables::FstabLine;
use super::{Found, Whence, refuse, volumes};
use crate::entry::show;
use crate::json::{Obj, Value};
use crate::report::Refusal;
use std::collections::{BTreeMap, BTreeSet};

/// `storage.fstab`, `.mounts` and `.swaps`.
#[derive(Debug, Clone, Default)]
pub(super) struct Refs {
    pub fstab: Vec<Value>,
    pub mounts: Vec<Value>,
    pub swaps: Vec<Value>,
}

/// udev's links that are named after the hardware, or its place.
pub(super) const HARDWARE: [&str; 2] = ["/dev/disk/by-id/", "/dev/disk/by-path/"];

/// The value of SPEC if it has the tag TAG (`UUID`), or is udev's link for
/// it.
pub(super) fn tag(spec: &str, tag: &str) -> Option<String> {
    if let Some((by, v)) = spec
        .strip_prefix("/dev/disk/by-")
        .and_then(|s| s.split_once('/'))
    {
        return by.eq(&tag.to_ascii_lowercase()).then(|| unhex(v));
    }
    let v = spec.strip_prefix(tag)?.strip_prefix('=')?;
    let quoted = |q: char| v.strip_prefix(q)?.strip_suffix(q);
    let v = quoted('"').or_else(|| quoted('\'')).unwrap_or(v);
    (!v.is_empty()).then(|| v.into())
}

/// udev writes what a link's name can't have as `\x20`.
pub(super) fn unhex(name: &str) -> String {
    let (mut out, mut rest) = (Vec::new(), name.as_bytes());
    while let Some((b, after)) = rest.split_first() {
        let hex = rest.strip_prefix(b"\\x").and_then(|h| h.get(..2));
        let hex = hex.and_then(|h| std::str::from_utf8(h).ok());
        if let Some(n) = hex.and_then(|h| u8::from_str_radix(h, 16).ok()) {
            out.push(n);
            rest = &rest[4..];
        } else {
            out.push(*b);
            rest = after;
        }
    }
    String::from_utf8(out).unwrap_or_else(|_| name.into())
}

/// Whether SPEC names a device of the layout; KNOWN has what was asked before.
fn there(work: &Work<'_>, spec: &str, known: &mut BTreeMap<String, bool>) -> bool {
    if let Some(is) = known.get(spec) {
        return *is;
    }
    let is = resolve(work, spec, None).is_some();
    known.insert(spec.into(), is);
    is
}

/// The values of `root=` in all the command lines, and where each is.
fn roots(facts: &Facts) -> Vec<(String, String)> {
    words(facts, "root")
}

fn words(facts: &Facts, key: &str) -> Vec<(String, String)> {
    let mut all = Vec::new();
    for (what, c) in refuse::command_lines(facts) {
        for (k, v) in c.iter() {
            // `$` is GRUB's or the shell's to fill in.
            let value = v
                .as_ref()
                .filter(|v| k == key && !v.is_empty() && !v.contains('$'));
            all.extend(value.map(|v| (what.clone(), v.clone())));
        }
    }
    all
}

/// The first `root=` with the tag TAG.
pub(super) fn root(facts: &Facts, name: &str) -> Option<String> {
    roots(facts).iter().find_map(|(_, r)| tag(r, name))
}

/// The UUIDs GRUB's own files look for.
pub(super) fn grub_uuids(facts: &Facts) -> Vec<(String, String)> {
    let mut all = Vec::new();
    for (path, g) in &facts.grub_cfg {
        let ids = g.here().into_iter().flat_map(|g| &g.fs_uuids);
        all.extend(ids.map(|u| (format!("/{}", refuse::slashless(path)), u.clone())));
    }
    for e in &facts.esps {
        for (dir, g) in &e.stubs {
            let ids = g.here().into_iter().flat_map(|g| &g.fs_uuids);
            all.extend(ids.map(|u| (format!("EFI/{dir}/grub.cfg"), u.clone())));
        }
    }
    all
}

/// Every file system's UUID that something names, and what.
pub(super) fn uuids(facts: &Facts) -> Vec<(String, String)> {
    let mut all = Vec::new();
    for l in facts.fstab.here().into_iter().flatten() {
        all.extend(tag(&l.spec, "UUID").map(|u| ("/etc/fstab".to_string(), u)));
    }
    for key in ["root", "resume"] {
        for (what, v) in words(facts, key) {
            all.extend(tag(&v, "UUID").map(|u| (what, u)));
        }
    }
    all.extend(grub_uuids(facts));
    let resume = facts.resume.here().and_then(|r| r.get("RESUME"));
    let resume = resume.and_then(|r| tag(r, "UUID"));
    all.extend(resume.map(|u| ("RESUME= in initramfs-tools".to_string(), u)));
    all
}

/// What a line of fstab or the like names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum How {
    /// Something that is the same on any disk.
    Safe,
    /// The kernel's name of a disk or partition.
    Kernel,
    /// A name of the hardware, or of where it is plugged in.
    Hardware,
}

/// The device SPEC names, and how.  AT is the mount point it is for.
fn resolve(work: &Work<'_>, spec: &str, at: Option<&str>) -> Option<(String, How)> {
    let content = |f: &dyn Fn(&super::fs::Content) -> bool| {
        let mut all = work.contents.iter().filter(|(_, c)| f(c));
        all.next().map(|(n, _)| (n.clone(), How::Safe))
    };
    if let Some(u) = tag(spec, "UUID") {
        return content(&|c| {
            let fat = c.kind == "vfat" && c.uuid.eq_ignore_ascii_case(&u);
            c.kind != "LVM2_member" && (c.uuid == u || fat)
        });
    }
    if let Some(l) = tag(spec, "LABEL") {
        return content(&|c| c.label.as_ref() == Some(&l));
    }
    let part = |f: &dyn Fn(&super::disks::Disk, &super::disks::Part) -> bool| {
        let mut all = work
            .disks
            .iter()
            .flat_map(|d| d.parts.iter().map(move |p| (d, p)));
        all.find(|(d, p)| f(d, p))
            .map(|(_, p)| (p.name.clone(), How::Safe))
    };
    if let Some(u) = tag(spec, "PARTUUID") {
        let u = u.to_ascii_lowercase();
        return part(&|d, p| {
            let mbr = || format!("{}-{:02x}", d.id, p.number) == u;
            if d.gpt {
                p.uuid.as_ref() == Some(&u)
            } else {
                mbr()
            }
        });
    }
    if let Some(l) = tag(spec, "PARTLABEL") {
        return part(&|_, p| p.label.as_ref() == Some(&l));
    }
    if HARDWARE.iter().any(|h| spec.starts_with(h)) {
        let name = at.and_then(|m| work.at(m))?;
        return Some((name.into(), How::Hardware));
    }
    let name = work.device(spec)?;
    let how = if work.part(&name).is_some() {
        How::Kernel
    } else {
        How::Safe
    };
    Some((name, how))
}

/// Whether SPEC of a line of fstab names a disk's file system, not a network
/// share, a file or the kernel's own.
fn on_disk(l: &FstabLine) -> bool {
    const NOT: [&str; 7] = ["sr", "cdrom", "dvd", "fd", "loop", "zram", "shm"];
    // `/dev/shm/x`; all others with one more `/` are volumes, whatever their
    // group's name begins with: `/dev/srv/home`.
    const DIRS: [&str; 2] = ["fd", "shm"];
    let tags = ["UUID=", "LABEL=", "PARTUUID=", "PARTLABEL="];
    if tags.iter().any(|t| l.spec.starts_with(t)) {
        return true;
    }
    // A bind mount can be of any path.
    if option(l, "bind") || option(l, "rbind") {
        return false;
    }
    let name = l.spec.strip_prefix("/dev/");
    name.is_some_and(|n| match n.split_once('/') {
        Some((dir, _)) => !DIRS.contains(&dir),
        None => !NOT.iter().any(|x| n.starts_with(x)),
    })
}

fn option(l: &FstabLine, name: &str) -> bool {
    l.options.split(',').any(|o| o == name)
}

/// Whether the boot goes on without what L mounts.
fn optional(l: &FstabLine) -> bool {
    option(l, "noauto") || option(l, "nofail")
}

fn is_swap(l: &FstabLine) -> bool {
    l.fstype == "swap"
}

/// # Errors
///
/// `reference`: something the system can't do without names a device that
/// isn't in the layout.  `records_disagree` where fstab and the mountlist do.
pub(super) fn plan(work: &mut Work<'_>) -> Result<Refs, Refusal> {
    partition_names(work)?;
    let mut open = Named::default();
    let mut refs = Refs {
        fstab: fstab(work, &mut open)?,
        ..Refs::default()
    };
    root_words(work, &refs.fstab, &mut open)?;
    other_words(work);
    open.say(work);
    unmounted(work, &refs.fstab);
    refs.mounts = mounts(work);
    refs.swaps = work
        .facts
        .swaps
        .here()
        .into_iter()
        .flatten()
        .map(|s| {
            let o = Obj::new().set("file", s.path.as_str());
            o.set("type", s.kind.as_str()).build()
        })
        .collect();
    Ok(refs)
}

/// A PARTUUID or PARTLABEL isn't in any record together with its partition:
/// the mount point says which one it is, and so the partition gets it back.
fn partition_names(work: &mut Work<'_>) -> Result<(), Refusal> {
    let facts = work.facts;
    let mut all: Vec<(String, String, Option<String>)> = Vec::new();
    for l in facts.fstab.here().into_iter().flatten() {
        let name = if is_swap(l) {
            let rows = facts.mountlist.here().into_iter().flatten();
            let mut swaps: Vec<_> = rows.filter(|r| r.mount == "swap").collect();
            if swaps.len() > 1 {
                // Mindi has the name's value where the UUID should be.
                let value = tag(&l.spec, "PARTUUID").or_else(|| tag(&l.spec, "PARTLABEL"));
                let own = |id: &String| value.as_ref().is_some_and(|v| v.eq_ignore_ascii_case(id));
                swaps.retain(|r| r.id.as_ref().is_some_and(own));
            }
            let only = <[_; 1]>::try_from(swaps).ok();
            only.and_then(|[r]| work.device(&r.device))
        } else {
            work.at(&l.file).map(Into::into)
        };
        all.push(("/etc/fstab".into(), l.spec.clone(), name));
    }
    let root = work.at("/").map(ToString::to_string);
    let roots = roots(facts).into_iter();
    all.extend(roots.map(|(what, spec)| (what, spec, root.clone())));
    for (what, spec, name) in all {
        let (uuid, label) = (tag(&spec, "PARTUUID"), tag(&spec, "PARTLABEL"));
        if uuid.is_none() && label.is_none() {
            continue;
        }
        let Some((i, j)) = name.and_then(|n| work.part(&n)) else {
            continue;
        };
        if !work.disks[i].gpt {
            continue;
        }
        let path = format!("/storage/disks/{i}/partitions/{j}");
        let old = &work.disks[i].parts[j];
        let twice = |old: &str| {
            let new = show(spec.as_bytes());
            Refusal::new(
                "reference",
                format!(
                    "{what} names {new}, but {} is {old} already",
                    work.disks[i].parts[j].name
                ),
            )
        };
        if let Some(u) = uuid.and_then(|u| guid(&u)) {
            match &old.uuid {
                Some(o) if *o == u => {}
                Some(o) => return Err(twice(&format!("PARTUUID={o}"))),
                None => {
                    let mut parts = work.disks.iter().flat_map(|d| &d.parts);
                    if let Some(p) = parts.find(|p| p.uuid.as_ref() == Some(&u)) {
                        return Err(Refusal::new(
                            "reference",
                            format!("{what} names PARTUUID={u}, which {} has already", p.name),
                        ));
                    }
                    work.marks
                        .value(format!("{path}/uuid"), Whence::File, &what);
                    work.disks[i].parts[j].uuid = Some(u);
                }
            }
        } else if let Some(l) = label {
            // GPT has room for 36 characters of UTF-16.
            if l.encode_utf16().count() > 36 {
                return Err(twice(
                    "the only partition it could be, and the name is too long",
                ));
            }
            match &old.label {
                Some(o) if *o == l => {}
                Some(o) => return Err(twice(&format!("PARTLABEL={}", show(o.as_bytes())))),
                None => {
                    work.marks
                        .value(format!("{path}/partlabel"), Whence::File, &what);
                    work.disks[i].parts[j].label = Some(l);
                }
            }
        }
    }
    Ok(())
}

/// Names that a new disk may not have.
#[derive(Debug, Default)]
struct Named {
    kernel: BTreeSet<String>,
    hardware: BTreeSet<String>,
}

impl Named {
    fn add(&mut self, how: How, text: String) {
        match how {
            How::Safe => {}
            How::Kernel => drop(self.kernel.insert(text)),
            How::Hardware => drop(self.hardware.insert(text)),
        }
    }

    fn say(self, work: &mut Work<'_>) {
        for (code, all, by) in [
            ("device_name", self.kernel, "the kernel's name"),
            ("hardware_name", self.hardware, "a name of the hardware"),
        ] {
            if all.is_empty() {
                continue;
            }
            let list: Vec<String> = all.into_iter().collect();
            let words = Words {
                what: list.join("; "),
                why: format!("that is {by}, and the new disk may have another"),
                risk: "then the system doesn't find it.  Edit the line after the restore, \
                       before the first start"
                    .into(),
                ..Words::default()
            };
            let from = (Whence::File, "/etc/fstab and the kernel command line");
            work.marks.left_out(code, Vec::new(), from, words);
        }
    }
}

/// Mindi's own reason for leaving SPEC out of the mountlist.
fn reason(facts: &Facts, spec: &str) -> String {
    let mut all = facts.excluded.iter();
    let why = all.find(|(d, _)| d == spec);
    why.map_or_else(String::new, |(d, why)| {
        let (d, why) = (show(d.as_bytes()), show(why.as_bytes()));
        format!(".  Mondo left {d} out: {why}")
    })
}

/// Whether what L names is on a disk or a group that isn't made.
fn left_out(work: &Work<'_>, l: &FstabLine) -> bool {
    let id = ["UUID", "LABEL"].iter().find_map(|t| tag(&l.spec, t));
    let mut rows = work.facts.mountlist.here().into_iter().flatten();
    rows.any(|r| {
        let same = if is_swap(l) {
            r.mount == "swap" && (r.device == l.spec || (id.is_some() && r.id == id))
        } else {
            r.mount == l.file
        };
        same && work.device(&r.device).is_none()
    })
}

fn fstab(work: &mut Work<'_>, open: &mut Named) -> Result<Vec<Value>, Refusal> {
    let facts = work.facts;
    let lines: &[FstabLine] = facts.fstab.here().map_or(&[], |l| l);
    let mut found: Vec<Option<String>> = Vec::new();
    let mut missing = Vec::new();
    for l in lines {
        let at = l.file.starts_with('/').then_some(l.file.as_str());
        let name = if on_disk(l) {
            // One that is made empty can't be mounted.
            resolve(work, &l.spec, at).filter(|(n, _)| work.contents.contains_key(n))
        } else {
            None
        };
        let (spec, file) = (show(l.spec.as_bytes()), show(l.file.as_bytes()));
        let Some((name, how)) = name else {
            found.push(None);
            if on_disk(l) && !left_out(work, l) {
                if at.is_some_and(|m| refuse::needed(facts, m)) {
                    let why = reason(facts, &l.spec);
                    let text = format!(
                        "/etc/fstab, line {}, names {spec} for {file}, which nothing in the \
                         backup has{why}",
                        l.line
                    );
                    return Err(Refusal::new("reference", text));
                }
                missing.push((l, reason(facts, &l.spec)));
            }
            continue;
        };
        let text = format!("/etc/fstab has {spec} for {file}");
        if optional(l) && how != How::Safe {
            let text = format!("{text}, a name that the new disk may not have");
            work.marks.note("device_name", text);
        } else {
            open.add(how, text);
        }
        agrees(work, l, &name)?;
        found.push(Some(name));
    }
    for (l, why) in missing {
        gone(work, l, &why);
    }
    if work.uefi {
        esp(work, lines, &found)?;
    }
    let root = lines
        .iter()
        .zip(&found)
        .any(|(l, f)| l.file == "/" && f.is_some());
    if !root {
        let text = "/etc/fstab has no line for / that names a device of the backup";
        return Err(Refusal::new("reference", text));
    }
    let keep = once(work, lines, &found)?;
    let mut out = Vec::new();
    for (l, name) in lines
        .iter()
        .zip(found)
        .enumerate()
        .filter(|(i, _)| keep[*i])
        .map(|x| x.1)
    {
        if name.is_some() {
            let path = format!("/storage/fstab/{}/resolves_to", out.len());
            work.marks.value(path, Whence::File, "/etc/fstab");
        }
        out.push(
            Obj::new()
                .set("spec", l.spec.as_str())
                .set("file", l.file.as_str())
                .set("type", l.fstype.as_str())
                .set("options", l.options.as_str())
                .set("freq", u64::from(l.freq))
                .set("passno", u64::from(l.passno))
                .set("resolves_to", name)
                .build(),
        );
    }
    Ok(out)
}

/// The device NAME, which L names, against its type and the mountlist's row
/// for the same mount point.
fn agrees(work: &Work<'_>, l: &FstabLine, name: &str) -> Result<(), Refusal> {
    let file = show(l.file.as_bytes());
    let Some(c) = work.contents.get(name) else {
        return Ok(());
    };
    if !refuse::type_agrees(&l.fstype, &c.kind) {
        return Err(super::fs::disagree(
            &format!("the file system at {file}"),
            (&c.kind, "mountlist.txt"),
            (&l.fstype, "/etc/fstab"),
            None,
        ));
    }
    // `fs` has put right what Mindi got wrong.
    let there = |c: &super::fs::Content| c.mount.as_ref() == Some(&l.file);
    let other = work.contents.iter().find(|(_, c)| there(c));
    let Some((other, _)) = other.filter(|_| !there(c)) else {
        return Ok(());
    };
    let (row, line) = (work.called(other), work.called(name));
    let what = format!("the device of {file}");
    let (row, line) = (
        (row.as_str(), "mountlist.txt"),
        (line.as_str(), "/etc/fstab"),
    );
    Err(super::fs::disagree(&what, row, line, None))
}

/// A line that nothing in the backup answers, for something the system can
/// start without.
fn gone(work: &mut Work<'_>, l: &FstabLine, why: &str) {
    let (spec, file) = (show(l.spec.as_bytes()), show(l.file.as_bytes()));
    if optional(l) {
        let text = format!("/etc/fstab names {spec} for {file}, which isn't in the backup{why}");
        work.marks.note("mount_missing", text);
        return;
    }
    let words = Words {
        what: format!("/etc/fstab names {spec} for {file}, which the new system won't have"),
        why: format!("the backup doesn't have it{why}"),
        risk: "the restored system waits for it at boot, and may stop there".into(),
        ..Words::default()
    };
    let from = (Whence::File, "/etc/fstab");
    work.marks
        .left_out("mount_missing", Vec::new(), from, words);
}

/// Every EFI system partition with a loader must be one fstab mounts: its
/// files would go into the file system above it else.
fn esp(work: &Work<'_>, lines: &[FstabLine], found: &[Option<String>]) -> Result<(), Refusal> {
    let mounted = |m: &str| {
        let mut all = lines.iter().zip(found);
        all.any(|(l, f)| l.file == m && f.is_some())
    };
    let Some(e) = work.facts.esps.iter().find(|e| !mounted(&e.mount)) else {
        return Ok(());
    };
    Err(Refusal::new(
        "esp",
        format!(
            "the EFI system partition {} isn't in /etc/fstab; its files are in the backup, but \
             its UUID isn't recorded",
            show(e.mount.as_bytes())
        ),
    ))
}

/// Which lines to keep, so that nothing is mounted twice at one place.
fn once(
    work: &mut Work<'_>,
    lines: &[FstabLine],
    found: &[Option<String>],
) -> Result<Vec<bool>, Refusal> {
    let facts = work.facts;
    let mut keep = vec![true; lines.len()];
    let mut first: BTreeMap<&str, usize> = BTreeMap::new();
    for (i, l) in lines
        .iter()
        .enumerate()
        .filter(|(_, l)| l.file.starts_with('/'))
    {
        let Some(&j) = first.get(l.file.as_str()) else {
            first.insert(&l.file, i);
            continue;
        };
        let file = show(l.file.as_bytes());
        let mut drop = i;
        if found[i] != found[j] {
            let mut mounts = facts.mounts.here().into_iter().flatten();
            let on = mounts
                .find(|m| m.target == l.file)
                .and_then(|m| work.device(&m.source));
            if on.is_some() && on == found[i] {
                drop = j;
                first.insert(&l.file, i);
            } else if on.is_none() || on != found[j] {
                let of = |k: usize| show(lines[k].spec.as_bytes());
                let line = |k: usize| format!("line {} of /etc/fstab", lines[k].line);
                let what = format!("the device of {file}");
                let (a, b) = ((of(j), line(j)), (of(i), line(i)));
                return Err(super::fs::disagree(&what, (&a.0, &a.1), (&b.0, &b.1), None));
            }
        }
        keep[drop] = false;
        let line = lines[drop].line;
        let text = format!("/etc/fstab has {file} twice; line {line} isn't used for the restore");
        work.marks.note("fstab_twice", text);
    }
    Ok(keep)
}

/// Every `root=` must be the device of `/`, and dracut must be told to turn
/// its volume on.
fn root_words(work: &Work<'_>, fstab: &[Value], open: &mut Named) -> Result<(), Refusal> {
    let facts = work.facts;
    let mut lines = fstab.iter().filter(|l| l.get_str("file") == Some("/"));
    let own = lines.find_map(|l| l.get_str("resolves_to"));
    let own = own.unwrap_or_default().to_string();
    let mut seen = BTreeSet::new();
    for (what, spec) in roots(facts) {
        // The same in every entry of a menu.
        if !seen.insert(spec.clone()) {
            continue;
        }
        let shown = show(spec.as_bytes());
        let Some((name, how)) = resolve(work, &spec, Some("/")) else {
            let why = reason(facts, &spec);
            let text = format!("root={shown} in {what} names what nothing in the backup has{why}");
            return Err(Refusal::new("reference", text));
        };
        if name != own {
            return Err(super::fs::disagree(
                "the device of /",
                (&work.called(&own), "/etc/fstab"),
                (&work.called(&name), &what),
                None,
            ));
        }
        open.add(how, format!("the kernel command line has root={shown}"));
    }
    let lv = work.volumes.lvs.iter().find(|l| l.name == own);
    let Some((vg, lv)) = lv.map(|l| (l.vg.clone(), format!("{}/{}", l.vg, l.volume))) else {
        return Ok(());
    };
    for (what, c) in refuse::command_lines(facts) {
        let of = |key: &str| -> Vec<&str> {
            let all = c.iter().filter(|(k, _)| k == key);
            all.filter_map(|(_, v)| v.as_deref()).collect()
        };
        let (lvs, vgs) = (of("rd.lvm.lv"), of("rd.lvm.vg"));
        // Without any dracut turns on all it finds.
        if lvs.is_empty() && vgs.is_empty() {
            continue;
        }
        if !lvs.contains(&lv.as_str()) && !vgs.contains(&vg.as_str()) {
            return Err(Refusal::new(
                "reference",
                format!("{what} has rd.lvm.lv= or rd.lvm.vg=, but none for {lv}, which is /"),
            ));
        }
    }
    Ok(())
}

/// Names in one note: more than these nobody reads.
const LOST_MAX: usize = 100;

/// What the system starts without: notes.
fn other_words(work: &mut Work<'_>) {
    let facts = work.facts;
    let known = volumes::known(facts);
    let volumes: BTreeSet<String> = known.iter().map(|(vg, lv)| format!("{vg}/{lv}")).collect();
    let groups: BTreeSet<&String> = known.iter().map(|(vg, _)| vg).collect();
    let mut lost: BTreeSet<String> = BTreeSet::new();
    for (what, v) in words(facts, "rd.lvm.lv") {
        if !volumes.contains(&v) {
            lost.insert(format!("rd.lvm.lv={} in {what}", show(v.as_bytes())));
        }
    }
    for (what, v) in words(facts, "rd.lvm.vg") {
        if !groups.contains(&v) {
            lost.insert(format!("rd.lvm.vg={} in {what}", show(v.as_bytes())));
        }
    }
    let mut resume = words(facts, "resume");
    let file = facts.resume.here().and_then(|r| r.get("RESUME"));
    let file = file.filter(|r| !matches!(r.as_str(), "" | "none" | "auto"));
    resume.extend(file.map(|r| ("/etc/initramfs-tools/conf.d/resume".to_string(), r.clone())));
    let mut seen = BTreeMap::new();
    for (what, v) in resume {
        if lost.len() > LOST_MAX {
            break;
        }
        // The file system of a swap file.
        let file = v.starts_with('/') && !v.starts_with("/dev/");
        if !file && !there(work, &v, &mut seen) {
            lost.insert(format!("resume={} in {what}", show(v.as_bytes())));
        }
    }
    for (what, u) in grub_uuids(facts) {
        if lost.len() > LOST_MAX {
            break;
        }
        if !there(work, &format!("UUID={u}"), &mut seen) {
            lost.insert(format!("the UUID {} in {what}", show(u.as_bytes())));
        }
    }
    if !lost.is_empty() {
        let more = if lost.len() > LOST_MAX {
            ", and more"
        } else {
            ""
        };
        let list: Vec<String> = lost.into_iter().take(LOST_MAX).collect();
        let text = format!(
            "named, but nothing in the backup has it: {}{more}",
            list.join(", ")
        );
        work.marks.note("not_found", text);
    }
    if facts.lvm_devnames == Found::Here(true) && !work.volumes.groups.is_empty() {
        work.marks.note(
            "lvm_devices",
            "/etc/lvm/devices/system.devices names a physical volume by its device; on a disk \
             of another name LVM looks for it by its id",
        );
    }
}

/// What was mounted, or in use as swap, that no line of FSTAB, the layout's,
/// brings back.
fn unmounted(work: &mut Work<'_>, fstab: &[Value]) {
    const NOT: [&str; 3] = ["loop", "sr", "fuse"];
    // With one more `/` it is a volume: `/dev/srv/home`.
    let disk = |d: &str| {
        let name = d.strip_prefix("/dev/");
        name.is_some_and(|n| n.contains('/') || !NOT.iter().any(|x| n.starts_with(x)))
    };
    let facts = work.facts;
    let resolved = fstab.iter().filter(|l| l.get_str("resolves_to").is_some());
    let mut listed: BTreeSet<&str> = resolved.filter_map(|l| l.get_str("file")).collect();
    let lines = facts.fstab.here().into_iter().flatten();
    // A bind mount has its files where it is bound from.
    let bound = lines.filter(|l| option(l, "bind") || option(l, "rbind"));
    listed.extend(bound.map(|l| l.file.as_str()));

    let rows = facts.mountlist.here().into_iter().flatten();
    let rows = rows.map(|r| (r.device.as_str(), r.mount.as_str()));
    let mounts = facts.mounts.here().into_iter().flatten();
    let mounts = mounts.map(|m| (m.source.as_str(), m.target.as_str()));
    let by_hand: BTreeSet<String> = rows
        .chain(mounts)
        .filter(|(d, _)| disk(d))
        .filter(|(_, at)| at.starts_with('/') && !listed.contains(at))
        .filter(|(_, at)| refuse::files_at(facts, at) > 0)
        .map(|(d, at)| format!("{} at {}", show(d.as_bytes()), show(at.as_bytes())))
        .collect();
    if !by_hand.is_empty() {
        let list: Vec<String> = by_hand.into_iter().collect();
        let words = Words {
            what: format!("mounted, but not by /etc/fstab: {}", list.join(", ")),
            why: "/etc/fstab has no line for it, but the backup has files of it".into(),
            risk: "its files go into the file system above it, which may be too small".into(),
            ..Words::default()
        };
        let from = (Whence::Record, "mountlist.txt and mount in Mondo's log");
        work.marks.left_out("not_mounted", Vec::new(), from, words);
    }

    let used: BTreeSet<&str> = fstab
        .iter()
        .filter_map(|l| l.get_str("resolves_to"))
        .collect();
    let swaps = work.contents.iter().filter(|(_, c)| c.kind == "swap");
    let idle: Vec<&str> = swaps
        .map(|(name, _)| name.as_str())
        .filter(|n| !used.contains(n))
        .collect();
    if !idle.is_empty() {
        let text = format!(
            "made, but not used by /etc/fstab: the swap on {}",
            idle.join(", ")
        );
        work.marks.note("swap_unused", text);
    }
}

/// `mount`'s lines for the devices of the layout.
fn mounts(work: &mut Work<'_>) -> Vec<Value> {
    let Some(all) = work.facts.mounts.here() else {
        work.marks.note(
            "no_mounts",
            "the options that the file systems were mounted with aren't known: `load` uses \
             fstab's alone",
        );
        return Vec::new();
    };
    let mut out = Vec::new();
    for m in all {
        let Some(name) = work.device(&m.source) else {
            continue;
        };
        let path = format!("/storage/mounts/{}", out.len());
        work.marks.value(path, Whence::Log, "mount in Mondo's log");
        out.push(
            Obj::new()
                .set("source", m.source.as_str())
                .set("device", name)
                .set("target", m.target.as_str())
                .set("fstype", m.fstype.as_str())
                .set("options", m.options.as_str())
                .build(),
        );
    }
    out
}

#[cfg(test)]
mod tests {
    use super::super::fdisk::TableKind;
    use super::super::mountlist::RowSize;
    use super::super::testing::*;
    use super::*;

    const ID: &str = "48334649-cf12-462e-ac15-000000000001";

    #[test]
    fn of_several_swaps_the_one_with_the_value_has_the_name() {
        let mut f = ubuefi();
        let other = ID.replace("0001", "0002");
        vda(&mut f).parts.clear();
        let parts = [
            "1 2048 1562624 EFI System",
            "2 1564672 27000000 Linux filesystem",
            "3 28565504 2097152 Linux swap",
            "4 30662656 2097152 Linux swap",
        ];
        vda(&mut f).parts = disk("/dev/vda", 0, TableKind::Gpt, "", &parts).parts;
        here(&mut f.mountlist)[0].size = RowSize::Kib(13_500_000);
        for (n, id) in [(3, &other), (4, &ID.to_string())] {
            row(&mut f, &format!("/dev/vda{n} swap swap 1048576 {id}"));
        }
        line(
            &mut f,
            &format!("PARTUUID={} none swap sw 0", ID.to_uppercase()),
        );
        line(&mut f, &format!("PARTUUID={other} none swap sw 0"));
        f.partitions = Found::Absent;
        f.df = Found::Absent;
        f.df_inodes = Found::Absent;
        let v = made(&f, &[]);
        let uuid = |i| at(&v, &format!("/storage/disks/0/partitions/{i}/uuid")).as_str();
        assert_eq!((uuid(2), uuid(3)), (Some(other.as_str()), Some(ID)));
    }

    #[test]
    fn a_menu_full_of_names_is_not_listed_whole() {
        let mut f = deb();
        let words: Vec<String> = (0..4000).map(|i| format!("resume=UUID=x{i}")).collect();
        f.cmdline = Found::Here(cmdline(&words.join(" ")));
        let v = made(&f, &[]);
        let mut all = v.arr_at(&["mondo", "notes"]).iter();
        let note = all
            .find(|n| n.get_str("code") == Some("not_found"))
            .unwrap();
        let text = note.get_str("text").unwrap();
        assert_eq!(text.matches("resume=").count(), LOST_MAX);
        assert!(text.ends_with(", and more"));
    }

    /// The last row won, and `root=` was then the device of nothing.
    #[test]
    fn a_root_that_is_mounted_twice_is_still_the_root() {
        let mut f = deb();
        let id = here(&mut f.mountlist)[0].id.clone().unwrap();
        row(&mut f, &format!("/dev/vda3 /srv/all ext4 13775872 {id}"));
        mount(&mut f, "/dev/vda3 /srv/all ext4 rw");
        below(&mut f, "srv/all", 9);
        f.cmdline = Found::Here(cmdline(&format!("root=UUID={id}")));
        made(&f, &[]);
        f.cmdline = Found::Here(cmdline("root=/dev/vda1"));
        refused(
            &f,
            &[],
            "records_disagree",
            "the device of / is vda3 by /etc/fstab",
        );
    }

    #[test]
    fn a_tag_is_found_in_each_of_its_spellings() {
        for spec in [
            "LABEL=a b",
            "LABEL=\"a b\"",
            "LABEL='a b'",
            "/dev/disk/by-label/a\\x20b",
        ] {
            assert_eq!(tag(spec, "LABEL").as_deref(), Some("a b"), "{spec}");
        }
        assert_eq!(tag("PARTLABEL=x", "LABEL"), None);
        assert_eq!(tag("LABEL=", "LABEL"), None);
        assert_eq!(
            tag("/dev/disk/by-uuid/DF75-11F7", "UUID").as_deref(),
            Some("DF75-11F7")
        );
        assert_eq!(unhex("a\\x2"), "a\\x2");
    }

    fn mountlist_has_no_ids(f: &mut Facts) {
        for r in here(&mut f.mountlist) {
            if r.mount == "/" {
                r.id = None;
            }
        }
    }

    /// `/dev/srv` is no optical drive, and `mdata` no array.
    #[test]
    fn a_group_can_have_any_name() {
        let id = "11111111-2222-3333-4444-555555555555";
        for vg in [
            "srv", "fdata", "looper", "loop", "cdrom", "zram0", "mdata", "mpath1", "via_x",
        ] {
            for dev in [format!("/dev/{vg}/home"), format!("/dev/mapper/{vg}-home")] {
                let mut f = rlvm();
                data_group(&mut f, vg, &["home"]);
                row(&mut f, &format!("/dev/mapper/{vg}-home /home xfs lvm {id}"));
                line(&mut f, &format!("{dev} /home xfs defaults"));
                below(&mut f, "home", 5);
                let v = made(&f, &[]);
                let to = at(&v, "/storage/fstab/3/resolves_to");
                assert!(to.as_str().is_some_and(|t| t.starts_with("dm-")), "{dev}");
                // Mounted by hand it is reported.
                here(&mut f.fstab).pop();
                here(&mut f.mountlist).pop();
                row(&mut f, &format!("/dev/{vg}/home /home xfs lvm {id}"));
                let v = made(&f, &[]);
                assert_eq!(open(&v), ["not_mounted", "xfs_features"], "{dev}");
            }
        }
        let on = |spec: &str| {
            let mut f = Facts::default();
            line(&mut f, &format!("{spec} /mnt ext4 noauto"));
            on_disk(&here(&mut f.fstab)[0])
        };
        for no in [
            "/dev/sr0",
            "/dev/cdrom",
            "/dev/fd0",
            "/dev/loop3",
            "/dev/shm/x",
        ] {
            assert!(!on(no), "{no}");
        }
    }

    #[test]
    fn a_label_in_a_links_name_can_have_any_character() {
        for (link, label) in [
            ("R\\x26D", "R&D"),
            ("a\\x28b\\x29", "a(b)"),
            ("my\\x20disk\\x2f1", "my disk/1"),
        ] {
            let mut f = deb();
            here(&mut f.fstab)[1].spec = format!("/dev/disk/by-label/{link}");
            let v = made(&f, &[]);
            let to = at(&v, "/storage/fstab/1/resolves_to");
            assert_eq!(to.as_str(), Some("vda1"), "{link}");
            let c = at(&v, "/storage/disks/0/partitions/0/content");
            assert_eq!(c.get_str("label"), Some(label));
        }
    }

    #[test]
    fn a_partuuid_on_gpt_goes_back_to_its_partition() {
        for (fstab, words) in [(true, false), (false, true), (true, true)] {
            let mut f = ubuefi();
            let spec = format!("PARTUUID={}", ID.to_uppercase());
            if fstab {
                here(&mut f.fstab)[0].spec.clone_from(&spec);
            }
            if words {
                f.cmdline = Found::Here(cmdline(&format!("root={spec} ro")));
            }
            let v = made(&f, &[]);
            let p = at(&v, "/storage/disks/0/partitions/1");
            assert_eq!(p.get_str("uuid"), Some(ID));
            assert_eq!(from(&v, "/storage/disks/0/partitions/1/uuid"), "file");
            assert_eq!(
                at(&v, "/storage/fstab/0/resolves_to").as_str(),
                Some("vda2")
            );
            assert_eq!(open(&v), ["efi_entry", "ext_features"]);
        }
        // Two for one partition, and one for two.
        let mut f = ubuefi();
        here(&mut f.fstab)[0].spec = format!("PARTUUID={ID}");
        f.cmdline = Found::Here(cmdline(
            "root=PARTUUID=48334649-cf12-462e-ac15-000000000002",
        ));
        refused(&f, &[], "reference", "already");
        here(&mut f.fstab)[1].spec = format!("PARTUUID={ID}");
        f.cmdline = Found::Absent;
        refused(&f, &[], "reference", "which vda2 has already");
    }

    #[test]
    fn a_partuuid_on_an_mbr_is_its_signature_and_number() {
        let mut f = deb();
        here(&mut f.fstab)[0].spec = "PARTUUID=6fbfc5db-03".into();
        let v = made(&f, &[]);
        assert_eq!(
            at(&v, "/storage/fstab/0/resolves_to").as_str(),
            Some("vda3")
        );
        for no in ["6fbfc5db-07", "6fbfc5dc-03"] {
            here(&mut f.fstab)[0].spec = format!("PARTUUID={no}");
            refused(&f, &[], "reference", no);
        }
        // Another partition than the mountlist has there.
        here(&mut f.fstab)[0].spec = "PARTUUID=6fbfc5db-01".into();
        refused(&f, &[], "records_disagree", "the device of /");
    }

    #[test]
    fn a_partlabel_goes_back_too() {
        let mut f = ubuefi();
        here(&mut f.fstab)[0].spec = "PARTLABEL=root".into();
        let v = made(&f, &[]);
        let p = at(&v, "/storage/disks/0/partitions/1");
        assert_eq!(p.get_str("partlabel"), Some("root"));
        assert_eq!(open(&v), ["efi_entry", "ext_features"]);
    }

    #[test]
    fn a_root_by_label_gives_the_label_back() {
        let mut f = ubuefi();
        f.cmdline = Found::Here(cmdline("root=LABEL=cloudimg-rootfs ro"));
        let v = made(&f, &[]);
        let c = at(&v, "/storage/disks/0/partitions/1/content");
        assert_eq!(c.get_str("label"), Some("cloudimg-rootfs"));
        // And a UUID in the command line alone is the root's.
        let mut f = ubuefi();
        mountlist_has_no_ids(&mut f);
        here(&mut f.fstab)[0].spec = "LABEL=r".into();
        let v = made(&f, &[]);
        let c = at(&v, "/storage/disks/0/partitions/1/content");
        assert_eq!(c.get_str("uuid"), Some(UROOT));
    }

    #[test]
    fn names_that_a_new_disk_may_not_have_are_left_to_the_user() {
        let mut f = deb();
        here(&mut f.fstab)[0].spec = "/dev/vda3".into();
        assert_eq!(open(&made(&f, &[])), ["device_name", "ext_features"]);
        f.cmdline = Found::Here(cmdline("root=/dev/vda3 ro"));
        assert_eq!(open(&made(&f, &[])), ["device_name", "ext_features"]);
        let mut f = deb();
        here(&mut f.fstab)[1].spec = "/dev/disk/by-id/ata-X-part1".into();
        let v = made(&f, &[]);
        assert_eq!(open(&v), ["ext_features", "hardware_name"]);
        assert_eq!(
            at(&v, "/storage/fstab/1/resolves_to").as_str(),
            Some("vda1")
        );
        here(&mut f.fstab)[1].options = "nofail".into();
        let v = made(&f, &[]);
        assert_eq!(open(&v), ["ext_features"]);
        assert!(notes(&v).contains(&"device_name"));
        // An LV's name is the same everywhere: `rlvm` has root= by it.
        let mut f = rlvm();
        here(&mut f.fstab)[0].spec = "/dev/rl_rocky10-lvm/root".into();
        assert_eq!(open(&made(&f, &[])), ["xfs_features"]);
    }

    #[test]
    fn a_line_nothing_answers_is_a_refusal_an_open_point_or_a_note() {
        let lost = "UUID=99999999-2222-3333-4444-555555555555";
        let mut f = deb();
        line(&mut f, &format!("{lost} /mnt/usb ext4 noauto"));
        let v = made(&f, &[]);
        assert_eq!(open(&v), ["ext_features"]);
        assert!(notes(&v).contains(&"mount_missing"));

        f.excluded = vec![(lost.into(), "no such device".into())];
        here(&mut f.fstab)[5].options = "defaults".into();
        let v = made(&f, &[]);
        assert_eq!(open(&v), ["ext_features", "mount_missing"]);
        let what = v.arr_at(&["mondo", "open"]).iter();
        let mut missing = what.filter(|o| o.get_str("code") == Some("mount_missing"));
        let why = missing.next().unwrap().get_str("why").unwrap();
        assert!(why.contains("no such device"), "{why}");

        // With files it would be the file system above that gets them.
        below(&mut f, "mnt/usb", 1);
        refused(&f, &[], "reference", "no such device");
        let mut f = deb();
        here(&mut f.fstab)[1].spec = lost.into();
        here(&mut f.mountlist).remove(1);
        refused(&f, &[], "reference", "line 2, names UUID=99999999");
        let mut f = deb();
        here(&mut f.fstab).remove(0);
        refused(&f, &[], "reference", "no line for /");
    }

    #[test]
    fn what_is_on_no_disk_is_no_concern() {
        let mut f = deb();
        for l in [
            "server:/x /net nfs defaults",
            "tmpfs /tmp tmpfs defaults",
            "/srv/a /srv/b none bind",
            "proc /proc proc defaults",
            "/swapfile none swap sw",
            "/dev/zram0 none swap defaults",
        ] {
            line(&mut f, l);
        }
        let v = made(&f, &[]);
        assert_eq!(open(&v), ["ext_features"]);
        for i in 5..11 {
            assert!(at(&v, &format!("/storage/fstab/{i}/resolves_to")).is_null());
        }
    }

    #[test]
    fn root_must_be_there_and_be_the_same_everywhere() {
        let mut f = deb();
        f.cmdline = Found::Here(cmdline("root=/dev/vda9"));
        refused(
            &f,
            &[],
            "reference",
            "root=/dev/vda9 in the kernel command line",
        );
        f.cmdline = Found::Here(cmdline(&format!("root=UUID={BOOT}")));
        refused(&f, &[], "records_disagree", "the device of / is vda3");
        // What GRUB or the shell fills in isn't known here.
        f.cmdline = Found::Here(cmdline("root=$root"));
        assert_eq!(open(&made(&f, &[])), ["ext_features"]);
    }

    #[test]
    fn dracut_must_be_told_of_the_roots_volume() {
        let mut f = rlvm();
        let words = format!("root={LV_ROOT} rd.lvm.lv=rl_rocky10-lvm/swap");
        f.kernel_cmdline = Found::Here(cmdline(&words));
        refused(&f, &[], "reference", "none for rl_rocky10-lvm/root");
        f.kernel_cmdline =
            Found::Here(cmdline(&format!("root={LV_ROOT} rd.lvm.vg=rl_rocky10-lvm")));
        assert_eq!(open(&made(&f, &[])), ["xfs_features"]);
        // Without any it finds all by itself.
        f.kernel_cmdline = Found::Here(cmdline(&format!("root={LV_ROOT} ro")));
        assert_eq!(open(&made(&f, &[])), ["xfs_features"]);
        let more = format!("root={LV_ROOT} rd.lvm.lv=rl_rocky10-lvm/root rd.lvm.lv=old/x");
        f.kernel_cmdline = Found::Here(cmdline(&more));
        assert!(notes(&made(&f, &[])).contains(&"not_found"));
    }

    #[test]
    fn resume_and_grubs_uuids_are_only_told_of() {
        let mut f = deb();
        assert!(!notes(&made(&f, &[])).contains(&"not_found"));
        let lost = "UUID=99999999-2222-3333-4444-555555555555";
        f.resume = shell(&[("RESUME", lost)]);
        let v = made(&f, &[]);
        assert_eq!(open(&v), ["ext_features"]);
        let all = v.arr_at(&["mondo", "notes"]);
        let note = all
            .iter()
            .find(|n| n.get_str("code") == Some("not_found"))
            .unwrap();
        assert!(note.get_str("text").unwrap().contains("conf.d/resume"));
        for none in ["none", "auto", "", "/swapfile"] {
            f.resume = shell(&[("RESUME", none)]);
            assert!(!notes(&made(&f, &[])).contains(&"not_found"), "{none}");
        }
    }

    #[test]
    fn a_line_twice_is_used_once() {
        let mut f = deb();
        line(&mut f, "/dev/vda1 /boot ext4 defaults 2");
        let v = made(&f, &[]);
        assert_eq!(v.arr_at(&["storage", "fstab"]).len(), 5);
        assert!(notes(&v).contains(&"fstab_twice"));

        // Two devices at one place: `mount` says which.
        let two = |f: &mut Facts| {
            let id = "11111111-2222-3333-4444-555555555555";
            row(f, &format!("/dev/vdb1 /boot ext4 1048576 {id}"));
            line(f, &format!("UUID={id} /boot ext4 defaults 2"));
            here(&mut f.fdisk)[1] = disk(
                "/dev/vdb",
                12_884_901_888,
                TableKind::Dos,
                "11223344",
                &["1 2048 2097152 83"],
            );
        };
        let mut f = deb();
        two(&mut f);
        let v = made(&f, &[]);
        assert_eq!(
            at(&v, "/storage/fstab/1/resolves_to").as_str(),
            Some("vda1")
        );
        assert_eq!(v.arr_at(&["storage", "fstab"]).len(), 5);
        here(&mut f.mounts)[1].source = "/dev/vdb1".into();
        let v = made(&f, &[]);
        assert_eq!(
            at(&v, "/storage/fstab/4/resolves_to").as_str(),
            Some("vdb1")
        );
        f.mounts = Found::Absent;
        refused(&f, &[], "records_disagree", "line 2 of /etc/fstab");
    }

    #[test]
    fn a_mount_by_hand_with_files_is_told_of() {
        let mut f = deb();
        below(&mut f, "mnt/work", 12);
        let v = made(&f, &[]);
        assert_eq!(open(&v), ["ext_features", "not_mounted"]);
        // The layout's mounts are those of its own devices.
        assert_eq!(v.arr_at(&["storage", "mounts"]).len(), 2);
        f.mounts = Found::Absent;
        let v = made(&f, &[]);
        assert!(notes(&v).contains(&"no_mounts"));
        assert_eq!(v.arr_at(&["storage", "mounts"]).len(), 0);

        // A tag in the wrong case is none, to `mount` too.
        let mut f = deb();
        here(&mut f.fstab)[1].spec = format!("uuid={BOOT}");
        assert_eq!(open(&made(&f, &[])), ["ext_features", "not_mounted"]);
        // Bound to where it is.
        let mut f = deb();
        line(&mut f, "/srv/a /srv/b none bind");
        mount(&mut f, "/dev/vda3 /srv/b ext4 rw");
        below(&mut f, "srv/b", 5);
        assert_eq!(open(&made(&f, &[])), ["ext_features"]);
        let mut f = deb();
        here(&mut f.fstab).retain(|l| l.fstype != "swap");
        let v = made(&f, &[]);
        assert!(notes(&v).contains(&"swap_unused"));
        assert_eq!(open(&v), ["ext_features"]);
    }

    #[test]
    fn the_esp_must_be_in_fstab() {
        let mut f = ubuefi();
        here(&mut f.fstab).remove(1);
        refused(&f, &[], "esp", "/boot/efi isn't in /etc/fstab");
    }

    #[test]
    fn a_swap_on_a_disk_left_out_is_covered_by_that() {
        let mut f = deb();
        let id = "11111111-2222-3333-4444-555555555555";
        row(&mut f, &format!("/dev/vdb1 swap swap 1000 {id}"));
        here(&mut f.mountlist)[3].size = RowSize::Kib(1000);
        line(&mut f, &format!("UUID={id} none swap sw"));
        here(&mut f.fdisk)[1] = disk(
            "/dev/vdb",
            12_884_901_888,
            TableKind::Dos,
            "11223344",
            &["1 2048 2097152 82"],
        );
        assert_eq!(open(&made(&f, &[])), ["disk_left_out", "ext_features"]);
    }

    #[test]
    fn an_empty_partition_is_mounted_by_nothing() {
        let mut f = ubuefi();
        vda(&mut f).parts.push(
            disk(
                "/dev/vda",
                0,
                TableKind::Gpt,
                "",
                &["3 33552384 34 Microsoft basic data"],
            )
            .parts
            .remove(0),
        );
        line(&mut f, "/dev/vda3 /mnt/win ntfs3 defaults");
        row(&mut f, "/dev/vda3 /mnt/win ntfs3 17");
        let v = made(&f, &[]);
        assert!(at(&v, "/storage/fstab/3/resolves_to").is_null());
        assert_eq!(
            open(&v),
            [
                "efi_entry",
                "empty_partition",
                "ext_features",
                "mount_missing"
            ]
        );
    }
}
