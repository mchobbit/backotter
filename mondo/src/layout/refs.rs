//! fstab, mounts, swaps, and every other name of a device: each must be found
//! in the layout.

use super::disks::{self, Disk, Part};
use super::facts::Facts;
use super::make::{NO_RECORD, Words, Work, guid};
use super::mountlist::MountRow;
use super::tables::{FstabLine, Mounted, share};
use super::{Level, Whence, btrfs, flow, fs, refuse, signs, twice, volumes};
use crate::entry::show;
use crate::json::{Obj, Value};
use crate::report::Refusal;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

/// `storage.fstab`, `.mounts` and `.swaps`.
#[derive(Debug, Clone, Default)]
pub(super) struct Refs {
    pub fstab: Vec<Value>,
    pub mounts: Vec<Value>,
    pub swaps: Vec<Value>,
}

/// Whether SPEC is one of udev's links that are named after the hardware, or
/// its place.
pub(super) fn hardware(spec: &str) -> bool {
    let links = ["/dev/disk/by-id/", "/dev/disk/by-path/"];
    // Those by a mapped device's name are there too: that is the volume's.
    links.iter().any(|l| spec.starts_with(l)) && !spec.starts_with(volumes::BY_NAME)
}

/// The value of SPEC if it has the tag TAG (`UUID`), or is udev's link for
/// it.
pub(super) fn tag(spec: &str, tag: &str) -> Option<String> {
    if let Some(link) = spec.strip_prefix("/dev/disk/by-") {
        let (by, name) = link.split_once('/')?;
        return (by == tag.to_ascii_lowercase()).then(|| unhex(name));
    }
    let value = spec.strip_prefix(tag)?.strip_prefix('=')?;
    let within = |quote: char| value.strip_prefix(quote)?.strip_suffix(quote);
    let value = within('"').or_else(|| within('\'')).unwrap_or(value);
    (!value.is_empty()).then(|| value.into())
}

/// The name that udev's link NAME stands for: what a link's name can't have is
/// written as `\x20` there.
pub(super) fn unhex(name: &str) -> String {
    let (mut out, mut rest) = (Vec::new(), name.as_bytes());
    while let Some((byte, after)) = unhex_first(rest) {
        out.push(byte);
        rest = after;
    }
    String::from_utf8(out).unwrap_or_else(|_| name.into())
}

/// The first byte that TEXT stands for, and the text after it.
fn unhex_first(text: &[u8]) -> Option<(u8, &[u8])> {
    let escaped = || {
        let (hex, after) = text.strip_prefix(b"\\x")?.split_first_chunk::<2>()?;
        let hex = std::str::from_utf8(hex).ok()?;
        Some((u8::from_str_radix(hex, 16).ok()?, after))
    };
    escaped().or_else(|| text.split_first().map(|(byte, after)| (*byte, after)))
}

/// Whether SPEC names a device of the layout.  KNOWN has what was asked before: a menu names
/// the same few in each of its entries, and each costs a search.
fn there(work: &Work<'_>, spec: &str, known: &mut BTreeMap<String, bool>) -> bool {
    // Not by `entry`, which needs a copy of SPEC for one that is known too.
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

/// The values of KEY in all the command lines, and where each is.
fn words(facts: &Facts, key: &str) -> Vec<(String, String)> {
    // autorewritten
    let mut all = Vec::new();
    for (what, line) in refuse::command_lines(facts) {
        let values = line.iter().filter(|(k, _)| k == key);
        let values = values.filter_map(|(_, value)| value.as_ref());
        // `$` is GRUB's or the shell's to fill in.
        let known = values.filter(|v| !v.is_empty() && !v.contains('$'));
        all.extend(known.map(|v| (what.clone(), v.clone())));
    }
    all
}

/// The value of the first `root=` with the tag NAME.
pub(super) fn root(facts: &Facts, name: &str) -> Option<String> {
    roots(facts).iter().find_map(|(_, spec)| tag(spec, name))
}

/// The UUIDs GRUB's own files look for, and which file each is in.
pub(super) fn grub_uuids(facts: &Facts) -> Vec<(String, String)> {
    // autorewritten
    let menus = facts.grub_cfg.iter();
    let menus = menus.map(|(path, grub)| (format!("/{}", refuse::slashless(path)), grub));
    let stubs = facts.esps.iter().flat_map(|e| &e.stubs);
    let stubs = stubs.map(|(dir, grub)| (format!("EFI/{dir}/grub.cfg"), grub));
    let mut all = Vec::new();
    for (file, grub) in menus.chain(stubs) {
        let uuids = grub.here().into_iter().flat_map(|g| &g.fs_uuids);
        all.extend(uuids.map(|u| (file.clone(), u.clone())));
    }
    all
}

/// Every file system's UUID that something names, and what.
pub(super) fn uuids(facts: &Facts) -> Vec<(String, String)> {
    // autorewritten
    let uuid = |(what, spec): (String, String)| Some((what, tag(&spec, "UUID")?));
    let lines = facts.fstab.here().into_iter().flatten();
    let lines = lines.map(|l| ("/etc/fstab".to_string(), l.spec.clone()));
    let kernel = ["root", "resume"].into_iter().flat_map(|k| words(facts, k));
    let resume = facts.resume.here().and_then(|r| r.get("RESUME"));
    let resume = resume.map(|r| ("RESUME= in initramfs-tools".to_string(), r.clone()));
    let named = lines.chain(kernel).filter_map(uuid);
    named
        .chain(grub_uuids(facts))
        .chain(resume.and_then(uuid))
        .collect()
}

/// What kind of name a line of fstab or the like has for its device.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum How {
    /// Something that is the same on any disk.
    Safe,
    /// The kernel's name of a disk or partition.
    Kernel,
    /// A name of the hardware, or of where it is plugged in.
    Hardware,
}

/// The device SPEC names, and how.  AT is the mount point it is for: only that
/// tells which device a name of the hardware meant, since no record has these.
fn resolve(work: &Work<'_>, spec: &str, at: Option<&str>) -> Option<(String, How)> {
    // autorewritten
    let content = |is: &dyn Fn(&fs::Content) -> bool| {
        let (name, _) = work.contents.iter().find(|(_, c)| is(c))?;
        Some((name.clone(), How::Safe))
    };
    let part = |is: &dyn Fn(&Disk, &Part) -> bool| {
        let disks = work.disks.iter();
        let mut all = disks.flat_map(|d| d.parts.iter().map(move |p| (d, p)));
        let (_, p) = all.find(|(d, p)| is(d, p))?;
        Some((p.name.clone(), How::Safe))
    };
    if let Some(uuid) = tag(spec, "UUID") {
        return content(&|c| match c.kind.as_str() {
            // A physical volume's is for LVM: nothing is mounted by it.
            "LVM2_member" => false,
            // Its number is written in either case.
            "vfat" => c.uuid.eq_ignore_ascii_case(&uuid),
            _ => c.uuid == uuid,
        });
    }
    if let Some(label) = tag(spec, "LABEL") {
        return content(&|c| c.label.as_ref() == Some(&label));
    }
    if let Some(uuid) = tag(spec, "PARTUUID") {
        let uuid = uuid.to_ascii_lowercase();
        return part(&|d, p| {
            if d.gpt {
                p.uuid.as_ref() == Some(&uuid)
            } else {
                // An MBR has none: the kernel makes it from the disk's signature.
                format!("{}-{:02x}", d.id, p.number) == uuid
            }
        });
    }
    if let Some(label) = tag(spec, "PARTLABEL") {
        return part(&|_, p| p.label.as_ref() == Some(&label));
    }
    if hardware(spec) {
        return Some((work.at(at?)?.into(), How::Hardware));
    }
    let name = work.device(spec)?;
    // The other ones are volumes, whose names go with them.
    let is_part = work.part(&name).is_some();
    Some((name, if is_part { How::Kernel } else { How::Safe }))
}

/// Whether SPEC names the device NAME, which has a file system.
pub(super) fn is_on(work: &Work<'_>, spec: &str, name: &str) -> bool {
    resolve(work, spec, None).is_some_and(|(n, _)| n == name)
}

/// Whether the line L of fstab names a disk's file system, not a network
/// share, a file or the kernel's own.
fn on_disk(l: &FstabLine) -> bool {
    // autorewritten
    const TAGS: [&str; 4] = ["UUID=", "LABEL=", "PARTUUID=", "PARTLABEL="];
    const NO_DISKS: [&str; 7] = ["sr", "cdrom", "dvd", "fd", "loop", "zram", "shm"];
    // `/dev/shm/x`; all others with one more `/` are volumes, whatever their
    // group's name begins with: `/dev/srv/home`.
    const NO_GROUPS: [&str; 2] = ["fd", "shm"];
    if TAGS.iter().any(|t| l.spec.starts_with(t)) {
        return true;
    }
    // A bind mount can be of any path.
    if option(l, "bind") || option(l, "rbind") {
        return false;
    }
    let Some(name) = l.spec.strip_prefix("/dev/") else {
        return false;
    };
    match name.split_once('/') {
        Some((dir, _)) => !NO_GROUPS.contains(&dir),
        None => !NO_DISKS.iter().any(|n| name.starts_with(n)),
    }
}

/// Whether L has the option NAME, one without a value.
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
/// `esp`: an EFI system partition isn't in fstab.
pub(super) fn plan(work: &mut Work<'_>) -> Result<Refs, Refusal> {
    // autorewritten
    // First, as all that follows looks devices up by these names too.
    partition_names(work)?;
    let mut open = Named::default();
    let fstab = fstab(work, &mut open)?;
    root_words(work, &fstab, &mut open)?;
    other_words(work);
    open.say(work);
    unmounted(work, &fstab);
    covered(work, &fstab);
    unused(work, &fstab);
    let mounts = mounts(work);
    let swaps = work.facts.swaps.here().into_iter().flatten();
    let swaps = swaps.map(|s| {
        let file = Obj::new().set("file", s.path.as_str());
        file.set("type", s.kind.as_str()).build()
    });
    Ok(Refs {
        fstab,
        mounts,
        swaps: swaps.collect(),
    })
}

/// A PARTUUID or PARTLABEL isn't in any record together with its partition:
/// the mount point says which one it is, and so the partition gets it back.
fn partition_names(work: &mut Work<'_>) -> Result<(), Refusal> {
    // autorewritten
    let facts = work.facts;
    for l in facts.fstab.here().into_iter().flatten() {
        if let Some(name) = device_meant(work, l) {
            name_partition(work, &name, "/etc/fstab", &l.spec)?;
        }
    }
    if let Some(root) = work.at("/").map(ToString::to_string) {
        for (what, spec) in roots(facts) {
            name_partition(work, &root, &what, &spec)?;
        }
    }
    Ok(())
}

/// The device that the line L of fstab must mean, whatever it calls it: the one at
/// its mount point, or the only swap that it can be.
fn device_meant(work: &Work<'_>, l: &FstabLine) -> Option<String> {
    // autorewritten
    if !is_swap(l) {
        return work.at(&l.file).map(Into::into);
    }
    let rows = work.facts.mountlist.here().into_iter().flatten();
    let mut swaps: Vec<&MountRow> = rows.filter(|r| r.mount == "swap").collect();
    if swaps.len() > 1 {
        // Mindi has the name's value where the UUID should be.
        let value = tag(&l.spec, "PARTUUID").or_else(|| tag(&l.spec, "PARTLABEL"))?;
        let own = |id: &String| id.eq_ignore_ascii_case(&value);
        swaps.retain(|r| r.id.as_ref().is_some_and(own));
    }
    let [row] = swaps[..] else {
        return None;
    };
    work.device(&row.device)
}

/// Gives the partition NAME the PARTUUID or PARTLABEL that WHAT has for it as SPEC.
/// Only GPT has these: an MBR's PARTUUID is made of what is known.
fn name_partition(work: &mut Work<'_>, name: &str, what: &str, spec: &str) -> Result<(), Refusal> {
    // autorewritten
    let place = work.part(name).filter(|(i, _)| work.disks[*i].gpt);
    let Some((i, j)) = place else {
        return Ok(());
    };
    let part = &work.disks[i].parts[j];
    let path = format!("/storage/disks/{i}/partitions/{j}");
    let refusal = |text: String| Err(Refusal::new("reference", format!("{what} names {text}")));
    let already = |is: &str| {
        let spec = show(spec.as_bytes());
        refusal(format!("{spec}, but {} is {is} already", part.name))
    };
    if let Some(uuid) = tag(spec, "PARTUUID").and_then(|u| guid(&u)) {
        if let Some(old) = &part.uuid {
            if *old == uuid {
                return Ok(());
            }
            return already(&format!("PARTUUID={old}"));
        }
        let mut parts = work.disks.iter().flat_map(|d| &d.parts);
        if let Some(p) = parts.find(|p| p.uuid.as_ref() == Some(&uuid)) {
            return refusal(format!("PARTUUID={uuid}, which {} has already", p.name));
        }
        work.marks.value(path + "/uuid", Whence::File, what);
        work.disks[i].parts[j].uuid = Some(uuid);
    } else if let Some(label) = tag(spec, "PARTLABEL") {
        // GPT has room for 36 characters of UTF-16.
        if label.encode_utf16().count() > 36 {
            return already("the only partition it could be, and the name is too long");
        }
        if let Some(old) = &part.label {
            if *old == label {
                return Ok(());
            }
            return already(&format!("PARTLABEL={}", show(old.as_bytes())));
        }
        work.marks.value(path + "/partlabel", Whence::File, what);
        work.disks[i].parts[j].label = Some(label);
    }
    Ok(())
}

/// Names that a new disk may not have, and what has them: one open point for all of
/// a kind.
#[derive(Debug, Default)]
struct Named {
    kernel: BTreeSet<String>,
    hardware: BTreeSet<String>,
}

impl Named {
    fn add(&mut self, how: How, text: String) {
        let all = match how {
            How::Safe => return,
            How::Kernel => &mut self.kernel,
            How::Hardware => &mut self.hardware,
        };
        all.insert(text);
    }

    fn say(self, work: &mut Work<'_>) {
        // autorewritten
        for (code, all, by) in [
            ("device_name", self.kernel, "the kernel's name"),
            ("hardware_name", self.hardware, "a name of the hardware"),
        ] {
            if all.is_empty() {
                continue;
            }
            let words = Words {
                what: Vec::from_iter(all).join("; "),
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

/// Mindi's own reason for leaving SPEC out of the mountlist, for the end of a
/// sentence.
fn reason(facts: &Facts, spec: &str) -> String {
    let Some((device, why)) = facts.excluded.iter().find(|(d, _)| d == spec) else {
        return String::new();
    };
    let (device, why) = (show(device.as_bytes()), show(why.as_bytes()));
    format!(".  Mondo left {device} out: {why}")
}

/// That the files below the mount point of L are none of what L names, whose
/// device nothing in the backup has: the boot goes on without it, and it wasn't
/// mounted.  Else why not, for the refusal.
///
/// It takes the log's list of mounts to say so.  Without that the files can be
/// those of a disk that Mindi leaves out of the mountlist, and it does that with an
/// encrypted one that was opened by a name without a digit.  `df` alone won't do:
/// it doesn't have what is mounted when somebody looks (`x-systemd.automount`).
fn idle(facts: &Facts, l: &FstabLine) -> Result<(), String> {
    // autorewritten
    if !optional(l) || refuse::system_dir(&l.file) {
        return Err(String::new());
    }
    // One without `/` can't be the whole list.
    let whole = |all: &&Vec<Mounted>| all.iter().any(|m| m.target == "/");
    let Some(mounts) = facts.mounts.here().filter(whole) else {
        let text = ".  The backup has files from there, and without the log's list of mounts it \
                    can't be told what they were on";
        return Err(text.into());
    };
    let rows = facts.mountlist.here().into_iter().flatten();
    let rows = rows.map(|r| (&r.device, &r.mount));
    let mounts = mounts.iter().map(|m| (&m.source, &m.target));
    let df = facts.df.here().into_iter().flatten();
    let df = df.map(|d| (&d.device, &d.target));
    match rows.chain(mounts).chain(df).find(|(_, at)| **at == l.file) {
        None => Ok(()),
        Some((device, _)) => Err(format!(", though {} was there", show(device.as_bytes()))),
    }
}

/// Whether the line L of `/etc/fstab` mounts, or turns on, what R names.
fn is_of(l: &FstabLine, r: &MountRow) -> bool {
    if !is_swap(l) {
        return r.mount == l.file;
    }
    // All swaps have the same mount point, so it takes a name.
    let id = || tag(&l.spec, "UUID").or_else(|| tag(&l.spec, "LABEL"));
    r.mount == "swap" && (r.device == l.spec || id().is_some_and(|id| r.id == Some(id)))
}

/// An open point for a disk or a volume group that isn't made: WHAT, and WHY.
/// ROWS are what was on it.  SET is the answer that makes it.
pub(super) fn not_made(
    work: &mut Work<'_>,
    what: String,
    why: &str,
    rows: &[&MountRow],
    set: Option<String>,
) {
    // autorewritten
    let lines = work.facts.fstab.here().into_iter().flatten();
    let waits = lines.filter(|l| !optional(l) && rows.iter().any(|r| is_of(l, r)));
    let (its, level) = match waits.count() {
        0 => ("", None),
        1 => ("its line", Some(Level::Start)),
        _ => ("each of its lines", Some(Level::Start)),
    };
    let mut risk = String::new();
    if level.is_some() {
        risk = format!(
            "the restored system waits for it at boot, and may stop there: put nofail into {its} \
             in /etc/fstab before the first start.  "
        );
    }
    risk.push_str("What was on it isn't in this backup");
    if let Some(set) = &set {
        let _ = write!(risk, ".  With {set} it is made, empty");
    }
    let words = Words {
        what,
        why: why.into(),
        risk,
        level,
        change: set.into_iter().collect(),
    };
    let from = (Whence::Record, "mountlist.txt");
    work.marks
        .left_out("disk_left_out", Vec::new(), from, words);
}

/// The disk or the volume group that what L names is on, if that isn't made.
fn left_out(work: &Work<'_>, l: &FstabLine) -> Option<String> {
    // autorewritten
    let rows = work.facts.mountlist.here().into_iter().flatten();
    let mut rows = rows.filter(|r| is_of(l, r) && work.device(&r.device).is_none());
    rows.find_map(|r| {
        let on = if let Some((group, _)) = volumes::lv_of(&r.device) {
            group
        } else {
            let name = r.device.trim_start_matches("/dev/");
            disks::split(name)?.0.to_string()
        };
        work.marks.away.contains_key(&on).then_some(on)
    })
}

/// The lines of `/etc/fstab` as the layout has them, each with its device.
fn fstab(work: &mut Work<'_>, open: &mut Named) -> Result<Vec<Value>, Refusal> {
    // autorewritten
    let facts = work.facts;
    let lines: &[FstabLine] = facts.fstab.here().map_or(&[], |l| l);
    let mut found: Vec<Option<String>> = Vec::new();
    for l in lines {
        found.push(line_device(work, l, open)?);
    }
    if work.uefi {
        esp(work, lines, &found)?;
    }
    let all = || lines.iter().zip(&found);
    if !all().any(|(l, device)| l.file == "/" && device.is_some()) {
        let text = "/etc/fstab has no line for / that names a device of the backup";
        return Err(Refusal::new("reference", text));
    }
    let keep = once(work, lines, &found)?;
    let used = all().zip(keep).filter(|(_, keep)| *keep);
    let kept: Vec<_> = used.map(|(line, _)| line).collect();
    // Which place a line has in the layout is known only now, so what is to be said of some
    // had to wait.  `None` for one that isn't kept: what it names is missing all the same.
    let place = |l: &FstabLine| kept.iter().position(|(k, _)| k.line == l.line);

    for (l, _) in all().filter(|(l, device)| device.is_none() && on_disk(l)) {
        if let Some(on) = left_out(work, l) {
            if let Some(k) = place(l) {
                let path = format!("/storage/fstab/{k}/resolves_to");
                work.marks.lacks(&on, path);
            }
        } else {
            gone(work, l, &reason(facts, &l.spec), place(l));
        }
    }
    for (l, device) in all() {
        if let (Some(name), Some(option)) = (device, signs::aside(&l.options)) {
            alone(work, l, option, name, place(l));
        }
    }
    copies(work, lines);
    let mut out = Vec::new();
    for (k, (l, device)) in kept.iter().enumerate() {
        out.push(line_value(work, l, k, device.as_deref()));
    }
    Ok(out)
}

/// The device of the layout that the line L mounts or turns on.  `None` for one that names no
/// disk, and for one that the system can do without.  It is refused if the system needs it,
/// or if files would end up in the wrong place.
fn line_device(
    work: &mut Work<'_>,
    l: &FstabLine,
    open: &mut Named,
) -> Result<Option<String>, Refusal> {
    // autorewritten
    if !on_disk(l) {
        return Ok(None);
    }
    let facts = work.facts;
    let (spec, file) = (show(l.spec.as_bytes()), show(l.file.as_bytes()));
    let at = l.file.starts_with('/').then_some(l.file.as_str());
    // One that is made empty can't be mounted.
    let made = |(name, _): &(String, How)| work.contents.contains_key(name);
    let Some((name, how)) = resolve(work, &l.spec, at).filter(made) else {
        // A disk that isn't made has an open point of its own.
        if refuse::needed(facts, &l.file) && left_out(work, l).is_none() {
            idle(facts, l).map_err(|but| {
                let (line, why) = (l.line, reason(facts, &l.spec));
                let text = format!(
                    "/etc/fstab, line {line}, names {spec} for {file}, which nothing in the \
                     backup has{but}{why}"
                );
                Refusal::new("reference", text)
            })?;
        }
        return Ok(None);
    };
    let text = format!("/etc/fstab has {spec} for {file}");
    if optional(l) && how != How::Safe {
        let text = format!("{text}, a name that the new disk may not have");
        work.marks.note("device_name", text);
    } else {
        open.add(how, text);
    }
    agrees(work, l, &name)?;
    Ok(Some(name))
}

/// The line L as the layout has it at the place K, for DEVICE.
fn line_value(work: &mut Work<'_>, l: &FstabLine, k: usize, device: Option<&str>) -> Value {
    // autorewritten
    let mut options = None;
    if let Some(name) = device {
        let path = format!("/storage/fstab/{k}/resolves_to");
        work.marks.value(path, Whence::File, "/etc/fstab");
        if work.contents[name].kind == btrfs::KIND {
            options = one_subvolume(work, l);
        }
    }
    Obj::new()
        .set("spec", l.spec.as_str())
        .set("file", l.file.as_str())
        .set("type", l.fstype.as_str())
        .set("options", options.as_ref().unwrap_or(&l.options))
        .set("freq", u64::from(l.freq))
        .set("passno", u64::from(l.passno))
        .set("resolves_to", device)
        .build()
}

/// The options of L, a line for a btrfs, where `load` would read them in another way than
/// the kernel: with the one subvolume that counts.
fn one_subvolume(work: &mut Work<'_>, l: &FstabLine) -> Option<String> {
    // autoreviewed: original kept
    let options = btrfs::for_load(&l.options)?;
    if btrfs::names_two(&l.options) {
        let text = format!(
            "/etc/fstab names more than one subvolume for {} (`{}`): the kernel takes the last \
             one, and so does the restore",
            show(l.file.as_bytes()),
            show(l.options.as_bytes())
        );
        work.marks.note("fstab_twice", text);
    }
    Some(options)
}

/// The lines of /etc/fstab against Mondo's own copy of it, which it took a
/// little earlier: where they differ one of them is damaged, or was changed
/// meanwhile.
fn copies(work: &mut Work<'_>, lines: &[FstabLine]) {
    // autorewritten
    let facts = work.facts;
    let Some(copy) = facts.fstab_copy.here() else {
        return;
    };
    // With the device, so that two names of one can be told from two devices.
    let text = |l: &FstabLine| {
        let device = resolve(work, &l.spec, None);
        let device = device.map_or_else(String::new, |(n, _)| format!(" ({})", work.called(&n)));
        let words = [&l.spec, &l.file, &l.fstype, &l.options].map(|w| show(w.as_bytes()));
        format!("`{} {} {}`{device}", words.join(" "), l.freq, l.passno)
    };
    let own: Vec<String> = lines.iter().map(text).collect();
    let other: Vec<String> = copy.iter().map(text).collect();
    if own == other {
        return;
    }
    let differ = match (&*lines_only_in(&own, &other), &*lines_only_in(&other, &own)) {
        ("", "") => "the lines are in another order".into(),
        (own, "") => format!("only the backup has {own}"),
        ("", other) => format!("only the copy has {other}"),
        (own, other) => format!("only the backup has {own}; only the copy has {other}"),
    };
    let words = Words {
        what: format!(
            "/etc/fstab isn't as Mondo's own copy of it: {differ}.  The one in the backup is used"
        ),
        why: "one of the two is damaged, or it was changed during the backup".into(),
        risk: "the restored system may not mount what it needs, and not start.  Look at \
               /etc/fstab after the restore, before the first start"
            .into(),
        ..Words::default()
    };
    let from = (Whence::File, "/etc/fstab");
    let paths = vec!["/storage/fstab".into()];
    work.marks.guess("fstab_differs", paths, from, words);
}

/// Those of LINES that OTHER doesn't have, as a list.  One that is there twice, and in OTHER
/// once, is in the list once.
fn lines_only_in(lines: &[String], other: &[String]) -> String {
    // autorewritten
    let mut left: BTreeMap<&str, usize> = BTreeMap::new();
    for l in other {
        *left.entry(l).or_default() += 1;
    }
    let mut out: Vec<&str> = Vec::new();
    for l in lines {
        match left.get_mut(l.as_str()) {
            Some(n) if *n > 0 => *n -= 1,
            _ => out.push(l),
        }
    }
    if out.len() > LOST_MAX {
        out.truncate(LOST_MAX);
        out.push("and more");
    }
    out.join(", ")
}

/// The device NAME, which L names, against its type and the mountlist's row
/// for the same mount point.
fn agrees(work: &Work<'_>, l: &FstabLine, name: &str) -> Result<(), Refusal> {
    // autorewritten
    let Some(c) = work.contents.get(name) else {
        return Ok(());
    };
    let file = show(l.file.as_bytes());
    if !refuse::type_agrees(&l.fstype, &c.kind) {
        return Err(fs::disagree(
            &format!("the file system at {file}"),
            (&c.kind, "mountlist.txt"),
            (&l.fstype, "/etc/fstab"),
            None,
        ));
    }
    if c.is_at(&l.file) {
        return Ok(());
    }
    // `fs` has put right what Mindi got wrong, so this is no slip of Mindi's.
    let Some(other) = work.at(&l.file) else {
        return Ok(());
    };
    Err(fs::disagree(
        &format!("the device of {file}"),
        (&work.called(other), "mountlist.txt"),
        (&work.called(name), "/etc/fstab"),
        None,
    ))
}

/// A line that nothing in the backup answers, for something the system can
/// start without.  WHY is Mindi's reason, PLACE where the layout has it.
fn gone(work: &mut Work<'_>, l: &FstabLine, why: &str, place: Option<usize>) {
    // autorewritten
    let (spec, file) = (show(l.spec.as_bytes()), show(l.file.as_bytes()));
    let names = format!("/etc/fstab names {spec} for {file}");
    if optional(l) && refuse::files_at(work.facts, &l.file) == 0 {
        // As on many a sound machine: a line for a USB disk.
        let text = format!("{names}, which isn't in the backup{why}");
        work.marks.note("mount_missing", text);
        return;
    }
    let path = place.map(|k| format!("/storage/fstab/{k}/resolves_to"));
    let mut paths = Vec::from_iter(path);
    let words = if optional(l) {
        // Nothing was mounted there by the log, or it would have been refused.
        Words {
            what: format!(
                "{names}, which no record has: it isn't made, and the line stays and does \
                 nothing until such a disk is there"
            ),
            why: format!(
                "by Mondo's log nothing was mounted there, but the backup has files from \
                 there{why}"
            ),
            risk: "what is on that disk isn't in this backup.  The files that the backup has \
                   from there go into the file system above, where the log says they were"
                .into(),
            level: Some(Level::Loss),
            ..Words::default()
        }
    } else {
        let mut but = String::new();
        if is_swap(l) {
            // Perhaps it is one of these that the line means.
            for (name, uuid) in unnamed_swaps(work) {
                paths.push(format!("{}/content/uuid", work.path(name)));
                let _ = write!(but, ".  The swap on {} has {uuid}", work.called(name));
            }
        }
        Words {
            what: format!("{names}, which the new system won't have{but}"),
            why: format!("the backup doesn't have it{why}"),
            risk: "the restored system waits for it at boot, and may stop there".into(),
            ..Words::default()
        }
    };
    let from = (Whence::File, "/etc/fstab");
    work.marks.left_out("mount_missing", paths, from, words);
}

/// The swaps that neither /etc/fstab nor Mondo's copy of it names, each with its UUID.
fn unnamed_swaps<'a>(work: &'a Work<'_>) -> Vec<(&'a str, &'a str)> {
    let both = [&work.facts.fstab, &work.facts.fstab_copy];
    let lines = both.into_iter().filter_map(|f| f.here()).flatten();
    let named = lines.filter_map(|l| resolve(work, &l.spec, None));
    let named: BTreeSet<String> = named.map(|(name, _)| name).collect();
    let swaps = work.contents.iter().filter(|(_, c)| c.kind == "swap");
    let swaps = swaps.filter(|(name, _)| !named.contains(*name));
    swaps.map(|(name, c)| (&**name, &*c.uuid)).collect()
}

/// NAME, which the line L mounts with its log or its data on another device by
/// OPTION, is made without that: it is empty, or it would have been refused.
/// PLACE is where the layout has the line.
fn alone(work: &mut Work<'_>, l: &FstabLine, option: &str, name: &str, place: Option<usize>) {
    // autorewritten
    let what = format!(
        "{} is made with its log and its data on {} alone, but /etc/fstab has it with {}",
        show(l.file.as_bytes()),
        work.called(name),
        show(option.as_bytes())
    );
    let way = "take that option out of /etc/fstab before the first start";
    if optional(l) {
        let text = format!("{what}, and so it doesn't mount: {way}");
        work.marks.note("mount_missing", text);
        return;
    }
    let words = Words {
        what,
        why: "`bko-mondo layout` can't make a file system on two devices yet".into(),
        risk: format!("the restored system can't mount it at boot, and may stop there: {way}"),
        ..Words::default()
    };
    let path = place.map(|k| format!("/storage/fstab/{k}/options"));
    let from = (Whence::File, "/etc/fstab");
    work.marks
        .left_out("mount_missing", Vec::from_iter(path), from, words);
}

/// Every EFI system partition with a loader must be one fstab mounts: its
/// files would go into the file system above it else.
fn esp(work: &Work<'_>, lines: &[FstabLine], found: &[Option<String>]) -> Result<(), Refusal> {
    // autorewritten
    let mounted = |at: &str| {
        let mut all = lines.iter().zip(found);
        all.any(|(l, device)| l.file == at && device.is_some())
    };
    let Some(e) = work.facts.esps.iter().find(|e| !mounted(&e.mount)) else {
        return Ok(());
    };
    let text = format!(
        "the EFI system partition {} isn't in /etc/fstab; its files are in the backup, but its \
         UUID isn't recorded",
        show(e.mount.as_bytes())
    );
    Err(Refusal::new("esp", text))
}

/// Which lines to keep, so that nothing is mounted twice at one place.  Of two
/// for one device the first; of two devices the one that `mount` had there.
fn once(
    work: &mut Work<'_>,
    lines: &[FstabLine],
    found: &[Option<String>],
) -> Result<Vec<bool>, Refusal> {
    // autorewritten
    let facts = work.facts;
    let mut keep = vec![true; lines.len()];
    // The line that is kept so far, by its mount point.
    let mut kept: BTreeMap<&str, usize> = BTreeMap::new();
    for (i, l) in lines.iter().enumerate() {
        if !l.file.starts_with('/') {
            continue;
        }
        let Some(&j) = kept.get(l.file.as_str()) else {
            kept.insert(&l.file, i);
            continue;
        };
        let file = show(l.file.as_bytes());
        let mut drop = i;
        if found[i] != found[j] {
            let mut mounts = facts.mounts.here().into_iter().flatten();
            let there = mounts.find(|m| m.target == l.file);
            let there = there.and_then(|m| work.device(&m.source));
            if there.is_some() && there == found[i] {
                drop = j;
                kept.insert(&l.file, i);
            } else if there.is_none() || there != found[j] {
                let spec = |k: usize| show(lines[k].spec.as_bytes());
                let line = |k: usize| format!("line {} of /etc/fstab", lines[k].line);
                return Err(fs::disagree(
                    &format!("the device of {file}"),
                    (&spec(j), &line(j)),
                    (&spec(i), &line(i)),
                    None,
                ));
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
    // autorewritten
    let facts = work.facts;
    let mut lines = fstab.iter().filter(|l| l.get_str("file") == Some("/"));
    let own = lines.find_map(|l| l.get_str("resolves_to"));
    let own = own.unwrap_or_default();
    let all = roots(facts);
    let mut seen = BTreeSet::new();
    for (what, spec) in &all {
        // The same in every entry of a menu.
        if !seen.insert(spec) {
            continue;
        }
        let shown = show(spec.as_bytes());
        let Some((name, how)) = resolve(work, spec, Some("/")) else {
            let why = reason(facts, spec);
            let text = format!("root={shown} in {what} names what nothing in the backup has{why}");
            return Err(Refusal::new("reference", text));
        };
        if name != own {
            return Err(fs::disagree(
                "the device of /",
                (&work.called(own), "/etc/fstab"),
                (&work.called(&name), what),
                None,
            ));
        }
        open.add(how, format!("the kernel command line has root={shown}"));
    }
    dracut_words(work, own)
}

/// dracut turns on the volumes that a command line names, or all where it names none: one
/// that names some must have that of `/`, OWN, or its group.
fn dracut_words(work: &Work<'_>, own: &str) -> Result<(), Refusal> {
    // autorewritten
    let Some(lv) = work.volumes.lvs.iter().find(|l| l.name == own) else {
        return Ok(());
    };
    let root = format!("{}/{}", lv.vg, lv.volume);
    let ours = [("rd.lvm.lv", root.as_str()), ("rd.lvm.vg", lv.vg.as_str())];
    for (what, line) in refuse::command_lines(work.facts) {
        let words = line.iter().filter_map(|(k, v)| Some((&**k, v.as_deref()?)));
        let named: Vec<_> = words
            .filter(|(k, _)| ["rd.lvm.lv", "rd.lvm.vg"].contains(k))
            .collect();
        if !named.is_empty() && !named.iter().any(|w| ours.contains(w)) {
            let text =
                format!("{what} has rd.lvm.lv= or rd.lvm.vg=, but none for {root}, which is /");
            return Err(Refusal::new("reference", text));
        }
    }
    Ok(())
}

/// Names in one note, and lines of fstab in one point: more than these nobody reads.
const LOST_MAX: usize = 100;

/// What the system starts without: notes.
fn other_words(work: &mut Work<'_>) {
    // autorewritten
    let lost = lost_names(work);
    if !lost.is_empty() {
        let more = if lost.len() > LOST_MAX {
            ", and more"
        } else {
            ""
        };
        let list: Vec<String> = lost.into_iter().take(LOST_MAX).collect();
        let list = list.join(", ");
        let text = format!("named, but nothing in the backup has it: {list}{more}");
        work.marks.note("not_found", text);
    }
    let mut devices = work.facts.lvm_devices.here().into_iter().flatten();
    if devices.any(|d| d.kind == "devname") && !work.volumes.groups.is_empty() {
        work.marks.note(
            "lvm_devices",
            "/etc/lvm/devices/system.devices names a physical volume by its device; on a disk \
             of another name LVM looks for it by its id",
        );
    }
}

/// What the command lines, GRUB's files and initramfs-tools name besides `/`, and nothing in
/// the backup has: each name and where it is.  With more than `LOST_MAX` it looks no further.
fn lost_names(work: &Work<'_>) -> BTreeSet<String> {
    // autorewritten
    let facts = work.facts;
    let known = volumes::known(facts);
    let volumes: BTreeSet<_> = known.iter().map(|(vg, lv)| format!("{vg}/{lv}")).collect();
    let groups: BTreeSet<_> = known.into_iter().map(|(vg, _)| vg).collect();
    let mut lost = BTreeSet::new();
    for (key, known) in [("rd.lvm.lv", volumes), ("rd.lvm.vg", groups)] {
        let mut all = words(facts, key);
        all.retain(|(_, v)| !known.contains(v));
        let all = all.into_iter();
        lost.extend(all.map(|(what, v)| format!("{key}={} in {what}", show(v.as_bytes()))));
    }

    let mut resume = words(facts, "resume");
    let conf = facts.resume.here().and_then(|r| r.get("RESUME"));
    let conf = conf.filter(|r| !["", "none", "auto"].contains(&r.as_str()));
    resume.extend(conf.map(|r| ("/etc/initramfs-tools/conf.d/resume".into(), r.clone())));
    // Another path is that of a swap file, and names no device.
    resume.retain(|(_, v)| !v.starts_with('/') || v.starts_with("/dev/"));
    let mut seen = BTreeMap::new();
    // Whether there is room for more.  The text is made only for one that is lost: nearly all
    // are known.
    let mut look = |spec: &str, text: &dyn Fn() -> String| {
        // Enough for the note: a damaged menu can have thousands, and each costs a search.
        let room = lost.len() <= LOST_MAX;
        if room && !there(work, spec, &mut seen) {
            lost.insert(text());
        }
        room
    };
    for (what, v) in &resume {
        let text = || format!("resume={} in {what}", show(v.as_bytes()));
        if !look(v, &text) {
            break;
        }
    }
    for (what, u) in &grub_uuids(facts) {
        let text = || format!("the UUID {} in {what}", show(u.as_bytes()));
        if !look(&format!("UUID={u}"), &text) {
            break;
        }
    }
    lost
}

/// From so many names on, what the backup has of a second place can fill the
/// file system it goes into.  A snap binds a few dictionaries.
const MANY: u64 = 1000;

/// What was mounted, and where.
type Pair<'a> = (&'a str, &'a str);

/// What was mounted and `load` doesn't mount, where the backup has files from there.
#[derive(Default)]
struct Unmounted<'a> {
    /// Disks and volumes that fstab doesn't have.
    by_hand: BTreeSet<Pair<'a>>,
    /// What has another place in the layout, or is bound by fstab.
    again: BTreeSet<Pair<'a>>,
    shares: BTreeSet<Pair<'a>>,
}

impl<'a> Unmounted<'a> {
    /// All that no line of FSTAB, the layout's, brings back.
    fn of(work: &Work<'a>, fstab: &[Value]) -> Self {
        // autorewritten
        let facts = work.facts;
        let has_files = |at: &str| at.starts_with('/') && refuse::files_at(facts, at) > 0;
        let settled = settled_places(work, fstab);
        let rows = facts.mountlist.here().into_iter().flatten();
        let rows = rows.map(|r| (&*r.device, &*r.mount, &*r.format));
        let mounts = || facts.mounts.here().into_iter().flatten();
        let logged = mounts().map(|m| (&*m.source, &*m.target, &*m.fstype));
        let df = facts.df.here().into_iter().flatten();
        let logged = logged.chain(df.map(|d| (&*d.device, &*d.target, &*d.kind)));
        let seen: BTreeSet<Pair<'_>> = logged.clone().map(|(d, at, _)| (d, at)).collect();

        let mut out = Self::default();
        for (d, at, kind) in rows.chain(logged) {
            if settled.contains(at) || !has_files(at) {
                continue;
            }
            let to = if share(d, kind) {
                &mut out.shares
            } else if !disk_or_volume(d) || btrfs_tells(work, d, at) {
                continue;
            } else if has_other_place(work, &seen, d, at) {
                &mut out.again
            } else {
                &mut out.by_hand
            };
            to.insert((d, at));
        }

        let pair = |l: &'a FstabLine| (&*l.spec, &*l.file);
        // `df` has no bind mounts: only the other list says that one wasn't
        // there.
        let known = facts.mounts.here().is_some();
        let there = |at: &str| !known || mounts().any(|m| m.target == at);
        let bound = bind_lines(facts).filter(|l| has_files(&l.file) && there(&l.file));
        out.again.extend(bound.map(pair));
        // With neither list only fstab can say that there was a share.
        if !known && facts.df.here().is_none() {
            let lines = facts.fstab.here().into_iter().flatten();
            let shares = lines.filter(|l| share(&l.spec, &l.fstype) && has_files(&l.file));
            out.shares.extend(shares.map(pair));
        }
        out
    }
}

/// The lines of fstab that bind a directory to a second place.
fn bind_lines(facts: &Facts) -> impl Iterator<Item = &FstabLine> {
    let lines = facts.fstab.here().into_iter().flatten();
    lines.filter(|l| option(l, "bind") || option(l, "rbind"))
}

/// The places that need no word here: those that a line of FSTAB, the layout's, or `btrfs`
/// brings back, and those of fstab's bind mounts, which have words of their own.
fn settled_places<'b>(work: &'b Work<'_>, fstab: &'b [Value]) -> BTreeSet<&'b str> {
    let lines = fstab.iter().filter(|l| l.get_str("resolves_to").is_some());
    let mut all: BTreeSet<&str> = lines.filter_map(|l| l.get_str("file")).collect();
    all.extend(bind_lines(work.facts).map(|l| l.file.as_str()));
    for t in &work.trees {
        all.extend(t.by_hand.iter().chain(t.through.keys()).map(String::as_str));
    }
    all
}

/// Whether DEVICE is a disk's or a volume's, and not made of a file or a program.
fn disk_or_volume(device: &str) -> bool {
    const NOT: [&str; 3] = ["loop", "sr", "fuse"];
    // With one more `/` it is a volume: `/dev/srv/home`.
    let name = device.strip_prefix("/dev/");
    name.is_some_and(|n| n.contains('/') || !NOT.iter().any(|x| n.starts_with(x)))
}

/// Whether `btrfs` has what there is to say of D at AT: one that was hidden has no
/// files, and one that has all that there is of a subvolume is told of with that.
fn btrfs_tells(work: &Work<'_>, d: &str, at: &str) -> bool {
    let name = work.device(d);
    let tree = work.trees.iter().find(|t| Some(&t.device) == name.as_ref());
    tree.is_some_and(|t| {
        let hidden = t.hidden.iter().any(|(h, _)| h == at) && !t.shown.contains_key(at);
        hidden || t.only.contains(btrfs::trim(at))
    })
}

/// Whether D, mounted at AT, was at the place it has in the layout too, by SEEN, the
/// log's: `mount --bind`, as snaps do it.
fn has_other_place(work: &Work<'_>, seen: &BTreeSet<Pair<'_>>, d: &str, at: &str) -> bool {
    // autorewritten
    let Some(name) = work.device(d) else {
        return false;
    };
    // Another place of a btrfs can have other files.
    if let Some(t) = work.trees.iter().find(|t| t.device == name) {
        return t.twice.contains_key(btrfs::trim(at));
    }
    let own = work.contents.get(&name).and_then(|c| c.mount.as_deref());
    own.is_some_and(|m| m != at && seen.contains(&(d, m)))
}

/// An open point for files that go into another file system than they were in: WHAT and WHY,
/// and as RISK where they go.
fn not_mounted(work: &mut Work<'_>, from: (Whence, &str), what: String, why: &str, risk: &str) {
    let words = Words {
        what,
        why: why.into(),
        risk: format!("{risk}; if they don't fit there, the restore stops halfway"),
        ..Words::default()
    };
    work.marks.left_out("not_mounted", Vec::new(), from, words);
}

/// The files of what was mounted and `load` doesn't mount go into the file
/// system above, where there may be no room for them.
fn unmounted(work: &mut Work<'_>, fstab: &[Value]) {
    // autorewritten
    let facts = work.facts;
    let Unmounted {
        by_hand,
        again,
        shares,
    } = Unmounted::of(work, fstab);
    let is_much = |at: &str| {
        let big = facts.names.bigs.contains_key(refuse::slashless(at));
        big || refuse::files_at(facts, at) >= MANY
    };
    let (much, mut few): (BTreeSet<_>, BTreeSet<_>) =
        again.into_iter().partition(|(_, at)| is_much(at));
    for s in twice::of_facts(facts) {
        few.retain(|(_, at)| *at != s.at);
        let text = format!("{}: {}", show(s.at.as_bytes()), s.text());
        work.marks.note("esp_twice", text);
    }
    let list = |all: BTreeSet<Pair<'_>>| {
        let all = all.into_iter();
        let all = all.map(|(d, at)| format!("{} at {}", show(d.as_bytes()), show(at.as_bytes())));
        all.collect::<Vec<_>>().join(", ")
    };
    if !few.is_empty() {
        let text = format!(
            "mounted in a second place too: {}.  What the backup has from there becomes files of \
             their own",
            list(few)
        );
        work.marks.note("mounted_twice", text);
    }
    let from = (Whence::Record, "mountlist.txt and Mondo's log");
    for (all, what, why, risk) in [
        (
            by_hand,
            "mounted, but not by /etc/fstab",
            "/etc/fstab has no line for it, but the backup has files of it",
            "its files go into the file system above it",
        ),
        (
            much,
            "mounted in a second place too",
            "`load` doesn't mount it there, but the backup has many or big files from there",
            "those files go into the file system above it once more",
        ),
        (
            shares,
            "a share that was mounted",
            "`load` doesn't mount it, but the backup has files of it",
            "its files go into the file system above it, and are hidden there when it is mounted \
             again",
        ),
    ] {
        if !all.is_empty() {
            let what = format!("{what}: {}", list(all));
            not_mounted(work, from, what, why, risk);
        }
    }
    if facts.mounts.here().is_none() && facts.df.here().is_none() {
        unlogged(work);
    }
}

/// With neither list of the log's nobody can say what else was mounted.
fn unlogged(work: &mut Work<'_>) {
    // autorewritten
    let facts = work.facts;
    let disks = if facts.fdisk.here().is_some() || facts.partitions.here().is_some() {
        ""
    } else {
        "whether the machine had more disks, and "
    };
    not_mounted(
        work,
        (Whence::Record, NO_RECORD),
        format!(
            "not known: {disks}whether something was mounted that /etc/fstab doesn't have, by \
             hand, from a ZFS pool or from an encrypted disk"
        ),
        "Mondo's log, which has it, is missing or can't be used",
        "its files go into the file system above it, and aren't encrypted there",
    );
}

/// Where a line of FSTAB, the layout's, has a file system and the files that the backup has
/// from there were in something else, mounted on top of it or above.  They go into that file
/// system, and its own aren't in the backup.
fn covered(work: &mut Work<'_>, fstab: &[Value]) {
    // autorewritten
    for l in fstab {
        let (Some(at), Some(name)) = (l.get_str("file"), l.get_str("resolves_to")) else {
            continue;
        };
        if let Some((what, risk)) = cover(work, name, at) {
            let from = (Whence::Log, "Mondo's log");
            let why = "Mondo saves what is on top, and `load` mounts what /etc/fstab says";
            not_mounted(work, from, what, why, &risk);
        }
    }
}

/// What the files from AT were in instead of the file system on NAME, and the risk of that.
/// `None` too where another point tells of it.
fn cover(work: &Work<'_>, name: &str, at: &str) -> Option<(String, String)> {
    // autorewritten
    let kind = &work.contents.get(name)?.kind;
    // `btrfs` has said it of its own.
    if kind.is_empty() || kind == btrfs::KIND || !at.starts_with('/') {
        return None;
    }
    if refuse::files_at(work.facts, at) == 0 || is_left(work, at) || contradicted(work, at) {
        return None;
    }
    let top = flow::on_top(work, name, at)?;
    let own = format!("the {kind} on {}", work.called(name));
    let shown = show(at.as_bytes());
    let has = if top.over {
        format!("on top of {own} that /etc/fstab has at {shown}")
    } else {
        format!("and /etc/fstab has {own} at {shown}")
    };
    let what = format!(
        "{shown} was {}, {has}: the files that the backup has from there go into that {kind}",
        top.shown(at)
    );
    let also = flow::also_seen(work, name, at).into_iter();
    let also: Vec<String> = also.map(|a| show(a.as_bytes())).collect();
    let lost = if also.is_empty() {
        format!("what was in {own} itself isn't in this backup: it must come from another one")
    } else {
        let also = also.join(" and ");
        format!("of {own} itself this backup has only what was to be seen at {also}")
    };
    Some((
        what,
        format!("{lost}.  The files from {shown} go into it instead"),
    ))
}

/// Whether `load` leaves out what fstab has at AT, so that nothing goes into it.
fn is_left(work: &Work<'_>, at: &str) -> bool {
    let mut lines = work.facts.fstab.here().into_iter().flatten();
    btrfs::some_by_hand(work) && lines.any(|l| l.file == at && btrfs::idle(work, l))
}

/// Whether `mounts` tells of two records that contradict each other about AT.
fn contradicted(work: &Work<'_>, at: &str) -> bool {
    let mut own = work.facts.mounts.here().into_iter().flatten();
    own.any(|m| m.target == at && work.device(&m.source).is_some()) && elsewhere(work, at).is_some()
}

/// The swaps that no line of FSTAB, the layout's, turns on.
fn unused(work: &mut Work<'_>, fstab: &[Value]) {
    // autorewritten
    let used = fstab.iter().filter_map(|l| l.get_str("resolves_to"));
    let used: BTreeSet<&str> = used.collect();
    let swaps = work.contents.iter().filter(|(_, c)| c.kind == "swap");
    let names = swaps.map(|(name, _)| name.as_str());
    let idle: Vec<&str> = names.filter(|n| !used.contains(n)).collect();
    if !idle.is_empty() {
        let idle = idle.join(", ");
        let text = format!("made, but not used by /etc/fstab: the swap on {idle}");
        work.marks.note("swap_unused", text);
    }
}

/// The device that is at TARGET by `df` in the log, or by the mountlist, if none of
/// `mount`'s lines for TARGET has that one.  With it, which of the two says so.
fn elsewhere(work: &Work<'_>, target: &str) -> Option<(&'static str, String)> {
    // autorewritten
    let facts = work.facts;
    let df = facts.df.here().into_iter().flatten();
    let df = df.filter(|d| d.target == target);
    let df = df.map(|d| ("`df` in Mondo's log", &d.device));
    // The row of a btrfs has the place of its line in fstab, mounted or not.
    let by_fstab = |r: &MountRow| {
        let mut lines = facts.fstab.here().into_iter().flatten();
        fs::format_of(facts, r) == btrfs::KIND
            && lines.any(|l| l.file == r.mount && fs::names(l, r))
    };
    let rows = facts.mountlist.here().into_iter().flatten();
    let rows = rows.filter(|r| r.mount == target && !by_fstab(r));
    let rows = rows.map(|r| ("mountlist.txt", &r.device));
    let (by, device) = df.chain(rows).next()?;
    let name = work.device(device)?;
    let mut mounts = facts.mounts.here().into_iter().flatten();
    let same = mounts.any(|m| m.target == target && work.device(&m.source).as_ref() == Some(&name));
    (!same).then_some((by, name))
}

/// `mount`'s lines for the devices of the layout, and what `load` needs beside them:
/// each of those before what is below its place, as a start of the system would mount it.
/// `load` takes what is listed later, and further up, for what hid a place.
fn mounts(work: &mut Work<'_>) -> Vec<Value> {
    // autorewritten
    const LOG: &str = "mount in Mondo's log";
    let mut all: Vec<Row> = Vec::new();
    let mut seen = BTreeSet::new();
    for m in work.facts.mounts.here().into_iter().flatten() {
        let Some(name) = work.device(&m.source) else {
            continue;
        };
        if let Some((by, other)) = elsewhere(work, &m.target) {
            let at = show(m.target.as_bytes());
            let words = Words {
                what: format!("not known: what was mounted at {at}"),
                why: format!("`mount` in Mondo's log has {name}, but {by} has {other}"),
                risk: "one of these records is damaged.  The layout goes by mountlist.txt and \
                       /etc/fstab, so compare what is above with what you know of the system"
                    .into(),
                ..Words::default()
            };
            let from = (Whence::Record, LOG);
            work.marks.left_out("not_known", Vec::new(), from, words);
            continue;
        }
        // Mounted twice at one place it is there twice, and once is enough.
        if seen.insert((&m.source, &m.target, &m.options)) {
            all.push((m.clone(), name, (Whence::Log, LOG)));
        }
    }
    let places = all.iter().map(|(m, ..)| m.target.clone()).collect();
    for (name, target, options) in btrfs::not_shown(work, &places) {
        let lv = work.volumes.lvs.iter().find(|l| l.name == name);
        let path = lv.map_or_else(|| name.clone(), |l| format!("mapper/{}", l.dm_name));
        let m = Mounted {
            source: format!("/dev/{path}"),
            target,
            fstype: work.contents[&name].kind.clone(),
            options,
        };
        let at = btrfs::trim(&m.target);
        let is_below = |o: &str| o != at && btrfs::is_below(o, at);
        let first = all
            .iter()
            .position(|(o, ..)| is_below(btrfs::trim(&o.target)));
        let row = (m, name, (Whence::File, "/etc/fstab"));
        all.insert(first.unwrap_or(all.len()), row);
    }
    let all = all.iter().enumerate();
    all.map(|(i, row)| mount_entry(work, i, row)).collect()
}

/// A mount, the name of its device, and the record that it is from.
type Row = (Mounted, String, (Whence, &'static str));

/// The mount at place I of the layout's.
fn mount_entry(work: &mut Work<'_>, i: usize, (m, name, (from, source)): &Row) -> Value {
    // autorewritten
    let path = format!("/storage/mounts/{i}");
    work.marks.value(path, *from, source);
    Obj::new()
        .set("source", m.source.as_str())
        .set("device", name.as_str())
        .set("target", m.target.as_str())
        .set("fstype", m.fstype.as_str())
        .set("options", m.options.as_str())
        .set_some("root", btrfs::root_at(work, name, &m.target))
        .build()
}

#[cfg(test)]
mod tests {
    use super::super::Found;
    use super::super::fdisk::TableKind;
    use super::super::mountlist::RowSize;
    use super::super::testing::*;
    use super::*;

    const ID: &str = "48334649-cf12-462e-ac15-000000000001";
    const ID2: &str = "48334649-cf12-462e-ac15-000000000002";
    /// What no record has.
    const LOST: &str = "UUID=99999999-2222-3333-4444-555555555555";
    /// What GRUB puts before the words of its own.
    const IMAGE: &str = "BOOT_IMAGE=/boot/vmlinuz-6.8.0-149-generic";
    const HALFWAY: &str = "if they don't fit there, the restore stops halfway";
    /// `/` of an `on_btrfs`.
    const ON_ROOTFS: (&str, &str, &str) = ("/", "subvol=@rootfs", "subvolid=256,subvol=/@rootfs");

    /// F with LINES, a `;` between two, at the end of its fstab.  The first of them is number
    /// 5 in a `deb`'s layout.
    fn with_lines(mut f: Facts, lines: &str) -> Facts {
        for l in lines.split(';').filter(|l| !l.is_empty()) {
            line(&mut f, l);
        }
        f
    }

    /// F with WORDS as the kernel's command line.
    fn booted(mut f: Facts, words: &str) -> Facts {
        f.cmdline = Found::Here(cmdline(words));
        f
    }

    /// F with the first partition of `vdb`, where nothing else is, as KIND at PLACE by fstab.
    fn data_disk(f: &mut Facts, place: &str, kind: &str) {
        row(f, &format!("/dev/vdb1 {place} {kind} 1048576 {ID}"));
        line(f, &format!("/dev/vdb1 {place} {kind} defaults,nofail 2"));
        vdb(f, &["1 2048 2097152 83"]);
    }

    /// The second disk of F, with the partitions PARTS.
    fn vdb(f: &mut Facts, parts: &[&str]) {
        let bytes = 12_884_901_888;
        here(&mut f.fdisk)[1] = disk("/dev/vdb", bytes, TableKind::Dos, "11223344", parts);
    }

    /// The record that V's value at PATH is of.
    fn source<'a>(v: &'a Value, path: &str) -> &'a str {
        let mut all = v.arr_at(&["mondo", "values"]).iter();
        let value = all.find(|o| o.get_str("path") == Some(path));
        value.unwrap().get_str("source").unwrap()
    }

    /// The device of line I of the layout's fstab.
    fn resolved(v: &Value, i: usize) -> Option<&str> {
        at(v, &format!("/storage/fstab/{i}/resolves_to")).as_str()
    }

    /// V's open points CODE, each whole: its head (level, kind, source, paths and `--set`),
    /// what, why and risk.
    fn points(v: &Value, code: &str) -> Vec<[String; 4]> {
        // autorewritten
        let all = v.arr_at(&["mondo", "open"]).iter();
        let whole = |o: &Value| {
            let text = |k| o.get_str(k).unwrap().to_string();
            let list = |k| o.get(k).unwrap().compact();
            let head = [text("level"), text("kind"), text("from"), text("source")].join(", ");
            let head = format!("{head} {} {}", list("paths"), list("change"));
            [head, text("what"), text("why"), text("risk")]
        };
        all.filter(|o| o.get_str("code") == Some(code))
            .map(whole)
            .collect()
    }

    /// The only one.
    fn point(v: &Value, code: &str) -> [String; 4] {
        <[_; 1]>::try_from(points(v, code)).unwrap()[0].clone()
    }

    /// The texts of V's notes CODE.
    fn noted<'a>(v: &'a Value, code: &str) -> Vec<&'a str> {
        let all = v.arr_at(&["mondo", "notes"]).iter();
        let all = all.filter(|n| n.get_str("code") == Some(code));
        all.map(|n| n.get_str("text").unwrap()).collect()
    }

    /// What and risk of the points `not_mounted` in the layout of F: there may be no room for
    /// the files.
    fn not_mounted(f: &Facts) -> Vec<(String, String)> {
        let all = points(&made(f, &[]), "not_mounted").into_iter();
        all.map(|[head, what, _, risk]| {
            assert!(head.starts_with("stop, left_out, "), "{head}");
            (what, risk)
        })
        .collect()
    }

    /// F is refused for CODE with TEXT, to which only the way on is added.
    fn refused_with(f: &Facts, code: &str, text: &str) {
        let why = stopped(f, &[]).why;
        assert_eq!(why.code, code, "{}", why.text);
        assert!(why.text.starts_with(&format!("{text}.  ")), "{}", why.text);
    }

    // ---- names

    #[test]
    fn a_tag_is_found_in_each_of_its_spellings() {
        // autorewritten
        for (spec, name, want) in [
            ("LABEL=a b", "LABEL", Some("a b")),
            ("LABEL=\"a b\"", "LABEL", Some("a b")),
            ("LABEL='a b'", "LABEL", Some("a b")),
            ("LABEL='a b\"", "LABEL", Some("'a b\"")),
            ("LABEL=\"", "LABEL", Some("\"")),
            ("LABEL=a\\x20b", "LABEL", Some("a\\x20b")),
            ("/dev/disk/by-label/a\\x20b", "LABEL", Some("a b")),
            ("/dev/disk/by-label/a/b", "LABEL", Some("a/b")),
            ("/dev/disk/by-uuid/DF75-11F7", "UUID", Some("DF75-11F7")),
            ("/dev/disk/by-partuuid/x", "PARTUUID", Some("x")),
            ("/dev/disk/by-partuuid/x", "UUID", None),
            ("/dev/disk/by-UUID/x", "UUID", None),
            ("/dev/disk/by-uuid", "UUID", None),
            ("PARTLABEL=x", "LABEL", None),
            ("label=x", "LABEL", None),
            ("LABEL", "LABEL", None),
            ("LABELx", "LABEL", None),
            ("LABEL=", "LABEL", None),
            ("LABEL=\"\"", "LABEL", None),
        ] {
            assert_eq!(tag(spec, name).as_deref(), want, "{spec}");
        }
        for (link, name) in [
            ("\\x26\\x2f", "&/"),
            ("\\xc3\\xa9", "é"),
            ("é\\x41é", "éAé"),
            ("a\\x2", "a\\x2"),
            ("\\xzz\\x\\x41", "\\xzz\\xA"),
            // No text, so it is as it was.
            ("\\x41\\xff", "\\x41\\xff"),
        ] {
            assert_eq!(unhex(link), name);
        }
    }

    #[test]
    fn a_links_name_is_the_hardwares_or_not() {
        // autorewritten
        for (spec, is) in [
            ("/dev/disk/by-id/ata-X-part1", true),
            ("/dev/disk/by-path/pci-0000:00:1f.2-ata-1", true),
            ("/dev/disk/by-id/dm-name-vg-root", false),
            ("/dev/disk/by-id/dm-uuid-LVM-x", true),
            ("/dev/disk/by-uuid/DF75-11F7", false),
            ("/dev/vda1", false),
        ] {
            assert_eq!(hardware(spec), is, "{spec}");
        }
    }

    /// In the order of the records.
    #[test]
    fn every_file_that_names_a_uuid_is_known() {
        // autorewritten
        let mut f = with_lines(ubuefi(), "UUID=n /x ext4 nofail; LABEL=n /y ext4 rw");
        let words = "root= root root=$r root=LABEL=l root=LABEL=m xroot=UUID=x resume=UUID=k \
                     resume=UUID=$k";
        f.kernel_cmdline = Found::Here(cmdline(words));
        f.resume = shell(&[("RESUME", "UUID=i")]);
        // Nobody knows what a damaged one names.
        f.grub_cfg.insert("/boot/x.cfg".into(), bad("damaged"));
        let own = |all: &[(&str, &str)]| -> Vec<(String, String)> {
            let one = |(what, u): &(&str, &str)| ((*what).into(), (*u).into());
            all.iter().map(one).collect()
        };
        let (first, second) = ("the kernel command line", "/etc/kernel/cmdline");
        let by_uuid = format!("UUID={UROOT}");
        let menu = "/boot/grub/grub.cfg";
        let all = [
            (first, &*by_uuid),
            (second, "LABEL=l"),
            (second, "LABEL=m"),
            (menu, &by_uuid),
        ];
        assert_eq!(roots(&f), own(&all));
        let grub = [(menu, UROOT), ("EFI/ubuntu/grub.cfg", UROOT)];
        assert_eq!(grub_uuids(&f), own(&grub));
        let all = [
            ("/etc/fstab", UROOT),
            ("/etc/fstab", "DF75-11F7"),
            ("/etc/fstab", "n"),
            (first, UROOT),
            (menu, UROOT),
            (second, "k"),
            grub[0],
            grub[1],
            ("RESUME= in initramfs-tools", "i"),
        ];
        assert_eq!(uuids(&f), own(&all));
        assert_eq!(root(&f, "UUID").as_deref(), Some(UROOT));
        assert_eq!(root(&f, "LABEL").as_deref(), Some("l"));
        assert_eq!(root(&f, "PARTUUID"), None);
    }

    /// As the kernel and blkid do it: a FAT's in either case, others as they are.
    #[test]
    fn a_uuid_is_that_of_something_that_can_be_mounted() {
        // autorewritten
        let mut f = ubuefi();
        here(&mut f.fstab)[1].spec = "UUID=df75-11f7".into();
        let v = made(&f, &[]);
        assert_eq!(resolved(&v, 1), Some("vda1"));
        let upper = format!("UUID={}", XROOT.to_uppercase());
        // A PV's is LVM's.
        for spec in [upper, format!("UUID={PV}")] {
            let f = with_lines(rlvm(), &format!("{spec} /mnt/x auto noauto"));
            let v = made(&f, &[]);
            assert_eq!(resolved(&v, 3), None, "{spec}");
            assert!(notes(&v).contains(&"mount_missing"));
        }
        // And one that nothing has is on no device: this is no line of the btrfs's.
        let line = format!("{LOST} /old btrfs subvol=@old,nofail");
        let v = made(&with_lines(on_btrfs(&[ON_ROOTFS]), &line), &[]);
        assert!(!at(&v, "/storage/btrfs").compact().contains("@old"));
    }

    // ---- what is on a disk, and the names of partitions

    #[test]
    fn a_line_is_a_disks_by_its_spec() {
        // autorewritten
        let line = |spec: &str, options: &str| {
            let mut f = with_lines(Facts::default(), &format!("{spec} /mnt ext4 {options}"));
            here(&mut f.fstab).remove(0)
        };
        let disks = "UUID=x LABEL=x PARTUUID=x PARTLABEL=x /dev/vda1 /dev/disk/by-id/x \
                     /dev/srv/home /dev/loop/x";
        for spec in disks.split(' ') {
            assert!(on_disk(&line(spec, "defaults,nobind")), "{spec}");
            // A tag is no path that could be bound.
            for bind in ["ro,bind", "rbind,ro"] {
                assert_eq!(on_disk(&line(spec, bind)), spec.contains('='), "{spec}");
            }
        }
        let others = "uuid=x /srv/a tmpfs box:/dev/x /dev/fd/3 /dev/shm/x /dev/shm /dev/sr0 \
                      /dev/cdrom /dev/dvd /dev/fd0 /dev/loop3 /dev/zram0";
        for spec in others.split(' ') {
            assert!(!on_disk(&line(spec, "defaults")), "{spec}");
        }
        let goes_on = |options: &str| optional(&line("tmpfs", options));
        assert!(goes_on("rw,noauto") && goes_on("nofail,rw"));
        assert!(!goes_on("_netdev,noautox,x-nofail"));
    }

    #[test]
    fn of_several_swaps_the_one_with_the_value_has_the_name() {
        // autorewritten
        let mut f = ubuefi();
        let parts = [
            "1 2048 1562624 EFI System",
            "2 1564672 27000000 Linux filesystem",
            "3 28565504 2097152 Linux swap",
            "4 30662656 2097152 Linux swap",
        ];
        vda(&mut f).parts = disk("/dev/vda", 0, TableKind::Gpt, "", &parts).parts;
        here(&mut f.mountlist)[0].size = RowSize::Kib(13_500_000);
        for (n, id) in [(3, ID2), (4, ID)] {
            row(&mut f, &format!("/dev/vda{n} swap swap 1048576 {id}"));
        }
        f.partitions = Found::Absent;
        f.df = Found::Absent;
        f.df_inodes = Found::Absent;
        // KEY of both, in V.
        let get = |v: &Value, key: &str| -> Vec<String> {
            let parts = v.arr_at(&["storage", "disks", "0", "partitions"]).iter();
            let own = parts.skip(2).map(|p| p.get_str(key).unwrap_or("none"));
            own.map(ToString::to_string).collect()
        };
        let upper = ID.to_uppercase();
        let both = format!("PARTUUID={upper} none swap sw; PARTUUID={ID2} none swap sw");
        let v = made(&with_lines(f.clone(), &both), &[]);
        assert_eq!(get(&v, "uuid"), [ID2, ID]);
        assert_eq!(noted(&v, "swap_unused"), [""; 0]);
        // One whose value Mindi doesn't have can be either.
        let other = ID.replace("0001", "0003");
        let line = format!("PARTUUID={other} none swap sw");
        let v = made(&with_lines(f.clone(), &line), &[]);
        assert_eq!(get(&v, "uuid"), ["none"; 2]);
        let either = format!(".  The swap on vda3 has {ID2}.  The swap on vda4 has {ID}");
        assert!(point(&v, "mount_missing")[1].ends_with(&either));
        let unused = "made, but not used by /etc/fstab: the swap on vda3, vda4";
        assert_eq!(noted(&v, "swap_unused"), [unused]);
        // A label too, where Mindi has nothing for the other.
        let mut half = with_lines(f.clone(), &format!("PARTLABEL={ID2} none swap sw"));
        here(&mut half.mountlist)[3].id = None;
        let v = made(&half, &[&format!("vda4.fs-uuid={ID}")]);
        assert_eq!(get(&v, "partlabel"), [ID2, "none"]);
        // The only one it must be.
        here(&mut f.mountlist).pop();
        vda(&mut f).parts.pop();
        assert_eq!(get(&made(&with_lines(f, &line), &[]), "uuid"), [other]);
    }

    #[test]
    fn a_partuuid_on_gpt_goes_back_to_its_partition() {
        // autorewritten
        for (fstab, words) in [(true, false), (false, true), (true, true)] {
            let mut f = ubuefi();
            let spec = format!("PARTUUID={}", ID.to_uppercase());
            if fstab {
                here(&mut f.fstab)[0].spec.clone_from(&spec);
            }
            if words {
                f = booted(f, &format!("{IMAGE} root={spec} ro"));
            }
            let v = made(&f, &[]);
            let path = "/storage/disks/0/partitions/1/uuid";
            assert_eq!(at(&v, path).as_str(), Some(ID));
            assert_eq!(from(&v, path), "file");
            assert_eq!(source(&v, path) == "/etc/fstab", fstab);
            assert_eq!(resolved(&v, 0), Some("vda2"));
            assert_eq!(open(&v), ["efi_entry", "ext_features"]);
        }
        // Two for one partition, and one for two.
        let mut f = booted(ubuefi(), &format!("root=PARTUUID={ID2}"));
        here(&mut f.fstab)[0].spec = format!("PARTUUID={ID}");
        let text = format!(
            "the kernel command line names PARTUUID={ID2}, but vda2 is PARTUUID={ID} already"
        );
        refused_with(&f, "reference", &text);
        here(&mut f.fstab)[1].spec = format!("PARTUUID={ID}");
        f.cmdline = Found::Absent;
        let text = format!("/etc/fstab names PARTUUID={ID}, which vda2 has already");
        refused_with(&f, "reference", &text);
        // An MBR's is no GUID, and nothing here is called so.
        here(&mut f.fstab)[0].spec = "PARTUUID=6fbfc5db-02".into();
        refused(&f, &[], "reference", "line 1, names PARTUUID=6fbfc5db-02");
    }

    #[test]
    fn a_partuuid_on_an_mbr_is_its_signature_and_number() {
        // autorewritten
        let mut f = deb();
        for spec in ["PARTUUID=6fbfc5db-03", "PARTUUID=6FBFC5DB-03"] {
            here(&mut f.fstab)[0].spec = spec.into();
            let v = made(&f, &[]);
            assert_eq!(resolved(&v, 0), Some("vda3"));
            // It is made of these, and is no value of its own.
            assert_eq!(from(&v, "/storage/disks/0/partitions/2/uuid"), "nothing");
        }
        for no in ["6fbfc5db-07", "6fbfc5dc-03", "6fbfc5db-3"] {
            here(&mut f.fstab)[0].spec = format!("PARTUUID={no}");
            refused(&f, &[], "reference", no);
        }
        // Another partition than the mountlist has there.
        here(&mut f.fstab)[0].spec = "PARTUUID=6fbfc5db-01".into();
        let text = "the device of / is vda3 by mountlist.txt, but vda1 by /etc/fstab";
        refused_with(&f, "records_disagree", text);
        // It has no room for a name.
        here(&mut f.fstab)[0].spec = "PARTLABEL=root".into();
        refused(&f, &[], "reference", "line 1, names PARTLABEL=root");
    }

    #[test]
    fn a_partlabel_goes_back_too() {
        // autorewritten
        // As many as GPT has room for, in UTF-16: the last one takes two.
        let long = format!("{}\u{1f9a6}", "x".repeat(34));
        for label in ["root", &long] {
            let mut f = booted(ubuefi(), &format!("{IMAGE} root=PARTLABEL={label}"));
            here(&mut f.fstab)[0].spec = format!("PARTLABEL={label}");
            let v = made(&f, &[]);
            let path = "/storage/disks/0/partitions/1/partlabel";
            assert_eq!(at(&v, path).as_str(), Some(label));
            assert_eq!(from(&v, path), "file");
            assert_eq!(resolved(&v, 0), Some("vda2"));
            assert_eq!(open(&v), ["efi_entry", "ext_features"]);
        }
        let mut f = booted(ubuefi(), "root=PARTLABEL=other");
        here(&mut f.fstab)[0].spec = format!("PARTLABEL=x{long}");
        let text = format!(
            "/etc/fstab names PARTLABEL=x{long}, but vda2 is the only partition it could be, and \
             the name is too long already"
        );
        refused_with(&f, "reference", &text);
        here(&mut f.fstab)[0].spec = "PARTLABEL=root".into();
        let text =
            "the kernel command line names PARTLABEL=other, but vda2 is PARTLABEL=root already";
        refused_with(&f, "reference", text);
    }

    /// No other record has them here.
    #[test]
    fn a_file_system_gets_the_label_or_uuid_that_it_is_named_by() {
        // autorewritten
        let gets = |f: &Facts, i: usize, key: &str, want: &str| {
            let c = format!("/storage/disks/0/partitions/{i}/content");
            assert_eq!(at(&made(f, &[]), &c).get_str(key), Some(want));
        };
        let f = booted(ubuefi(), "root=LABEL=cloudimg-rootfs ro");
        gets(&f, 1, "label", "cloudimg-rootfs");
        let mut f = ubuefi();
        here(&mut f.mountlist)[0].id = None;
        here(&mut f.fstab)[0].spec = "LABEL=r".into();
        gets(&f, 1, "uuid", UROOT);
        let mut f = deb();
        here(&mut f.fstab)[1].spec = "/dev/disk/by-label/my\\x20R\\x26D\\x2f\\x28b\\x29".into();
        gets(&f, 0, "label", "my R&D/(b)");
    }

    /// udev's link to the mapped device NAME.
    fn by_id(name: &str) -> String {
        format!("{}{name}", volumes::BY_NAME)
    }

    #[test]
    fn names_that_a_new_disk_may_not_have_are_left_to_the_user() {
        // autorewritten
        let mut f = deb();
        let link = "/dev/disk/by-id/ata-X-part1";
        here(&mut f.fstab)[0].spec = "/dev/vda3".into();
        assert_eq!(open(&made(&f, &[])), ["device_name", "ext_features"]);
        f = booted(f, "BOOT_IMAGE=/vmlinuz-6.1.0-58-amd64 root=/dev/vda3 ro");
        here(&mut f.fstab)[1].spec = link.into();
        let v = made(&f, &[]);
        assert_eq!(open(&v), ["device_name", "ext_features", "hardware_name"]);
        assert_eq!(resolved(&v, 1), Some("vda1"));
        let head = "start, left_out, file, /etc/fstab and the kernel command line [] []";
        let risk = "then the system doesn't find it.  Edit the line after the restore, before the \
                    first start";
        let both = "/etc/fstab has /dev/vda3 for /; the kernel command line has root=/dev/vda3";
        let why = "that is the kernel's name, and the new disk may have another";
        assert_eq!(point(&v, "device_name"), [head, both, why, risk]);
        let what = format!("/etc/fstab has {link} for /boot");
        let why = "that is a name of the hardware, and the new disk may have another";
        assert_eq!(point(&v, "hardware_name"), [head, &what, why, risk]);
        let all = at(&v, "/mondo/open").compact();
        assert!(all.find("device_name") < all.find("hardware_name"));

        // The system starts without these.
        for (spec, option) in [(link, "nofail"), ("/dev/vda1", "noauto")] {
            let mut f = deb();
            here(&mut f.fstab)[1].options = option.into();
            assert_eq!(noted(&made(&f, &[]), "device_name"), [""; 0]);
            here(&mut f.fstab)[1].spec = spec.into();
            let v = made(&f, &[]);
            assert_eq!(open(&v), ["ext_features"]);
            let has = format!("/etc/fstab has {spec} for /boot");
            let text = format!("{has}, a name that the new disk may not have");
            assert_eq!(noted(&v, "device_name"), [text]);
        }
        // An LV's name is the same everywhere: `rlvm` has root= by it.
        let mut f = rlvm();
        for root in ["/dev/rl_rocky10-lvm/root", &by_id("rl_rocky10--lvm-root")] {
            here(&mut f.fstab)[0].spec = root.into();
            here(&mut f.cmdline)[1].1 = Some(root.into());
            let v = made(&f, &[]);
            assert_eq!(open(&v), ["xfs_features"], "{root}");
            // As the file has it, though the same is also `/dev/mapper/...`.
            assert_eq!(at(&v, "/storage/fstab/0/spec").as_str(), Some(root));
        }
        // One that no record has is encrypted, or gone.
        line(&mut f, &format!("{} /mnt/x xfs noauto", by_id("old-x")));
        refused(&f, &[], "luks", "dm-name-old-x at /mnt/x is most likely");
    }

    // ---- the lines of fstab

    #[test]
    fn the_layout_has_the_lines_and_swaps_as_they_were() {
        // autorewritten
        let mut f = deb();
        here(&mut f.fstab)[1].freq = 1;
        let mut file = here(&mut f.swaps)[0].clone();
        (file.path, file.kind) = ("/swapfile".into(), "file".into());
        here(&mut f.swaps).push(file);
        let v = made(&f, &[]);
        let line = |i| at(&v, &format!("/storage/fstab/{i}")).compact();
        let boot = format!(
            r#"{{"spec":"UUID={BOOT}","file":"/boot","type":"ext4","options":"defaults","freq":1,"passno":2,"resolves_to":"vda1"}}"#
        );
        assert_eq!(line(1), boot);
        let cdrom = r#"{"spec":"/dev/sr0","file":"/media/cdrom0","type":"udf,iso9660","options":"user,noauto","freq":0,"passno":0,"resolves_to":null}"#;
        assert_eq!(line(3), cdrom);
        let swaps =
            r#"[{"file":"/dev/vda2","type":"partition"},{"file":"/swapfile","type":"file"}]"#;
        assert_eq!(at(&v, "/storage/swaps").compact(), swaps);
        let mounts = r#"[{"source":"/dev/vda3","device":"vda3","target":"/","fstype":"ext4","options":"rw,relatime,errors=remount-ro"},{"source":"/dev/vda1","device":"vda1","target":"/boot","fstype":"ext4","options":"rw,relatime"}]"#;
        assert_eq!(at(&v, "/storage/mounts").compact(), mounts);
        assert_eq!(from(&v, "/storage/fstab/1/resolves_to"), "file");
        assert_eq!(from(&v, "/storage/fstab/3/resolves_to"), "nothing");
        assert_eq!(from(&v, "/storage/mounts/1"), "log");
        assert_eq!(source(&v, "/storage/mounts/1"), "mount in Mondo's log");
        assert_eq!(source(&v, "/storage/fstab/1/resolves_to"), "/etc/fstab");
    }

    /// `load` would take the first of two, the kernel takes the last.
    #[test]
    fn a_btrfs_gets_the_subvolume_that_the_kernel_takes() {
        // autorewritten
        for (options, want, twice) in [
            ("rw,subvol=@old,subvol=@rootfs", "rw,subvol=@rootfs", true),
            ("rw,subvol=./@rootfs", "rw,subvol=@rootfs", false),
            ("rw,subvol=@rootfs", "rw,subvol=@rootfs", false),
        ] {
            let f = on_btrfs(&[("/", options, ON_ROOTFS.2)]);
            let v = made(&f, &[]);
            let i = v.arr_at(&["storage", "fstab"]).len() - 1;
            let path = format!("/storage/fstab/{i}/options");
            assert_eq!(at(&v, &path).as_str(), Some(want));
            let text = format!(
                "/etc/fstab names more than one subvolume for / (`{options}`): the kernel takes \
                 the last one, and so does the restore"
            );
            let want = if twice { vec![text] } else { vec![] };
            assert_eq!(noted(&v, "fstab_twice"), want);
        }
    }

    #[test]
    fn a_line_nothing_answers_is_a_refusal_an_open_point_or_a_note() {
        // autorewritten
        let mut f = with_lines(deb(), &format!("{LOST} /mnt/usb ext4 noauto"));
        let v = made(&f, &[]);
        assert_eq!(open(&v), ["ext_features"]);
        let names = format!("/etc/fstab names {LOST} for /mnt/usb");
        let text = format!("{names}, which isn't in the backup");
        assert_eq!(noted(&v, "mount_missing"), [&*text]);
        f.excluded = vec![
            (format!("{LOST}0"), "another".into()),
            (LOST.into(), "no such device".into()),
        ];
        let left = format!("Mondo left {LOST} out: no such device");
        let v = made(&f, &[]);
        assert_eq!(noted(&v, "mount_missing"), [format!("{text}.  {left}")]);

        here(&mut f.fstab)[5].options = "defaults".into();
        let v = made(&f, &[]);
        assert_eq!(open(&v), ["ext_features", "mount_missing"]);
        let head = r#"left_out, file, /etc/fstab ["/storage/fstab/5/resolves_to"] []"#;
        let want = [
            &format!("start, {head}"),
            &format!("{names}, which the new system won't have"),
            &format!("the backup doesn't have it.  {left}"),
            "the restored system waits for it at boot, and may stop there",
        ];
        assert_eq!(point(&v, "mount_missing"), want);

        // With files it would be the file system above that gets them.
        below(&mut f, "mnt/usb", 1);
        let text = format!(
            "/etc/fstab, line 6, names {LOST} for /mnt/usb, which nothing in the backup has.  {left}"
        );
        refused_with(&f, "reference", &text);
        here(&mut f.fstab)[5].options = "defaults,nofail".into();
        let v = made(&f, &[]);
        assert_eq!(open(&v), ["ext_features", "mount_missing"]);
        assert_eq!(resolved(&v, 5), None);
        let want = [
            &format!("loss, {head}"),
            &format!(
                "{names}, which no record has: it isn't made, and the line stays and does nothing \
                 until such a disk is there"
            ),
            &format!(
                "by Mondo's log nothing was mounted there, but the backup has files from there.  \
                 {left}"
            ),
            "what is on that disk isn't in this backup.  The files that the backup has from there \
             go into the file system above, where the log says they were",
        ];
        assert_eq!(point(&v, "mount_missing"), want);

        let mut f = deb();
        here(&mut f.fstab)[1].spec = LOST.into();
        here(&mut f.mountlist).remove(1);
        refused(&f, &[], "reference", "line 2, names UUID=99999999");
        // `/` must be a device's.
        for root in ["", "tmpfs / ext4 defaults"] {
            let mut f = with_lines(deb(), root);
            here(&mut f.fstab).remove(0);
            let text = "/etc/fstab has no line for / that names a device of the backup";
            refused_with(&f, "reference", text);
        }
    }

    /// Of a line that isn't used the layout has no place to name, and those after it move up.
    #[test]
    fn a_point_names_the_lines_place_in_the_layout() {
        let lost = format!("{LOST} /x ext4 defaults");
        let f = with_lines(deb(), &format!("/dev/vda1 /boot ext4 rw; {lost}; {lost}"));
        let v = made(&f, &[]);
        let paths = |p: &[String; 4]| p[0].split_once("fstab ").unwrap().1.to_string();
        let all: Vec<String> = points(&v, "mount_missing").iter().map(paths).collect();
        assert_eq!(all, [r#"["/storage/fstab/5/resolves_to"] []"#, "[] []"]);
        assert_eq!(v.arr_at(&["storage", "fstab"]).len(), 6);
    }

    /// The line can mean a swap that has got another UUID.
    #[test]
    fn a_swap_that_no_line_names_is_told_of_with_one_that_is_missing() {
        // autorewritten
        let mut f = deb();
        here(&mut f.fstab)[2].spec = LOST.into();
        // `/boot` has no line then either, but is no swap.
        here(&mut f.fstab).remove(1);
        let what = format!("/etc/fstab names {LOST} for none, which the new system won't have");
        let [head, told, ..] = point(&made(&f, &[]), "mount_missing");
        assert_eq!(told, format!("{what}.  The swap on vda2 has {SWAP}"));
        let paths =
            r#"["/storage/fstab/1/resolves_to","/storage/disks/0/partitions/1/content/uuid"]"#;
        assert!(head.contains(paths), "{head}");
        // Not one that Mondo's copy of fstab names.
        f.fstab_copy = deb().fstab;
        assert_eq!(point(&made(&f, &[]), "mount_missing")[1], what);
        // Nor for a line that is no swap's.
        here(&mut f.fstab)[1].fstype = "ext4".into();
        f.fstab_copy = Found::Absent;
        assert_eq!(point(&made(&f, &[]), "mount_missing")[1], what);
        let mut f = rlvm();
        here(&mut f.fstab)[2].spec = LOST.into();
        let [head, told, ..] = point(&made(&f, &[]), "mount_missing");
        assert!(
            told.contains(".  The swap on rl_rocky10-lvm/swap has b045d99f-"),
            "{told}"
        );
        assert!(head.contains(r#","/storage/dm_devices/"#), "{head}");
    }

    /// The system starts without it.  But the files that are there can be its own,
    /// and then they were on a disk that isn't made: an encrypted one, say, that
    /// Mindi has left out.
    #[test]
    fn files_where_a_disk_is_missing_go_above_only_if_the_log_says_that_they_were_there() {
        // autorewritten
        let with = |options: &str| {
            let mut f = with_lines(deb(), &format!("{LOST} /data ext4 {options}"));
            below(&mut f, "data", 5000);
            mount(&mut f, "tmpfs /data/below tmpfs rw");
            f
        };
        for options in ["nofail", "noauto", "defaults,noauto,user"] {
            let v = made(&with(options), &[]);
            assert_eq!(open(&v), ["ext_features", "mount_missing"]);
        }
        let names =
            format!("/etc/fstab, line 6, names {LOST} for /data, which nothing in the backup has");
        let why = |f: &Facts, why: &str| refused_with(f, "reference", &format!("{names}{why}"));
        why(&with("defaults"), "");

        // Something was, or can have been.
        let mut f = with("nofail");
        mount(&mut f, "/dev/mapper/secret /data ext4 rw");
        let s = stopped(&f, &[]);
        assert!(
            ["reference", "luks"].contains(&s.why.code),
            "{}",
            s.why.text
        );
        let mut f = with("nofail");
        mount(&mut f, "systemd-1 /data autofs rw");
        why(&f, ", though systemd-1 was there");
        let mut f = with("nofail");
        free(&mut f, "tmpfs", "/data", 1000, 10, 990);
        why(&f, ", though tmpfs was there");
        let no_list = ".  The backup has files from there, and without the log's list of mounts \
                       it can't be told what they were on";
        why(&no_log(with("nofail")), no_list);
        // Half a list is none.
        let mut f = with("nofail");
        here(&mut f.mounts).retain(|m| m.target != "/");
        why(&f, no_list);

        // The system's own directories must come back whatever fstab says.
        let f = with_lines(deb(), &format!("{LOST} /var ext4 nofail"));
        refused(&f, &[], "reference", "for /var, which nothing");
    }

    #[test]
    fn what_is_on_no_disk_is_no_concern() {
        // autorewritten
        let lines = "server:/x /net nfs defaults; tmpfs /tmp tmpfs defaults; \
                     /srv/a /srv/b none bind; proc /proc proc defaults; \
                     /swapfile none swap sw; /dev/zram0 none swap defaults";
        let mut f = with_lines(deb(), lines);
        // Whether that swap file was in use only the log says.
        assert_eq!(open(&made(&f, &[])), ["ext_features", "not_known"]);
        let mut file = here(&mut f.swaps)[0].clone();
        file.path = "/swapfile".into();
        here(&mut f.swaps).push(file);
        let v = made(&f, &[]);
        assert_eq!(open(&v), ["ext_features"]);
        assert_eq!((5..11).find_map(|i| resolved(&v, i)), None);
        assert_eq!(noted(&v, "mount_missing"), [""; 0]);
    }

    /// `/dev/srv` is no optical drive, and `mdata` no array.
    #[test]
    fn a_group_can_have_any_name() {
        // autorewritten
        for vg in "srv fdata looper loop cdrom zram0 mdata mpath1 via_x".split(' ') {
            let mapped = format!("/dev/mapper/{vg}-home");
            let link = by_id(&format!("{vg}-home"));
            for dev in [&format!("/dev/{vg}/home"), &mapped, &link] {
                let mut f = rlvm();
                data_group(&mut f, vg, &["home"]);
                row(&mut f, &format!("{mapped} /home xfs lvm {ID}"));
                line(&mut f, &format!("{dev} /home xfs defaults"));
                below(&mut f, "home", 5);
                let v = made(&f, &[]);
                let device = resolved(&v, 3);
                assert!(device.is_some_and(|d| d.starts_with("dm-")), "{dev}");
                // Mounted by hand it is reported.
                here(&mut f.fstab).pop();
                here(&mut f.mountlist).pop();
                row(&mut f, &format!("/dev/{vg}/home /home xfs lvm {ID}"));
                let codes = ["not_known", "not_mounted", "xfs_features"];
                assert_eq!(open(&made(&f, &[])), codes, "{dev}");
            }
        }
    }

    #[test]
    fn an_empty_partition_is_mounted_by_nothing() {
        // autorewritten
        let mut f = ubuefi();
        let part = ["3 33552384 34 Microsoft basic data"];
        let mut part = disk("/dev/vda", 0, TableKind::Gpt, "", &part).parts;
        vda(&mut f).parts.append(&mut part);
        line(&mut f, "/dev/vda3 /mnt/win ntfs3 defaults");
        row(&mut f, "/dev/vda3 /mnt/win ntfs3 17");
        let v = made(&f, &[]);
        assert_eq!(resolved(&v, 3), None);
        let codes = "efi_entry empty_partition ext_features mount_missing";
        assert_eq!(open(&v).join(" "), codes);
    }

    // ---- disks and groups that aren't made

    /// Then the line's own point would say it twice.
    #[test]
    fn what_is_on_a_disk_left_out_is_covered_by_that() {
        // autorewritten
        let gone = "What was on it isn't in this backup.  With vdb.use=yes it is made, empty";
        let waits = |its: &str| {
            format!(
                "the restored system waits for it at boot, and may stop there: put nofail into \
                 {its} in /etc/fstab before the first start.  {gone}"
            )
        };
        let (one, each) = (waits("its line"), waits("each of its lines"));
        let swap = format!("UUID={ID2} none swap sw");
        let two = format!("{swap}; /dev/vdb2 /srv ext4 rw");
        for (lines, n, level, risk) in [
            ("", 0, "loss", gone),
            ("/dev/vdb1 none swap sw,nofail", 1, "loss", gone),
            ("/dev/vdb2 /srv ext4 noauto", 1, "loss", gone),
            ("/dev/vdb1 none swap sw", 1, "start", &*one),
            (&swap, 1, "start", &one),
            (&swap.replace("UUID", "LABEL"), 1, "start", &one),
            (&two, 2, "start", &each),
        ] {
            let mut f = with_lines(deb(), lines);
            row(&mut f, &format!("/dev/vdb1 swap swap 1000 {ID2}"));
            row(&mut f, &format!("/dev/vdb2 /srv ext4 1048576 {ID}"));
            vdb(&mut f, &["1 2048 2000 82", "2 4096 2097152 83"]);
            let v = made(&f, &[]);
            assert_eq!(open(&v), ["disk_left_out", "ext_features"], "{lines}");
            let paths = (5..5 + n).map(|i| format!(r#""/storage/fstab/{i}/resolves_to""#));
            let paths = paths.collect::<Vec<_>>().join(",");
            let [head, _, why, told] = point(&v, "disk_left_out");
            let from = "left_out, record, mountlist.txt";
            let want = format!(r#"{level}, {from} [{paths}] ["vdb.use=yes"]"#);
            assert_eq!(head, want);
            assert_eq!(why, "nothing on it is in the backup");
            assert_eq!(told, risk);
        }
    }

    #[test]
    fn a_group_without_disks_is_left_out_with_its_lines() {
        // autorewritten
        let lines = format!("/dev/old/x /mnt/x xfs defaults; {LOST} /mnt/y xfs defaults");
        let mut f = with_lines(rlvm(), &lines);
        row(&mut f, "/dev/mapper/old-x /mnt/x xfs lvm");
        let v = made(&f, &[]);
        let [head, what, _, risk] = point(&v, "disk_left_out");
        let paths = r#"mountlist.txt ["/storage/fstab/3/resolves_to"] []"#;
        assert_eq!(head, format!("start, left_out, record, {paths}"));
        assert_eq!(what, "the volume group old isn't made");
        let end = "first start.  What was on it isn't in this backup";
        assert!(risk.ends_with(end), "{risk}");
        // The other line is of no such group.
        assert!(point(&v, "mount_missing")[1].contains("/mnt/y"));
    }

    // ---- fstab against the other records

    /// Mondo keeps a copy of fstab: the only thing to hold most of it against.
    #[test]
    fn fstab_is_held_against_mondos_copy() {
        // autorewritten
        let mut f = deb();
        f.fstab_copy = f.fstab.clone();
        assert_eq!(open(&made(&f, &[])), ["ext_features"]);
        let line = |options: &str| format!("`UUID={BOOT} /boot ext4 {options} 0 2` (vda1)");
        let differs = |f: &Facts, how: &str| {
            let v = made(f, &[]);
            assert_eq!(open(&v), ["ext_features", "fstab_differs"]);
            let want = [
                r#"start, guess, file, /etc/fstab ["/storage/fstab"] []"#,
                &format!(
                    "/etc/fstab isn't as Mondo's own copy of it: {how}.  The one in the backup is \
                     used"
                ),
                "one of the two is damaged, or it was changed during the backup",
                "the restored system may not mount what it needs, and not start.  Look at \
                 /etc/fstab after the restore, before the first start",
            ];
            assert_eq!(point(&v, "fstab_differs"), want);
            assert_eq!(from(&v, "/storage/fstab"), "file");
        };
        let cdrom = "`/dev/sr1 /media/cdrom1 udf,iso9660 user,noauto 0 0`";
        here(&mut f.fstab)[1].options = "noauto".into();
        let (own, old) = (line("noauto"), line("defaults"));
        let old = format!("only the copy has {old}");
        differs(&f, &format!("only the backup has {own}; {old}"));
        here(&mut f.fstab_copy).pop();
        differs(&f, &format!("only the backup has {own}, {cdrom}; {old}"));
        // One that is there twice, against once.
        let mut f = deb();
        f.fstab_copy = f.fstab.clone();
        let last = here(&mut f.fstab)[4].clone();
        here(&mut f.fstab).push(last);
        differs(&f, &format!("only the backup has {cdrom}"));
        std::mem::swap(&mut f.fstab, &mut f.fstab_copy);
        differs(&f, &format!("only the copy has {cdrom}"));
        here(&mut f.fstab_copy).pop();
        here(&mut f.fstab_copy).swap(0, 1);
        differs(&f, "the lines are in another order");
        // A volume is called by its group and name.
        let mut f = rlvm();
        f.fstab_copy = f.fstab.clone();
        here(&mut f.fstab).swap(0, 1);
        here(&mut f.fstab)[1].passno = 1;
        let what = point(&made(&f, &[]), "fstab_differs")[1].clone();
        let own = format!("backup has `UUID={XROOT} / xfs defaults 0 1` (rl_rocky10-lvm/root);");
        assert!(what.contains(&own), "{what}");
    }

    #[test]
    fn fstab_and_the_mountlist_must_agree() {
        // autorewritten
        let mut f = deb();
        here(&mut f.fstab)[1].fstype = "xfs".into();
        let text = "the file system at /boot is ext4 by mountlist.txt, but xfs by /etc/fstab";
        refused_with(&f, "records_disagree", text);
        let other = with_lines(deb(), "/dev/vda1 /x xfs nofail");
        refused_with(&other, "records_disagree", &text.replace("/boot", "/x"));
        for right in ["auto", "ext4", "vfat,ext4"] {
            here(&mut f.fstab)[1].fstype = right.into();
            assert_eq!(open(&made(&f, &[])), ["ext_features"], "{right}");
        }
        let mut f = rlvm();
        here(&mut f.fstab)[0].spec = "/dev/vda2".into();
        let text = "the device of / is rl_rocky10-lvm/root by mountlist.txt, but vda2 by \
                    /etc/fstab";
        refused_with(&f, "records_disagree", text);
    }

    #[test]
    fn a_line_twice_is_used_once() {
        // autorewritten
        let f = with_lines(deb(), "/dev/vda1 /boot ext4 defaults 2");
        let v = made(&f, &[]);
        assert_eq!(v.arr_at(&["storage", "fstab"]).len(), 5);
        let text = |n| format!("/etc/fstab has /boot twice; line {n} isn't used for the restore");
        assert_eq!(noted(&v, "fstab_twice"), [text(6)]);
        // Two that are no device's are the same too, and what has no place is never twice.
        let lines = "tmpfs /x tmpfs rw; none /x tmpfs rw; none none swap rw";
        let f = with_lines(deb(), lines);
        let x = text(7).replace("/boot", "/x");
        assert_eq!(noted(&made(&f, &[]), "fstab_twice"), [x]);

        // Two devices at one place: `mount` says which.
        let mut f = with_lines(deb(), &format!("UUID={ID} /boot ext4 defaults 2"));
        row(&mut f, &format!("/dev/vdb1 /boot ext4 1048576 {ID}"));
        vdb(&mut f, &["1 2048 2097152 83"]);
        let v = made(&f, &[]);
        assert_eq!(resolved(&v, 1), Some("vda1"));
        assert_eq!(noted(&v, "fstab_twice"), [text(6)]);
        assert_eq!(v.arr_at(&["storage", "fstab"]).len(), 5);
        here(&mut f.mounts)[1].source = "/dev/vdb1".into();
        let v = made(&f, &[]);
        assert_eq!(resolved(&v, 4), Some("vdb1"));
        assert_eq!(noted(&v, "fstab_twice"), [text(2)]);
        // A third is held against the one that is kept.
        let third = with_lines(f.clone(), "/dev/vdb1 /boot ext4 defaults 2");
        let told = [text(2), text(7)];
        assert_eq!(noted(&made(&third, &[]), "fstab_twice"), told);
        let text = format!(
            "the device of /boot is UUID={BOOT} by line 2 of /etc/fstab, but UUID={ID} by line 6 \
             of /etc/fstab"
        );
        for other in ["/dev/vda3", "/dev/vdz1"] {
            here(&mut f.mounts)[1].source = other.into();
            refused_with(&f, "records_disagree", &text);
        }
        f.mounts = Found::Absent;
        refused_with(&f, "records_disagree", &text);
    }

    /// Its files would go into the file system above it.
    #[test]
    fn the_esp_must_be_in_fstab() {
        // autorewritten
        let mut f = ubuefi();
        here(&mut f.fstab).remove(1);
        let text = "the EFI system partition /boot/efi isn't in /etc/fstab; its files are in the \
                    backup, but its UUID isn't recorded";
        refused_with(&f, "esp", text);
        // Nor is it with a line that is something else's.
        refused_with(&with_lines(f, "tmpfs /boot/efi vfat rw"), "esp", text);
        // With BIOS nothing starts from it.
        let mut f = deb();
        f.esps = ubuefi().esps;
        assert_eq!(open(&made(&f, &[])), ["ext_features"]);
    }

    /// `load` makes it with its log on itself, and doesn't change fstab.
    #[test]
    fn an_empty_disk_whose_log_was_elsewhere_does_not_mount() {
        // autorewritten
        let way = "take that option out of /etc/fstab before the first start";
        for option in ["logdev", "rtdev", "journal_path"].map(|o| format!("{o}=/dev/vdc1")) {
            let what = format!(
                "/srv is made with its log and its data on vdb1 alone, but /etc/fstab has it with \
                 {option}"
            );
            let mut f = deb();
            data_disk(&mut f, "/srv", "ext4");
            let mut with = |options: String| {
                here(&mut f.fstab)[5].options = options;
                // Left out, as it is by itself, that is all there is to say.
                let v = made(&f, &[]);
                assert!(!open(&v).contains(&"mount_missing"));
                assert!(!notes(&v).contains(&"mount_missing"));
                made(&f, &["vdb.use=yes"])
            };
            let v = with(format!("noatime,{option}"));
            let want = [
                r#"start, left_out, file, /etc/fstab ["/storage/fstab/5/options"] []"#,
                &what,
                "`bko-mondo layout` can't make a file system on two devices yet",
                &format!("the restored system can't mount it at boot, and may stop there: {way}"),
            ];
            assert_eq!(point(&v, "mount_missing"), want);
            let v = with(format!("noatime,{option},noauto"));
            assert!(!open(&v).contains(&"mount_missing"));
            let text = format!("{what}, and so it doesn't mount: {way}");
            assert_eq!(noted(&v, "mount_missing"), [text]);
        }
    }

    // ---- the command lines

    #[test]
    fn root_must_be_there_and_be_the_same_everywhere() {
        // autorewritten
        let mut f = booted(deb(), "root=/dev/vda9");
        f.excluded = vec![("/dev/vda9".into(), "too small".into())];
        let text = "root=/dev/vda9 in the kernel command line names what nothing in the backup \
                    has.  Mondo left /dev/vda9 out: too small";
        refused_with(&f, "reference", text);
        let words = format!("root=UUID={ROOT} root=UUID={ROOT} root=UUID={BOOT}");
        let text = "the device of / is vda3 by /etc/fstab, but vda1 by the kernel command line";
        refused_with(&booted(deb(), &words), "records_disagree", text);
        // What GRUB or the shell fills in isn't known here.
        let f = booted(deb(), "root=$root");
        assert_eq!(open(&made(&f, &[])), ["ext_features", "running_kernel"]);
        // A name of the hardware is that of whatever was there.
        let f = booted(deb(), "root=/dev/disk/by-path/pci-1-part3");
        let what = "the kernel command line has root=/dev/disk/by-path/pci-1-part3";
        assert_eq!(point(&made(&f, &[]), "hardware_name")[1], what);
    }

    /// The last row won, and `root=` was then the device of nothing.
    #[test]
    fn a_root_that_is_mounted_twice_is_still_the_root() {
        let mut f = deb();
        row(&mut f, &format!("/dev/vda3 /srv/all ext4 13775872 {ROOT}"));
        mount(&mut f, "/dev/vda3 /srv/all ext4 rw");
        below(&mut f, "srv/all", 9);
        let f = booted(f, &format!("root=UUID={ROOT}"));
        made(&f, &[]);
        let text = "the device of / is vda3 by /etc/fstab";
        refused(&booted(f, "root=/dev/vda1"), &[], "records_disagree", text);
    }

    #[test]
    fn dracut_must_be_told_of_the_roots_volume() {
        // autorewritten
        let mut f = rlvm();
        // The first of the command lines names none, which says nothing of the other.
        here(&mut f.cmdline).retain(|(k, _)| !k.starts_with("rd.lvm"));
        for (words, fine) in [
            ("rd.lvm.lv=rl_rocky10-lvm/swap", false),
            ("rd.lvm.vg=old", false),
            ("rd.lvm.lv=rl_rocky10-lvm", false),
            ("rd.lvm.vg=rl_rocky10-lvm/root", false),
            ("rd.lvm.lv=", false),
            ("rd.lvm.vg=rl_rocky10-lvm", true),
            ("rd.lvm.lv=old/x rd.lvm.lv=rl_rocky10-lvm/root", true),
            ("rd.lvm.lv=old/x rd.lvm.vg=rl_rocky10-lvm", true),
            // Without any it finds all by itself.
            ("ro", true),
            ("rd.lvm.lv rd.lvm.conf=0", true),
        ] {
            f.kernel_cmdline = Found::Here(cmdline(&format!("root={LV_ROOT} {words}")));
            if fine {
                let v = made(&f, &[]);
                assert_eq!(open(&v), ["xfs_features"], "{words}");
                assert_eq!(notes(&v).contains(&"not_found"), words.contains("old/x"));
            } else {
                let text = "/etc/kernel/cmdline has rd.lvm.lv= or rd.lvm.vg=, but none for \
                            rl_rocky10-lvm/root, which is /";
                refused_with(&f, "reference", text);
            }
        }
    }

    #[test]
    fn what_the_system_starts_without_is_only_told_of() {
        // autorewritten
        let mut f = deb();
        assert_eq!(noted(&made(&f, &[]), "not_found"), [""; 0]);
        for fine in ["none", "auto", "", "/swapfile", "/dev/vda2"] {
            f.resume = shell(&[("RESUME", fine)]);
            assert_eq!(noted(&made(&f, &[]), "not_found"), [""; 0], "{fine}");
        }
        f.resume = shell(&[("RESUME", LOST)]);
        let words = format!(
            "root=UUID={ROOT} resume=/dev/vda9 resume=/var/swap resume=none resume=UUID={SWAP} \
             resume={LOST} resume=/dev/disk/by-id/x rd.lvm.vg=old rd.lvm.lv=old/x"
        );
        let mut f = booted(f, &words);
        for g in f.grub_cfg.values_mut() {
            here(g).fs_uuids.insert("dead-beef".into());
        }
        let v = made(&f, &[]);
        let want = format!(
            "named, but nothing in the backup has it: rd.lvm.lv=old/x in the kernel command line, \
             rd.lvm.vg=old in the kernel command line, resume=/dev/disk/by-id/x in the kernel \
             command line, resume=/dev/vda9 in the kernel command line, resume={LOST} in \
             /etc/initramfs-tools/conf.d/resume, resume={LOST} in the kernel command line, \
             resume=none in the kernel command line, the UUID dead-beef in /boot/grub/grub.cfg"
        );
        assert_eq!(noted(&v, "not_found"), [want]);
    }

    /// After so many the search stops too: of 4000 names each would cost one.
    #[test]
    fn a_menu_full_of_names_is_not_listed_whole() {
        // autorewritten
        let first = "resume=UUID=x0000 in ";
        for (key, n, grub, more, first) in [
            ("resume", 100, 0, false, first),
            ("resume", 101, 0, true, first),
            // GRUB's come after these.
            ("resume", 100, 1, true, first),
            ("", 0, 100, false, "the UUID y0000 in "),
            ("", 0, 101, true, "the UUID y0000 in "),
            // The words come from the last to the first here.
            ("resume", 4000, 0, true, "resume=UUID=x3899 in "),
            // These cost nothing, and the first by name are listed.
            ("rd.lvm.vg", 4000, 0, true, "rd.lvm.vg=UUID=x0000 in "),
        ] {
            let words = (0..n).rev().map(|i| format!("{key}=UUID=x{i:04}"));
            let mut f = booted(deb(), &words.collect::<Vec<_>>().join(" "));
            for g in f.grub_cfg.values_mut() {
                here(g).fs_uuids = (0..grub).map(|i| format!("y{i:04}")).collect();
            }
            let v = made(&f, &[]);
            let (_, list) = noted(&v, "not_found")[0].split_once("has it: ").unwrap();
            assert!(list.starts_with(first), "{list}");
            assert_eq!(list.matches(" in ").count(), 100);
            assert_eq!(list.ends_with(", and more"), more, "{n}, {grub}");
        }
    }

    /// So many lines differ only where one is another system's.
    #[test]
    fn a_whole_other_fstab_is_not_listed_whole() {
        // autorewritten
        for (n, more) in [(100, false), (101, true)] {
            let mut f = deb();
            f.fstab_copy = f.fstab.clone();
            for i in 0..n {
                line(&mut f, &format!("UUID=x /x{i} ext4 noauto"));
            }
            let what = point(&made(&f, &[]), "fstab_differs")[1].clone();
            assert_eq!(what.matches("`UUID=x").count(), 100);
            assert_eq!(what.contains("`, and more.  The one in"), more, "{n}");
        }
    }

    #[test]
    fn lvms_own_list_of_devices_is_told_of() {
        // autorewritten
        let mut f = rlvm();
        let text = "/etc/lvm/devices/system.devices names a physical volume by its device; on a \
                    disk of another name LVM looks for it by its id";
        assert_eq!(noted(&made(&f, &[]), "lvm_devices"), [text]);
        let devices = std::mem::take(&mut f.lvm_devices);
        assert_eq!(noted(&made(&f, &[]), "lvm_devices"), [""; 0]);
        // Without LVM it is a leftover.
        let mut f = deb();
        f.lvm_devices = devices;
        assert_eq!(noted(&made(&f, &[]), "lvm_devices"), [""; 0]);
    }

    // ---- what was mounted

    /// With the device's number damaged, `/` seemed to be on `/boot`'s device.
    #[test]
    fn a_line_of_mount_against_df_is_told_of() {
        // autorewritten
        let devices = |v: &Value| -> Vec<String> {
            let all = v.arr_at(&["storage", "mounts"]).iter();
            all.map(|m| m.get_str("device").unwrap().into()).collect()
        };
        let mut f = deb();
        let good = made(&f, &[]);
        assert!(!open(&good).contains(&"not_known"));
        here(&mut f.mounts)[0].source = "/dev/vda1".into();
        for (df, by) in [(true, "`df` in Mondo's log"), (false, "mountlist.txt")] {
            if !df {
                f.df = Found::Absent;
            }
            let v = made(&f, &[]);
            assert_eq!(devices(&v), devices(&good)[1..]);
            let want = [
                "differs, left_out, record, mount in Mondo's log [] []",
                "not known: what was mounted at /",
                &format!("`mount` in Mondo's log has vda1, but {by} has vda3"),
                "one of these records is damaged.  The layout goes by mountlist.txt and \
                 /etc/fstab, so compare what is above with what you know of the system",
            ];
            assert_eq!(points(&v, "not_known")[0], want);
        }
        // A btrfs's row has the place of its line, mounted or not.
        let mut f = deb();
        data_disk(&mut f, "/srv", "btrfs");
        below(&mut f, "srv", 12);
        mount(&mut f, "/dev/vda1 /srv ext4 rw");
        assert_eq!(devices(&made(&f, &[])), ["vda3", "vda1", "vda1"]);
        // Something mounted over another is there twice, and `df` has the last.  But the same
        // line twice is one mount.
        let mut f = deb();
        for (options, n) in [("rw", 3), ("rw", 3), ("ro", 4)] {
            mount(&mut f, &format!("/dev/vda1 / ext4 {options}"));
            let v = made(&f, &[]);
            assert!(!open(&v).contains(&"not_known"));
            assert_eq!(devices(&v).len(), n);
        }
    }

    /// `load` goes by the layout's mounts where a subvolume was mounted by hand, so that what
    /// fstab alone has is there too.
    #[test]
    fn a_line_that_was_not_mounted_is_there_for_load_beside_one_by_hand() {
        // autorewritten
        let btrfs = |places: &[_]| {
            let by_hand = ("/mnt/x", "", "subvolid=300,subvol=/@x");
            on_btrfs(&[&[ON_ROOTFS, by_hand], places].concat())
        };
        let last = |f: &Facts| {
            let v = made(f, &[]);
            let all = v.arr_at(&["storage", "mounts"]);
            let path = format!("/storage/mounts/{}", all.len() - 1);
            assert_eq!((from(&v, &path), source(&v, &path)), ("file", "/etc/fstab"));
            at(&v, &path).compact()
        };
        let mut f = btrfs(&[]);
        data_disk(&mut f, "/srv", "ext4");
        below(&mut f, "srv", 12);
        let want = r#"{"source":"/dev/vdb1","device":"vdb1","target":"/srv","fstype":"ext4","options":"defaults,nofail"}"#;
        assert_eq!(last(&f), want);
        let mut f = btrfs(&[]);
        here(&mut f.partitions).retain(|(name, _)| name != "vdb");
        data_group(&mut f, "data", &["all"]);
        row(&mut f, &format!("/dev/mapper/data-all /data ext4 lvm {ID}"));
        line(&mut f, "/dev/data/all /data ext4 defaults 2");
        below(&mut f, "data", 12);
        let want = r#"{"source":"/dev/mapper/data-all","device":"dm-0","target":"/data","fstype":"ext4","options":"defaults"}"#;
        assert_eq!(last(&f), want);
        // The subvolume, as the kernel calls it.
        let mut f = btrfs(&[("/srv", "subvol=@srv", "")]);
        here(&mut f.df).retain(|d| d.target != "/srv");
        let v = made(&f, &[]);
        let root = |i| at(&v, &format!("/storage/mounts/{i}")).get_str("root");
        let roots = [None, Some("/@rootfs"), Some("/@x"), Some("/@srv")];
        assert_eq!([0, 1, 2, 3].map(root), roots);
    }

    /// `load` takes what is listed later, and further up, for what hid a place.
    #[test]
    fn a_line_that_was_not_mounted_comes_before_what_is_below_its_place() {
        let in_order = |f: &Facts, want: &[(&str, &str)]| {
            let v = made(f, &[]);
            let all = v.arr_at(&["storage", "mounts"]).iter().enumerate();
            let all = all.map(|(i, m)| {
                let by = from(&v, &format!("/storage/mounts/{i}"));
                (m.get_str("target").unwrap(), by)
            });
            assert_eq!(all.collect::<Vec<_>>(), want);
        };
        let by_hand = ("/mnt/x", "", "subvolid=300,subvol=/@x");
        let (boot, root) = (("/boot", "log"), ("/", "log"));
        let (mnt, x) = (("/mnt", "file"), ("/mnt/x", "log"));
        // The same subvolume, or another one.
        let own = on_btrfs(&[ON_ROOTFS, ("/mnt", "subvol=@x", ""), by_hand]);
        in_order(&own, &[boot, root, mnt, x]);
        let other = on_btrfs(&[ON_ROOTFS, ("/mnt", "subvol=@m", ""), by_hand]);
        in_order(&other, &[boot, root, mnt, x]);
        // Another file system, and one that only the log lacks.
        let mut f = on_btrfs(&[ON_ROOTFS, by_hand]);
        data_disk(&mut f, "/mnt", "ext4");
        below(&mut f, "mnt", 12);
        in_order(&f, &[boot, root, mnt, x]);
        here(&mut f.mounts).retain(|m| m.target != "/");
        in_order(&f, &[("/", "file"), boot, mnt, x]);
        // A name that only begins like it isn't below it.
        let mut f = on_btrfs(&[ON_ROOTFS, ("/mn", "subvol=@m", ""), by_hand]);
        in_order(&f, &[boot, root, x, ("/mn", "file")]);
        // One that is below it comes after it, also from the log's end.
        mount(&mut f, "/dev/vda3 /mn/a btrfs rw,subvolid=300,subvol=/@x");
        in_order(&f, &[boot, root, x, ("/mn", "file"), ("/mn/a", "log")]);
    }

    #[test]
    fn a_mount_by_hand_with_files_is_told_of() {
        // autorewritten
        let mut f = deb();
        below(&mut f, "mnt/work", 12);
        let v = made(&f, &[]);
        assert_eq!(open(&v), ["ext_features", "not_mounted"]);
        let what = "mounted, but not by /etc/fstab: /dev/vdb at /mnt/work";
        let head = "stop, left_out, record, mountlist.txt and Mondo's log [] []";
        let by_hand = [
            head,
            what,
            "/etc/fstab has no line for it, but the backup has files of it",
            &format!("its files go into the file system above it; {HALFWAY}"),
        ];
        assert_eq!(point(&v, "not_mounted"), by_hand);
        // The layout's mounts are those of its own devices.
        assert_eq!(v.arr_at(&["storage", "mounts"]).len(), 2);
        // `df` has it too.
        f.mounts = Found::Absent;
        free(&mut f, "/dev/vdb", "/mnt/work", 1000, 10, 990);
        let v = made(&f, &[]);
        assert_eq!(open(&v), ["ext_features", "not_known", "not_mounted"]);
        assert_eq!(point(&v, "not_mounted"), by_hand);
        assert_eq!(v.arr_at(&["storage", "mounts"]).len(), 0);
        // With neither nobody can say.
        f.df = Found::Absent;
        let unknown = |disks: &str| {
            [
                "stop, left_out, record, no record [] []".to_string(),
                format!(
                    "not known: {disks}whether something was mounted that /etc/fstab doesn't \
                     have, by hand, from a ZFS pool or from an encrypted disk"
                ),
                "Mondo's log, which has it, is missing or can't be used".into(),
                format!(
                    "its files go into the file system above it, and aren't encrypted there; \
                     {HALFWAY}"
                ),
            ]
        };
        assert_eq!(point(&made(&f, &[]), "not_mounted"), unknown(""));
        f.fdisk = Found::Absent;
        assert_eq!(point(&made(&f, &[]), "not_mounted"), unknown(""));
        let more = unknown("whether the machine had more disks, and ");
        assert_eq!(point(&made(&no_log(f), &[]), "not_mounted"), more);

        // A tag in the wrong case is none, to `mount` too.
        let mut f = deb();
        here(&mut f.fstab)[1].spec = format!("uuid={BOOT}");
        let v = made(&f, &[]);
        assert_eq!(open(&v), ["ext_features", "not_mounted"]);
        assert_eq!(noted(&v, "swap_unused"), [""; 0]);
    }

    /// As the snap of Firefox does it: its files are the system's own.
    #[test]
    fn a_second_place_with_few_files_is_only_told_of() {
        // autorewritten
        let mut f = ubuefi();
        let snap = "/var/snap/firefox/common/host-hunspell";
        mount(&mut f, &format!("/dev/vda2 {snap} ext4 ro,noexec"));
        below(&mut f, &snap[1..], 9);
        let v = made(&f, &[]);
        assert_eq!(open(&v), ["efi_entry", "ext_features"]);
        let text = format!(
            "mounted in a second place too: /dev/vda2 at {snap}.  What the backup has from there \
             becomes files of their own"
        );
        assert_eq!(noted(&v, "mounted_twice"), [text]);
        // But not if it is nowhere else.
        here(&mut f.mounts).retain(|m| m.target != "/");
        here(&mut f.df).retain(|d| d.target != "/");
        assert!(open(&made(&f, &[])).contains(&"not_mounted"));
    }

    /// `load` binds nothing, so what the backup has from the second place is
    /// written once more, into the file system above.
    #[test]
    fn a_second_place_with_much_in_it_can_fill_the_disk() {
        // autorewritten
        for (lines, shown) in [
            ("", "/dev/vdb1 at /export"),
            ("/srv/a /export none defaults,bind", "/srv/a at /export"),
            ("/srv/a /export none rbind", "/srv/a at /export"),
        ] {
            for (files, big, stops) in [
                (0, false, None),
                (1, false, Some(false)),
                (999, false, Some(false)),
                (1000, false, Some(true)),
                // Ten disks of virtual machines.
                (10, true, Some(true)),
            ] {
                let mut f = deb();
                data_disk(&mut f, "/srv", "ext4");
                below(&mut f, "srv", 500_000);
                mount(&mut f, "/dev/vdb1 /srv ext4 rw,relatime");
                mount(&mut f, "/dev/vdb1 /export ext4 rw,relatime");
                below(&mut f, "export", files);
                if big {
                    f.names.bigs.insert("export".into(), 1);
                }
                let v = made(&with_lines(f, lines), &[]);
                let what = format!("mounted in a second place too: {shown}");
                let (point, note) = (points(&v, "not_mounted"), noted(&v, "mounted_twice"));
                let want = [
                    "stop, left_out, record, mountlist.txt and Mondo's log [] []",
                    &what,
                    "`load` doesn't mount it there, but the backup has many or big files from there",
                    &format!("those files go into the file system above it once more; {HALFWAY}"),
                ];
                let want = (stops == Some(true)).then(|| want.map(String::from));
                assert_eq!(point, Vec::from_iter(want), "{files}");
                assert_eq!(note.len(), usize::from(stops == Some(false)));
                assert!(note.iter().all(|n| n.starts_with(&format!("{what}.  "))));
            }
        }
        // A line for a bind mount that wasn't there: these files are its own.
        let mut f = with_lines(deb(), "/srv/a /export none bind,noauto");
        mount(&mut f, "tmpfs /export/x tmpfs rw");
        below(&mut f, "export", 5000);
        assert_eq!(not_mounted(&f), []);
        assert_eq!(noted(&made(&f, &[]), "mounted_twice"), [""; 0]);
        // Without the log's list nobody knows, and `df` leaves them out.
        f.mounts = Found::Absent;
        let what = "mounted in a second place too: /srv/a at /export";
        assert_eq!(not_mounted(&f)[0].0, what);
    }

    /// `twice` has more to say of it.
    #[test]
    fn a_second_place_of_the_esp_is_told_of_as_that() {
        // autorewritten
        let mut f = ubuefi();
        for at in ["/boot/grub/esp", "/boot/grub/esp2"] {
            mount(&mut f, &format!("/dev/vda1 {at} vfat rw"));
            below(&mut f, &at[1..], 8);
        }
        let shim = "EFI/ubuntu/shimx64.efi";
        keep(&mut f, &format!("boot/efi/{shim} boot/grub/esp/{shim}"));
        let v = made(&f, &[]);
        let one = |code| <[&str; 1]>::try_from(noted(&v, code)).unwrap()[0];
        let text = twice::of_facts(&f)[0].text();
        assert_eq!(one("esp_twice"), format!("/boot/grub/esp: {text}"));
        let text = "mounted in a second place too: /dev/vda1 at /boot/grub/esp2.  ";
        assert!(one("mounted_twice").starts_with(text));
    }

    /// `load` mounts no share, whether fstab has it or not.
    #[test]
    fn a_share_with_files_in_the_backup_is_told_of() {
        // autorewritten
        for (kind, source) in [
            ("nfs", "box:/x"),
            ("nfs4", "box:/x"),
            ("cifs", "//box/x"),
            ("fuse.sshfs", "ann@box:"),
            ("9p", "hostshare"),
            ("virtiofs", "hostshare"),
            ("fuse.new-one", "box:/x"),
        ] {
            for listed in [false, true] {
                let mut f = deb();
                if listed {
                    line(&mut f, &format!("{source} /srv {kind} defaults,_netdev"));
                }
                below(&mut f, "srv", 0);
                let quiet = made(&f, &[]);
                assert_eq!(open(&quiet), ["ext_features"]);
                // Not mounted, so these are the system's own.
                below(&mut f, "srv", 12);
                assert_eq!(open(&made(&f, &[])), ["ext_features"], "{kind}");
                // One of the log's lists is enough to say so.
                let mut one = [f.clone(), f.clone()];
                (one[0].mounts, one[1].df) = (Found::Absent, Found::Absent);
                assert_eq!(one.each_ref().map(not_mounted), [[], []]);
                // Mounted, but empty, or left out of the backup.
                mount(&mut f, &format!("{source} /srv {kind} rw"));
                below(&mut f, "srv", 0);
                let v = made(&f, &[]);
                assert_eq!((open(&v), notes(&v)), (open(&quiet), notes(&quiet)));
                below(&mut f, "srv", 12);
                let want = [[
                    "stop, left_out, record, mountlist.txt and Mondo's log [] []".to_string(),
                    format!("a share that was mounted: {source} at /srv"),
                    "`load` doesn't mount it, but the backup has files of it".into(),
                    format!(
                        "its files go into the file system above it, and are hidden there when \
                         it is mounted again; {HALFWAY}"
                    ),
                ]];
                assert_eq!(points(&made(&f, &[]), "not_mounted"), want);
                // `df` alone has it too.
                f.mounts = Found::Absent;
                by_df(&mut f, source, "/srv", kind);
                assert_eq!(points(&made(&f, &[]), "not_mounted"), want);
                // With neither only fstab can say it.
                f.df = Found::Absent;
                let got = points(&made(&f, &[]), "not_mounted");
                assert_eq!(got.contains(&want[0]), listed, "{kind}");
                assert_eq!(got.len(), 1 + usize::from(listed));
                assert!(got[usize::from(listed)][1].starts_with("not known: whether"));
            }
        }
    }

    #[test]
    fn what_was_mounted_is_told_of_in_one_order() {
        // autorewritten
        let mut f = over("/srv", "ext4", "/dev/vdb1 /srv ext4 rw", 12);
        // Not what is made of a file or by a program.
        let sources = "box:/x /dev/vdb1 /dev/vdc2 /dev/sr0 /dev/loop3 /dev/fuse /dev/loop/x \
                       /dev/vdc1 gvfsd";
        for (i, source) in sources.split(' ').enumerate() {
            let kind = if i == 0 { "nfs" } else { "ext4" };
            mount(&mut f, &format!("{source} /mnt/{i} {kind} rw"));
            below(&mut f, &format!("mnt/{i}"), 1000);
        }
        let what: Vec<_> = not_mounted(&f).into_iter().map(|(what, _)| what).collect();
        let want = [
            "mounted, but not by /etc/fstab: /dev/loop/x at /mnt/6, /dev/vdc1 at /mnt/7, /dev/vdc2 \
             at /mnt/2",
            "mounted in a second place too: /dev/vdb1 at /mnt/1",
            "a share that was mounted: box:/x at /mnt/0",
        ];
        assert_eq!(what, want);
    }

    // ---- what was on top of a place in fstab

    /// `data_disk` with KIND at PLACE, FILES from there, and the lines MOUNTS, a `;` between two.
    fn over(place: &str, kind: &str, mounts: &str, files: u64) -> Facts {
        let mut f = deb();
        data_disk(&mut f, place, kind);
        for m in mounts.split(';').filter(|m| !m.is_empty()) {
            mount(&mut f, m);
        }
        below(&mut f, &place[1..], files);
        f
    }

    /// A row of `df`: only what can be seen has numbers.
    fn by_df(f: &mut Facts, source: &str, at: &str, kind: &str) {
        free(f, source, at, 1000, 10, 990);
        here(&mut f.df).last_mut().unwrap().kind = kind.into();
    }

    /// The backup has the files of what was on top, or of what was above: then what fstab has
    /// further down can't be seen either.
    #[test]
    fn what_was_mounted_over_a_place_in_fstab_is_told_of() {
        // autorewritten
        let go = "the files that the backup has from there go into that ext4";
        for (place, source, kind, shown) in [
            ("/srv", "/dev/vdc1", "xfs", "/dev/vdc1 (xfs)"),
            ("/srv", "/dev/loop3", "squashfs", "/dev/loop3 (squashfs)"),
            // `mount --bind` of a directory of `/`.
            ("/srv", "/dev/vda3", "ext4", "/dev/vda3 (ext4)"),
            ("/srv", "tmpfs", "tmpfs", "tmpfs"),
            ("/srv", "none", "tmpfs", "tmpfs"),
            ("/srv", "scratch", "tmpfs", "scratch (tmpfs)"),
            // The other machine's place can have the same name.
            ("/srv", "box:/srv", "nfs4", "box:/srv (nfs4)"),
            ("/srv", "ann@box:", "fuse.sshfs", "ann@box: (fuse.sshfs)"),
            ("/srv/data", "tmpfs", "tmpfs", "tmpfs"),
            ("/srv/data", "/dev/vdc1", "ext4", "/dev/vdc1 (ext4)"),
            ("/srv/data", "box:/x", "nfs4", "box:/x (nfs4)"),
        ] {
            let top = format!("{source} /srv {kind} rw");
            let own = format!("/dev/vdb1 {place} ext4 rw");
            let both = format!("{own};{top}");
            let shown = if place == "/srv" {
                shown.to_string()
            } else {
                format!("a directory of {shown}, which was mounted at /srv")
            };
            let point = |has: &str| {
                let what = format!("{place} was {shown}, {has} at {place}: {go}");
                let risk = format!(
                    "what was in the ext4 on vdb1 itself isn't in this backup: it must come from \
                     another one.  The files from {place} go into it instead; {HALFWAY}"
                );
                [(what, risk)]
            };
            let hid = point("on top of the ext4 on vdb1 that /etc/fstab has");
            let instead = point("and /etc/fstab has the ext4 on vdb1");
            // By either list, or both.
            let mut f = over(place, "ext4", &both, 12);
            assert_eq!(not_mounted(&f), hid, "{source}");
            by_df(&mut f, source, "/srv", kind);
            assert_eq!(not_mounted(&f), hid, "{source}");
            f.mounts = Found::Absent;
            assert_eq!(not_mounted(&f), instead);
            // With neither nobody can say.
            f.df = Found::Absent;
            let got = not_mounted(&f);
            assert_eq!(got.len(), 1);
            assert!(got[0].0.starts_with("not known: whether"), "{got:?}");
            // What fstab has wasn't there at all, as with `noauto`.
            let mut f = over(place, "ext4", &top, 12);
            by_df(&mut f, source, "/srv", kind);
            assert_eq!(not_mounted(&f), instead);
            // The other way round nothing is hidden.
            let f = over(place, "ext4", &format!("{top};{own}"), 12);
            assert_eq!(not_mounted(&f), []);
        }
        // The one above has a place of its own, and what it hides has another.
        for (top, n) in [("tmpfs /srv tmpfs rw", 1), ("box:/x /srv nfs4 rw", 2)] {
            let mounts = format!("/dev/vdb1 /srv/data ext4 rw;{top}");
            let mut f = over("/srv/data", "ext4", &mounts, 12);
            below(&mut f, "srv", 3);
            let all = not_mounted(&f);
            assert_eq!(all.len(), n);
            assert!(all[n - 1].0.starts_with("/srv/data was a directory of "));
        }
        // Without `df` two records are at odds here, and that is told of already.
        let f = over("/srv", "ext4", "/dev/vda3 /srv ext4 rw", 12);
        assert_eq!(not_mounted(&f), []);
        let what = "not known: what was mounted at /srv";
        assert_eq!(points(&made(&f, &[]), "not_known")[0][1], what);
        // The rest of the point.
        let v = made(&over("/srv", "ext4", "tmpfs /srv tmpfs rw", 12), &[]);
        let [head, _, told, _] = point(&v, "not_mounted");
        assert_eq!(head, "stop, left_out, log, Mondo's log [] []");
        let why = "Mondo saves what is on top, and `load` mounts what /etc/fstab says";
        assert_eq!(told, why);
    }

    #[test]
    fn what_was_on_top_is_told_of_for_every_file_system() {
        // autorewritten
        for kind in ["ext2", "ext3", "ext4", "xfs", "vfat", "f2fs", "nilfs2"] {
            let mounts = format!("/dev/vdb1 /srv {kind} rw; tmpfs /srv tmpfs rw");
            let (what, risk) = not_mounted(&over("/srv", kind, &mounts, 1)).remove(0);
            assert!(what.ends_with(&format!(" go into that {kind}")), "{what}");
            let own = format!("what was in the {kind} on vdb1 itself isn't in this backup");
            assert!(risk.starts_with(&own), "{risk}");
        }
        // Of the system's own places, and a volume by its name.
        let mut f = deb();
        mount(&mut f, "tmpfs /boot tmpfs rw");
        here(&mut f.df).retain(|d| d.target != "/boot");
        assert!(not_mounted(&f)[0].0.contains("the ext4 on vda1 that"));
        let mut f = ubuefi();
        mount(&mut f, "/dev/sda1 /boot/efi vfat rw");
        here(&mut f.df).retain(|d| d.target != "/boot/efi");
        assert!(not_mounted(&f)[0].0.contains("the vfat on vda1 that"));
        let mut f = rlvm();
        data_group(&mut f, "data", &["all"]);
        row(&mut f, &format!("/dev/mapper/data-all /data ext4 lvm {ID}"));
        line(&mut f, "/dev/data/all /data ext4 defaults 2");
        below(&mut f, "data", 12);
        mount(&mut f, "/dev/mapper/data-all /data ext4 rw");
        assert_eq!(not_mounted(&f), []);
        mount(&mut f, "tmpfs /data tmpfs rw");
        assert!(not_mounted(&f)[0].0.contains(" on data/all that"));
    }

    /// Nothing is claimed that isn't so, or that the log doesn't have.
    #[test]
    fn an_ordinary_mount_is_nothing_on_top() {
        // autorewritten
        let own = "/dev/vdb1 /srv ext4 rw";
        let top = "tmpfs /srv tmpfs rw";
        let auto = "systemd-1 /srv autofs rw,fd=40,direct";
        for mounts in [
            "OWN",
            "OWN; OWN",
            // A directory of its own over it.
            "OWN; OWN,noatime",
            // Made at the first look, or later than the list.
            "AUTO; OWN",
            "AUTO",
            // It is over something else, there or further up.
            "TOP; OWN",
            "TOP; AUTO",
            // Further down, and beside it.
            "OWN; tmpfs /srv/tmp tmpfs rw",
            "OWN; tmpfs /srv2 tmpfs rw",
            // Told of by `not_known`: the log doesn't have it.
            "",
            // That can be a name of its own.
            "/dev/disk/by-uuid/ID /srv ext4 rw",
            // These show its own files.
            "OWN; overlay /srv overlay rw,lowerdir=/srv,upperdir=/var/a,workdir=/var/b",
            "OWN; /srv/.enc /srv fuse.gocryptfs rw",
            "OWN; /srv:/mnt/b /srv fuse.mergerfs rw",
        ] {
            let names = [("OWN", own), ("TOP", top), ("AUTO", auto), ("ID", ID)];
            let all = names
                .iter()
                .fold(mounts.to_string(), |m, (n, text)| m.replace(n, text));
            assert_eq!(not_mounted(&over("/srv", "ext4", &all, 12)), [], "{mounts}");
        }
        // One further up that fstab has too.
        for (spec, kind) in [("tmpfs", "tmpfs"), ("box:/x", "nfs")] {
            let up = format!("{spec} /srv {kind} rw");
            let f = over("/srv/data", "ext4", &up, 12);
            assert_eq!(not_mounted(&with_lines(f, &up)), []);
        }
        // An overlay of others is one, and so is what `df` alone has.
        let dirs = "lowerdir=/mnt/a,upperdir=/mnt/b,workdir=/mnt/c";
        let other = format!("{own}; overlay /srv overlay rw,{dirs}");
        assert_eq!(not_mounted(&over("/srv", "ext4", &other, 12)).len(), 1);
        // `df` has its own numbers there: then the other list is damaged.
        for top in ["/dev/vdc1 /srv ext4 rw", top] {
            for mounts in [&*format!("{own}; {top}"), top] {
                let mut f = over("/srv", "ext4", mounts, 12);
                by_df(&mut f, "/dev/vdb1", "/srv", "ext4");
                assert_eq!(not_mounted(&f), []);
            }
        }
        let mut f = over("/srv", "ext4", own, 12);
        by_df(&mut f, "/dev/vda1", "/srv", "ext4");
        assert_eq!(not_mounted(&f), []);
        assert!(all_open(&made(&f, &[])).contains(&"not_known"));
        // One further up that only `df` has: the other list has lost it.
        let mut f = over("/srv/data", "ext4", "/dev/vdb1 /srv/data ext4 rw", 12);
        by_df(&mut f, "tmpfs", "/srv", "tmpfs");
        assert_eq!(not_mounted(&f).len(), 1);
        // With it `df` has lost the numbers of what is on top of that.
        mount(&mut f, top);
        here(&mut f.mounts).rotate_right(1);
        assert_eq!(not_mounted(&f), []);
        // An older `df` has numbers for both: then the order decides.
        for (first, last, some) in [(own, top, 1), (top, own, 0)] {
            let mut f = over("/srv", "ext4", &format!("{first}; {last}"), 12);
            by_df(&mut f, "/dev/vdb1", "/srv", "ext4");
            by_df(&mut f, "tmpfs", "/srv", "tmpfs");
            assert_eq!(not_mounted(&f).len(), some);
        }
        // What is mounted over `/` hides nothing from a program that runs already (run).
        for over in ["tmpfs / tmpfs rw", "/dev/vdc1 / ext4 rw"] {
            let mut f = deb();
            mount(&mut f, over);
            assert_eq!(not_mounted(&f), []);
            here(&mut f.df)[0].device = over.split_once(' ').unwrap().0.into();
            assert_eq!(not_mounted(&f), []);
        }
    }

    /// `load` doesn't mount this one, where something else on a btrfs was mounted by hand.
    #[test]
    fn nothing_goes_into_what_load_leaves_out() {
        // autorewritten
        let all = [ON_ROOTFS, ("/mnt/x", "", "subvolid=300,subvol=/@x")];
        for (places, left) in [(&all[..], 0), (&all[..1], 1)] {
            let mut f = on_btrfs(places);
            data_disk(&mut f, "/srv", "ext4");
            mount(&mut f, "tmpfs /srv tmpfs rw");
            below(&mut f, "srv", 12);
            assert_eq!(not_mounted(&f).len(), 1);
            here(&mut f.fstab).last_mut().unwrap().options = "noauto".into();
            assert_eq!(not_mounted(&f).len(), left);
        }
    }

    /// Some of it can be in the backup from another place.
    #[test]
    fn what_was_hidden_can_have_been_seen_elsewhere() {
        // autorewritten
        let own = "/dev/vdb1 /srv ext4 rw; /dev/vdb1 /mnt/b ext4 rw; /dev/vdb1 /mnt/c ext4 rw";
        let mut f = over("/srv", "ext4", &format!("{own}; tmpfs /srv tmpfs rw"), 12);
        let risk = |f: &Facts| not_mounted(f).pop().unwrap().1;
        let none = "what was in the ext4 on vdb1 itself isn't in this backup";
        assert!(risk(&f).starts_with(none));
        let some = |places: &str| {
            format!(
                "of the ext4 on vdb1 itself this backup has only what was to be seen at {places}.  \
                 The files from /srv go into it instead; {HALFWAY}"
            )
        };
        below(&mut f, "mnt/b", 40);
        assert_eq!(risk(&f), some("/mnt/b"));
        below(&mut f, "mnt/c", 40);
        assert_eq!(risk(&f), some("/mnt/b and /mnt/c"));
        // But not if that was hidden too.
        mount(&mut f, "tmpfs /mnt tmpfs rw");
        assert!(risk(&f).starts_with(none));
    }

    /// Without files there `mount_empty` has it, and says why.
    #[test]
    fn what_was_on_top_can_have_had_no_files() {
        // autorewritten
        let was = "during the backup /srv/data was";
        let above = "a directory of /dev/vdc1 (ext4), which was mounted at /srv";
        for (top, why) in [
            ("", "it was mounted, but".to_string()),
            ("tmpfs /srv/data tmpfs rw", format!("{was} tmpfs, so")),
            ("/dev/vdc1 /srv ext4 rw", format!("{was} {above}, so")),
        ] {
            let mounts = format!("/dev/vdb1 /srv/data ext4 rw;{top}");
            let v = made(&over("/srv/data", "ext4", &mounts, 0), &["vdb.use=yes"]);
            assert_eq!(points(&v, "not_mounted").len(), 0);
            let rest = "the backup has no files of it, and nothing shows whether there were any";
            assert_eq!(told(&v, "mount_empty", "why"), format!("{why} {rest}"));
        }
    }

    /// What was larger can fill what is there now: that is counted where it goes.
    #[test]
    fn the_room_counts_what_was_on_top() {
        let mounts = "/dev/vdb1 /srv ext4 rw; /dev/vdc1 /srv ext4 rw";
        let mut f = over("/srv", "ext4", mounts, 500_000);
        assert!(!all_open(&made(&f, &[])).contains(&"may_not_fit"));
        f.names.sets.insert(vec!["srv".into()], 200);
        let v = made(&f, &[]);
        assert!(told(&v, "may_not_fit", "what").contains("/srv"));
        assert_eq!(points(&v, "not_mounted").len(), 1);
    }

    // ---- a btrfs

    /// Each has its own side of it: where the subvolume's files go, and what is lost below.
    #[test]
    fn a_subvolume_on_top_of_an_ext4_is_told_of_from_both_sides() {
        // autorewritten
        let mut f = on_btrfs(&[ON_ROOTFS]);
        data_disk(&mut f, "/srv", "ext4");
        mount(&mut f, "/dev/vdb1 /srv ext4 rw");
        mount(&mut f, "/dev/vda3 /srv btrfs rw,subvolid=260,subvol=/@srv");
        below(&mut f, "srv", 12);
        assert!(told(&made(&f, &[]), "mount_empty", "what").contains("subvolume @srv"));
        let want = "/srv was /dev/vda3 (btrfs), on top of the ext4 on vdb1 that ";
        assert!(not_mounted(&f)[0].0.starts_with(want));
        assert_eq!(not_mounted(&f).len(), 1);
    }

    /// What was on top of a btrfs's own place is told of there, and once.
    #[test]
    fn what_was_on_top_of_a_btrfs_is_told_of_once() {
        // autorewritten
        let srv = ("/srv", "subvol=@srv", "subvolid=260,subvol=/@srv");
        for (source, kind) in [("tmpfs", "tmpfs"), ("/dev/vdc1", "xfs")] {
            let mut f = on_btrfs(&[ON_ROOTFS, srv]);
            below(&mut f, "srv", 12);
            assert_eq!(points(&made(&f, &[]), "subvolume_differs").len(), 0);
            mount(&mut f, &format!("{source} /srv {kind} rw"));
            here(&mut f.df).retain(|d| d.target != "/srv");
            by_df(&mut f, source, "/srv", kind);
            let what = point(&made(&f, &[]), "subvolume_differs")[1].clone();
            assert!(what.contains("/srv"), "{what}");
            assert_eq!(not_mounted(&f), [], "{source}");
        }
    }

    /// `btrfs` knows which files each place of it has.
    #[test]
    fn another_place_of_a_btrfs_is_told_of_where_it_has_the_same_files() {
        // autorewritten
        // The same subvolume, so its files are there twice.
        let place = |at| (at, "", ON_ROOTFS.2);
        let mut f = on_btrfs(&[ON_ROOTFS, place("/mnt/x"), place("/mnt/y")]);
        let twice = |f: &Facts| {
            let v = made(f, &[]);
            assert_eq!(points(&v, "not_mounted").len(), 0);
            noted(&v, "mounted_twice").concat()
        };
        let told = |places: &str| {
            format!(
                "mounted in a second place too: {places}.  What the backup has from there \
                 becomes files of their own"
            )
        };
        assert_eq!(twice(&f), told("/dev/vda3 at /mnt/x, /dev/vda3 at /mnt/y"));
        // Hidden, so what the backup has from there is the others'.
        for (at, left) in [
            ("/mnt/x", told("/dev/vda3 at /mnt/y")),
            ("/mnt/y", String::new()),
        ] {
            mount(&mut f, &format!("tmpfs {at} tmpfs rw"));
            here(&mut f.df).retain(|d| d.target != at);
            assert_eq!(twice(&f), left);
        }
        // With another disk's second place it has nothing to do.
        data_disk(&mut f, "/srv", "ext4");
        for at in ["srv", "export"] {
            mount(&mut f, &format!("/dev/vdb1 /{at} ext4 rw"));
            below(&mut f, at, 12);
        }
        assert_eq!(twice(&f), told("/dev/vdb1 at /export"));
    }
}
