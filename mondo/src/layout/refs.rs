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

/// `mount`'s lines for the devices of the layout, and what `load` needs beside them.
fn mounts(work: &mut Work<'_>) -> Vec<Value> {
    // autorewritten
    const LOG: &str = "mount in Mondo's log";
    let mut out = Vec::new();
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
            add_mount(work, &mut out, m, &name, (Whence::Log, LOG));
        }
    }
    for (name, target, options) in btrfs::not_shown(work, &out) {
        let lv = work.volumes.lvs.iter().find(|l| l.name == name);
        let path = lv.map_or_else(|| name.clone(), |l| format!("mapper/{}", l.dm_name));
        let m = Mounted {
            source: format!("/dev/{path}"),
            target,
            fstype: work.contents[&name].kind.clone(),
            options,
        };
        add_mount(work, &mut out, &m, &name, (Whence::File, "/etc/fstab"));
    }
    out
}

/// M, a mount of the device NAME, as the next of MOUNTS, the layout's.
fn add_mount(
    work: &mut Work<'_>,
    mounts: &mut Vec<Value>,
    m: &Mounted,
    name: &str,
    (from, source): (Whence, &str),
) {
    // autorewritten
    let path = format!("/storage/mounts/{}", mounts.len());
    work.marks.value(path, from, source);
    let mount = Obj::new()
        .set("source", m.source.as_str())
        .set("device", name)
        .set("target", m.target.as_str())
        .set("fstype", m.fstype.as_str())
        .set("options", m.options.as_str())
        .set_some("root", btrfs::root_at(work, name, &m.target));
    mounts.push(mount.build());
}

#[cfg(test)]
mod tests {
    use super::super::Found;
    use super::super::fdisk::TableKind;
    use super::super::mountlist::RowSize;
    use super::super::testing::*;
    use super::*;

    const ID: &str = "48334649-cf12-462e-ac15-000000000001";
    /// What GRUB puts before the words of its own.
    const IMAGE: &str = "BOOT_IMAGE=/boot/vmlinuz-6.8.0-149-generic";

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

    /// With the device's number damaged, `/` seemed to be on `/boot`'s device.
    #[test]
    fn a_line_of_mount_against_df_is_told_of() {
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
            let mut all = v.arr_at(&["mondo", "open"]).iter();
            let one = all
                .find(|o| o.get_str("code") == Some("not_known"))
                .unwrap();
            assert_eq!(
                one.get_str("what"),
                Some("not known: what was mounted at /")
            );
            let why = format!("`mount` in Mondo's log has vda1, but {by} has vda3");
            assert_eq!(one.get_str("why"), Some(&why[..]));
        }
        // Something mounted over another is there twice, and `df` has the last.
        let mut f = deb();
        mount(&mut f, "/dev/vda1 / ext4 rw");
        assert!(!open(&made(&f, &[])).contains(&"not_known"));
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
            for dev in ["", "mapper/", "disk/by-id/dm-name-"] {
                let dev = match dev {
                    "" => format!("/dev/{vg}/home"),
                    _ => format!("/dev/{dev}{vg}-home"),
                };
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
                let want = ["not_known", "not_mounted", "xfs_features"];
                assert_eq!(open(&v), want, "{dev}");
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
                f.cmdline = Found::Here(cmdline(&format!("{IMAGE} root={spec} ro")));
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

    /// udev's link to the mapped device NAME.
    fn by_id(name: &str) -> String {
        format!("{}{name}", volumes::BY_NAME)
    }

    #[test]
    fn names_that_a_new_disk_may_not_have_are_left_to_the_user() {
        let mut f = deb();
        here(&mut f.fstab)[0].spec = "/dev/vda3".into();
        assert_eq!(open(&made(&f, &[])), ["device_name", "ext_features"]);
        let image = "BOOT_IMAGE=/vmlinuz-6.1.0-58-amd64";
        f.cmdline = Found::Here(cmdline(&format!("{image} root=/dev/vda3 ro")));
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
        here(&mut f.fstab)[5].options = "defaults,nofail".into();
        let v = made(&f, &[]);
        assert_eq!(open(&v), ["ext_features", "mount_missing"]);
        let mut all = v.arr_at(&["mondo", "open"]).iter();
        let missing = all.find(|o| o.get_str("code") == Some("mount_missing"));
        assert_eq!(missing.unwrap().get_str("level"), Some("loss"));
        assert!(at(&v, "/storage/fstab/5/resolves_to").is_null());
        let text = missing.unwrap().get_str("why").unwrap();
        assert!(
            text.ends_with(
                "Mondo left UUID=99999999-2222-3333-4444-555555555555 out: no such device"
            ),
            "{text}"
        );

        let mut f = deb();
        here(&mut f.fstab)[1].spec = lost.into();
        here(&mut f.mountlist).remove(1);
        refused(&f, &[], "reference", "line 2, names UUID=99999999");
        let mut f = deb();
        here(&mut f.fstab).remove(0);
        refused(&f, &[], "reference", "no line for /");
    }

    /// The system starts without it.  But the files that are there can be its own,
    /// and then they were on a disk that isn't made: an encrypted one, say, that
    /// Mindi has left out.
    #[test]
    fn files_where_a_disk_is_missing_go_above_only_if_the_log_says_that_they_were_there() {
        let lost = "UUID=99999999-2222-3333-4444-555555555555";
        let with = |options: &str| {
            let mut f = deb();
            line(&mut f, &format!("{lost} /data ext4 {options}"));
            below(&mut f, "data", 5000);
            f
        };
        for options in ["nofail", "noauto", "defaults,noauto,user"] {
            assert_eq!(
                open(&made(&with(options), &[])),
                ["ext_features", "mount_missing"]
            );
        }
        refused(&with("defaults"), &[], "reference", "line 6, names");

        // Something was, or can have been.
        for m in [
            "/dev/mapper/secret /data ext4 rw",
            "systemd-1 /data autofs rw",
        ] {
            let mut f = with("nofail");
            mount(&mut f, m);
            let s = stopped(&f, &[]);
            assert!(
                ["reference", "luks"].contains(&s.why.code),
                "{}",
                s.why.text
            );
        }
        let mut f = with("nofail");
        mount(&mut f, "systemd-1 /data autofs rw");
        refused(&f, &[], "reference", ", though systemd-1 was there");
        let no_list = "without the log's list of mounts it can't be told what they were on";
        refused(&no_log(with("nofail")), &[], "reference", no_list);
        // Half a list is none.
        let mut f = with("nofail");
        here(&mut f.mounts).retain(|m| m.target != "/");
        refused(&f, &[], "reference", no_list);

        // The system's own directories must come back whatever fstab says.
        let mut f = deb();
        line(&mut f, &format!("{lost} /var ext4 nofail"));
        refused(&f, &[], "reference", "for /var, which nothing");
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
        // Whether that swap file was in use only the log says.
        assert_eq!(open(&made(&f, &[])), ["ext_features", "not_known"]);
        let mut file = here(&mut f.swaps)[0].clone();
        file.path = "/swapfile".into();
        here(&mut f.swaps).push(file);
        let v = made(&f, &[]);
        assert_eq!(open(&v), ["ext_features"]);
        for i in 5..11 {
            assert!(at(&v, &format!("/storage/fstab/{i}/resolves_to")).is_null());
        }
    }

    /// Mondo keeps a copy of fstab: the only thing to hold most of it against.
    #[test]
    fn fstab_is_held_against_mondos_copy() {
        let mut f = deb();
        f.fstab_copy = f.fstab.clone();
        assert_eq!(open(&made(&f, &[])), ["ext_features"]);
        here(&mut f.fstab)[1].options = "noauto".into();
        here(&mut f.fstab_copy).pop();
        let v = made(&f, &[]);
        assert_eq!(open(&v), ["ext_features", "fstab_differs"]);
        let mut all = v.arr_at(&["mondo", "open"]).iter();
        let o = all.find(|o| o.get_str("code") == Some("fstab_differs"));
        let what = o.unwrap().get_str("what").unwrap();
        let line = |options: &str| format!("`UUID={BOOT} /boot ext4 {options} 0 2` (vda1)");
        let both = [line("noauto"), line("defaults")];
        assert!(both.iter().all(|l| what.contains(l)), "{what}");
        assert_eq!(
            o.unwrap().at(&["paths", "0"]),
            Some(&"/storage/fstab".into())
        );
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
        assert_eq!(open(&made(&f, &[])), ["ext_features", "running_kernel"]);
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
        let point = |v: &Value| {
            let mut all = v.arr_at(&["mondo", "open"]).iter();
            let o = all.find(|o| o.get_str("code") == Some("not_mounted"));
            let get = |k| o.unwrap().get_str(k).unwrap().to_string();
            (get("what"), get("level"), get("risk"))
        };
        let (what, level, risk) = point(&v);
        assert_eq!(
            what,
            "mounted, but not by /etc/fstab: /dev/vdb at /mnt/work"
        );
        // There may be no room for them.
        assert_eq!(level, "stop");
        assert!(risk.ends_with("the restore stops halfway"), "{risk}");
        // The layout's mounts are those of its own devices.
        assert_eq!(v.arr_at(&["storage", "mounts"]).len(), 2);
        // `df` has it too.
        f.mounts = Found::Absent;
        free(&mut f, "/dev/vdb", "/mnt/work", 1000, 10, 990);
        let v = made(&f, &[]);
        assert_eq!(open(&v), ["ext_features", "not_known", "not_mounted"]);
        assert_eq!(point(&v).0, what);
        assert_eq!(v.arr_at(&["storage", "mounts"]).len(), 0);
        // With neither nobody can say.
        f.df = Found::Absent;
        let (what, level, _) = point(&made(&f, &[]));
        assert!(
            what.starts_with("not known: whether something was mounted"),
            "{what}"
        );
        let (what, ..) = point(&made(&no_log(f.clone()), &[]));
        let want = "not known: whether the machine had more disks, and whether something was";
        assert!(what.starts_with(want), "{what}");
        assert_eq!(level, "stop");

        // A tag in the wrong case is none, to `mount` too.
        let mut f = deb();
        here(&mut f.fstab)[1].spec = format!("uuid={BOOT}");
        assert_eq!(open(&made(&f, &[])), ["ext_features", "not_mounted"]);
        // As the snap of Firefox does it: its files are the system's own.
        let mut f = ubuefi();
        let snap = "/var/snap/firefox/common/host-hunspell";
        mount(&mut f, &format!("/dev/vda2 {snap} ext4 ro,noexec"));
        below(&mut f, &snap[1..], 9);
        let v = made(&f, &[]);
        assert_eq!(open(&v), ["efi_entry", "ext_features"]);
        let mut all = v.arr_at(&["mondo", "notes"]).iter();
        let n = all.find(|n| n.get_str("code") == Some("mounted_twice"));
        let text = n.unwrap().get_str("text").unwrap();
        assert!(
            text.contains(&format!(": /dev/vda2 at {snap}.  ")),
            "{text}"
        );
        // But not if it is nowhere else.
        here(&mut f.mounts).retain(|m| m.target != "/");
        here(&mut f.df).retain(|d| d.target != "/");
        assert!(open(&made(&f, &[])).contains(&"not_mounted"));
        let mut f = deb();
        here(&mut f.fstab).retain(|l| l.fstype != "swap");
        let v = made(&f, &[]);
        assert!(notes(&v).contains(&"swap_unused"));
        assert_eq!(open(&v), ["ext_features"]);
    }

    /// WHAT and RISK of V's points `not_mounted`.
    fn not_mounted(v: &Value) -> Vec<(&str, &str)> {
        let all = v.arr_at(&["mondo", "open"]).iter();
        let all = all.filter(|o| o.get_str("code") == Some("not_mounted"));
        let get = |o: &'_ Value, k| o.get_str(k).map(ToString::to_string);
        assert!(
            all.clone()
                .all(|o| get(o, "level").as_deref() == Some("stop"))
        );
        all.map(|o| (o.get_str("what").unwrap(), o.get_str("risk").unwrap()))
            .collect()
    }

    fn note<'a>(v: &'a Value, code: &str) -> Option<&'a str> {
        let mut all = v.arr_at(&["mondo", "notes"]).iter();
        let n = all.find(|n| n.get_str("code") == Some(code));
        n.and_then(|n| n.get_str("text"))
    }

    /// `load` binds nothing, so what the backup has from the second place is
    /// written once more, into the file system above.
    #[test]
    fn a_second_place_with_much_in_it_can_fill_the_disk() {
        type Change<'a> = &'a dyn Fn(&mut Facts);
        let whole = "/dev/vdb1 at /export";
        let bound = "/srv/a at /export";
        let by_fstab = |f: &mut Facts| {
            line(f, "/srv/a /export none defaults,bind");
            mount(f, "/dev/vdb1 /export ext4 rw,relatime");
        };
        let by_hand = |f: &mut Facts| mount(f, "/dev/vdb1 /export ext4 rw,relatime");
        for (how, shown) in [(&by_hand as Change<'_>, whole), (&by_fstab, bound)] {
            for (files, bigs, stops) in [
                (0, 0, None),
                (1, 0, Some(false)),
                (999, 0, Some(false)),
                (1000, 0, Some(true)),
                (500_000, 0, Some(true)),
                // Ten disks of virtual machines.
                (10, 1, Some(true)),
            ] {
                let mut f = deb();
                data_disk(&mut f, "/srv");
                below(&mut f, "srv", 500_000);
                mount(&mut f, "/dev/vdb1 /srv ext4 rw,relatime");
                how(&mut f);
                below(&mut f, "export", files);
                if bigs > 0 {
                    f.names.bigs.insert("export".into(), bigs);
                }
                let v = made(&f, &[]);
                let note = note(&v, "mounted_twice");
                let got = not_mounted(&v);
                match stops {
                    Some(true) => {
                        let what = format!("mounted in a second place too: {shown}");
                        let risk = "those files go into the file system above it once more; if \
                                    they don't fit there, the restore stops halfway";
                        assert_eq!(got, [(what.as_str(), risk)], "{files}");
                        assert_eq!(note, None);
                    }
                    Some(false) => {
                        assert_eq!(got, []);
                        let want = format!("mounted in a second place too: {shown}.  ");
                        assert!(note.unwrap().starts_with(&want), "{note:?}");
                    }
                    None => assert_eq!((got, note), (vec![], None)),
                }
            }
        }
        // A line for a bind mount that wasn't there: these files are its own.
        let mut f = deb();
        line(&mut f, "/srv/a /export none bind,noauto");
        below(&mut f, "export", 5000);
        let v = made(&f, &[]);
        assert_eq!((not_mounted(&v), note(&v, "mounted_twice")), (vec![], None));
        // Without the log's list nobody knows, and `df` leaves them out.
        f.mounts = Found::Absent;
        assert_eq!(
            not_mounted(&made(&f, &[]))[0].0,
            "mounted in a second place too: /srv/a at /export"
        );
    }

    /// `/dev/vdb1` with ext4 for F, at MOUNT by fstab.
    fn data_disk(f: &mut Facts, mount: &str) {
        row(f, &format!("/dev/vdb1 {mount} ext4 1048576 {ID}"));
        line(f, &format!("/dev/vdb1 {mount} ext4 defaults,nofail 2"));
        let table = TableKind::Dos;
        let vdb = disk(
            "/dev/vdb",
            12_884_901_888,
            table,
            "11223344",
            &["1 2048 2097152 83"],
        );
        here(&mut f.fdisk)[1] = vdb;
    }

    /// `load` mounts no share, whether fstab has it or not.
    #[test]
    fn a_share_with_files_in_the_backup_is_told_of() {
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
                // Mounted, but empty, or left out of the backup.
                mount(&mut f, &format!("{source} /srv {kind} rw"));
                below(&mut f, "srv", 0);
                let v = made(&f, &[]);
                assert_eq!((open(&v), notes(&v)), (open(&quiet), notes(&quiet)));
                below(&mut f, "srv", 12);
                let what = format!("a share that was mounted: {source} at /srv");
                let risk = "its files go into the file system above it, and are hidden there \
                            when it is mounted again; if they don't fit there, the restore stops \
                            halfway";
                let want = [(what.as_str(), risk)];
                assert_eq!(not_mounted(&made(&f, &[])), want);
                // `df` alone has it too.
                f.mounts = Found::Absent;
                free(&mut f, source, "/srv", 1000, 10, 990);
                here(&mut f.df)[2].kind = kind.into();
                assert_eq!(not_mounted(&made(&f, &[])), want);
                // With neither only fstab can say it.
                f.df = Found::Absent;
                let v = made(&f, &[]);
                let got = not_mounted(&v);
                assert_eq!(got.contains(&want[0]), listed, "{kind}");
                assert!(got.iter().any(|g| g.0.starts_with("not known: whether")));
            }
        }
    }

    /// `data_disk` with KIND at PLACE, FILES from there, and the lines MOUNTS.
    fn over(place: &str, kind: &str, mounts: &[&str], files: u64) -> Facts {
        let mut f = deb();
        data_disk(&mut f, place);
        here(&mut f.mountlist).last_mut().unwrap().format = kind.into();
        here(&mut f.fstab).last_mut().unwrap().fstype = kind.into();
        for m in mounts {
            mount(&mut f, m);
        }
        below(&mut f, &place[1..], files);
        f
    }

    /// The same mounts as `df` has them: only what can be seen has numbers.
    fn by_df(f: &mut Facts, source: &str, at: &str, kind: &str) {
        free(f, source, at, 1000, 10, 990);
        here(&mut f.df).last_mut().unwrap().kind = kind.into();
    }

    /// The backup has the files of what was on top.  That was said of a btrfs alone.
    #[test]
    fn what_was_mounted_on_top_of_a_place_in_fstab_is_told_of() {
        let risk = "what was in the ext4 on vdb1 itself isn't in this backup: it must come from \
                    another one.  The files from /srv go into it instead; if they don't fit \
                    there, the restore stops halfway";
        for (source, kind, shown) in [
            ("/dev/vdc1", "xfs", "/dev/vdc1 (xfs)"),
            ("/dev/loop3", "squashfs", "/dev/loop3 (squashfs)"),
            // `mount --bind` of a directory of `/`.
            ("/dev/vda3", "ext4", "/dev/vda3 (ext4)"),
            ("tmpfs", "tmpfs", "tmpfs"),
            ("none", "tmpfs", "tmpfs"),
            ("scratch", "tmpfs", "scratch (tmpfs)"),
            // The other machine's place can have the same name.
            ("box:/srv", "nfs4", "box:/srv (nfs4)"),
            ("ann@box:/srv", "fuse.sshfs", "ann@box:/srv (fuse.sshfs)"),
        ] {
            let top = format!("{source} /srv {kind} rw");
            let own = "/dev/vdb1 /srv ext4 rw";
            let go = "the files that the backup has from there go into that ext4";
            let hid = format!(
                "/srv was {shown}, on top of the ext4 on vdb1 that /etc/fstab has at /srv: {go}"
            );
            let instead =
                format!("/srv was {shown}, and /etc/fstab has the ext4 on vdb1 at /srv: {go}");
            let mut f = over("/srv", "ext4", &[own, &top], 12);
            // By either list, or both.
            assert_eq!(not_mounted(&made(&f, &[])), [(&hid[..], risk)], "{source}");
            by_df(&mut f, source, "/srv", kind);
            assert_eq!(not_mounted(&made(&f, &[])), [(&hid[..], risk)], "{source}");
            f.mounts = Found::Absent;
            assert_eq!(not_mounted(&made(&f, &[])), [(&instead[..], risk)]);
            // With neither nobody can say.
            f.df = Found::Absent;
            let v = made(&f, &[]);
            let got = not_mounted(&v);
            assert_eq!(got.len(), 1);
            assert!(got[0].0.starts_with("not known: whether"), "{got:?}");
            // What fstab has wasn't there at all, as with `noauto`.
            let mut f = over("/srv", "ext4", &[&top], 12);
            by_df(&mut f, source, "/srv", kind);
            assert_eq!(not_mounted(&made(&f, &[])), [(&instead[..], risk)]);
        }
        // Without `df` two records are at odds here, and that is told of already.
        let f = over("/srv", "ext4", &["/dev/vda3 /srv ext4 rw"], 12);
        let v = made(&f, &[]);
        assert_eq!(not_mounted(&v), []);
        let all = v.arr_at(&["mondo", "open"]).iter();
        let mut what = all.filter_map(|o| o.get_str("what"));
        assert!(what.any(|w| w == "not known: what was mounted at /srv"));
    }

    #[test]
    fn what_was_on_top_is_told_of_for_every_file_system() {
        for kind in ["ext2", "ext3", "ext4", "xfs", "vfat", "f2fs", "nilfs2"] {
            let own = format!("/dev/vdb1 /srv {kind} rw");
            let f = over("/srv", kind, &[&own, "tmpfs /srv tmpfs rw"], 12);
            let v = made(&f, &[]);
            let [(what, risk)] = not_mounted(&v)[..] else {
                panic!("{kind}");
            };
            assert!(what.ends_with(&format!(" go into that {kind}")), "{what}");
            let own = format!("what was in the {kind} on vdb1 itself isn't in this backup");
            assert!(risk.starts_with(&own), "{risk}");
        }
        // Of the system's own places, and a volume by its name.
        let mut f = deb();
        mount(&mut f, "tmpfs /boot tmpfs rw");
        here(&mut f.df).retain(|d| d.target != "/boot");
        let v = made(&f, &[]);
        assert!(
            not_mounted(&v)[0].0.contains("the ext4 on vda1 that"),
            "{:?}",
            not_mounted(&v)
        );
        let mut f = ubuefi();
        mount(&mut f, "/dev/sda1 /boot/efi vfat rw");
        here(&mut f.df).retain(|d| d.target != "/boot/efi");
        let v = made(&f, &[]);
        assert!(not_mounted(&v)[0].0.contains("the vfat on vda1 that"));
        let mut f = rlvm();
        data_group(&mut f, "data", &["all"]);
        row(&mut f, &format!("/dev/mapper/data-all /data ext4 lvm {ID}"));
        line(&mut f, "/dev/data/all /data ext4 defaults 2");
        below(&mut f, "data", 12);
        mount(&mut f, "/dev/mapper/data-all /data ext4 rw");
        assert_eq!(not_mounted(&made(&f, &[])), []);
        mount(&mut f, "tmpfs /data tmpfs rw");
        let v = made(&f, &[]);
        assert!(not_mounted(&v)[0].0.contains(" on data/all that"));
    }

    /// Then what fstab has further down can't be seen either.
    #[test]
    fn what_was_mounted_above_a_place_in_fstab_is_told_of() {
        let own = "/dev/vdb1 /srv/data ext4 rw";
        let go = "the files that the backup has from there go into that ext4";
        for (source, kind, shown) in [
            ("tmpfs", "tmpfs", "tmpfs"),
            ("/dev/vdc1", "ext4", "/dev/vdc1 (ext4)"),
            ("box:/x", "nfs4", "box:/x (nfs4)"),
        ] {
            let was = format!("/srv/data was a directory of {shown}, which was mounted at /srv");
            let hid =
                format!("{was}, on top of the ext4 on vdb1 that /etc/fstab has at /srv/data: {go}");
            let instead = format!("{was}, and /etc/fstab has the ext4 on vdb1 at /srv/data: {go}");
            let top = format!("{source} /srv {kind} rw");
            let mut f = over("/srv/data", "ext4", &[own, &top], 12);
            let what = |f: &Facts| -> Vec<String> {
                let v = made(f, &[]);
                not_mounted(&v).iter().map(|o| o.0.to_string()).collect()
            };
            assert_eq!(what(&f), [&hid[..]]);
            by_df(&mut f, source, "/srv", kind);
            assert_eq!(what(&f), [&hid[..]]);
            f.mounts = Found::Absent;
            assert_eq!(what(&f), [&instead[..]]);
            let f = over("/srv/data", "ext4", &[&top], 12);
            assert_eq!(what(&f), [&instead[..]]);
            // The other way round nothing is hidden.
            let f = over("/srv/data", "ext4", &[&top, own], 12);
            assert_eq!(what(&f), [""; 0]);
            // The one above has a place of its own, and what it hides has another.
            let mut f = over("/srv/data", "ext4", &[own, &top], 12);
            below(&mut f, "srv", 3);
            let all = what(&f);
            assert_eq!(all.len(), if kind == "tmpfs" { 1 } else { 2 });
            assert_eq!(all.last(), Some(&hid));
        }
    }

    /// Nothing is claimed that isn't so, or that the log doesn't have.
    #[test]
    fn an_ordinary_mount_is_nothing_on_top() {
        let own = "/dev/vdb1 /srv ext4 rw";
        let auto = "systemd-1 /srv autofs rw,fd=40,direct";
        for (why, mounts) in [
            ("alone", &[own][..]),
            ("it is there twice", &[own, own]),
            (
                "a directory of its own over it",
                &[own, "/dev/vdb1 /srv ext4 rw,noatime"],
            ),
            ("made at the first look", &[auto, own]),
            ("or later than the list", &[auto]),
            ("over something else", &["tmpfs /srv tmpfs rw", own]),
            (
                "over something else, further up",
                &["tmpfs /srv tmpfs rw", auto],
            ),
            ("further down", &[own, "tmpfs /srv/tmp tmpfs rw"]),
            ("beside it", &[own, "tmpfs /srv2 tmpfs rw"]),
            // Told of by `not_known`: the log doesn't have it.
            ("it wasn't there, nor was anything else", &[]),
            // That can be a name of its own.
            (
                "by its UUID",
                &["/dev/disk/by-uuid/48334649-cf12-462e-ac15-000000000001 /srv ext4 rw"],
            ),
            // These show its own files.
            (
                "an overlay",
                &[
                    own,
                    "overlay /srv overlay rw,lowerdir=/srv,upperdir=/var/a,workdir=/var/b",
                ],
            ),
            ("gocryptfs", &[own, "/srv/.enc /srv fuse.gocryptfs rw"]),
            ("a mergerfs", &[own, "/srv:/mnt/b /srv fuse.mergerfs rw"]),
        ] {
            let f = over("/srv", "ext4", mounts, 12);
            assert_eq!(not_mounted(&made(&f, &[])), [], "{why}");
        }
        // One further up that fstab has too.
        for (spec, kind) in [("tmpfs", "tmpfs"), ("box:/x", "nfs")] {
            let mut f = over(
                "/srv/data",
                "ext4",
                &[&format!("{spec} /srv {kind} rw")],
                12,
            );
            line(&mut f, &format!("{spec} /srv {kind} defaults"));
            assert_eq!(not_mounted(&made(&f, &[])), []);
        }
        // An overlay of others is one, and so is what `df` alone has.
        let other = "overlay /srv overlay rw,lowerdir=/mnt/a,upperdir=/mnt/b,workdir=/mnt/c";
        let f = over("/srv", "ext4", &[own, other], 12);
        assert_eq!(not_mounted(&made(&f, &[])).len(), 1);
        // `df` has its own numbers there: then the other list is damaged.
        for top in ["/dev/vdc1 /srv ext4 rw", "tmpfs /srv tmpfs rw"] {
            for mounts in [&[own, top][..], &[top]] {
                let mut f = over("/srv", "ext4", mounts, 12);
                by_df(&mut f, "/dev/vdb1", "/srv", "ext4");
                assert_eq!(not_mounted(&made(&f, &[])), []);
            }
        }
        let mut f = over("/srv", "ext4", &[own], 12);
        by_df(&mut f, "/dev/vda1", "/srv", "ext4");
        let v = made(&f, &[]);
        assert_eq!(not_mounted(&v), []);
        assert!(all_open(&v).contains(&"not_known"));
        // One further up that only `df` has: the other list has lost it.
        let mut f = over("/srv/data", "ext4", &["/dev/vdb1 /srv/data ext4 rw"], 12);
        by_df(&mut f, "tmpfs", "/srv", "tmpfs");
        assert_eq!(not_mounted(&made(&f, &[])).len(), 1);
        // With it `df` has lost the numbers of what is on top of that.
        here(&mut f.mounts).insert(
            0,
            Mounted {
                source: "tmpfs".into(),
                target: "/srv".into(),
                fstype: "tmpfs".into(),
                options: "rw".into(),
            },
        );
        assert_eq!(not_mounted(&made(&f, &[])), []);
        // An older `df` has numbers for both: then the order decides.
        let top = "tmpfs /srv tmpfs rw";
        for (mounts, some) in [([own, top], 1), ([top, own], 0)] {
            let mut f = over("/srv", "ext4", &mounts, 12);
            by_df(&mut f, "/dev/vdb1", "/srv", "ext4");
            by_df(&mut f, "tmpfs", "/srv", "tmpfs");
            assert_eq!(not_mounted(&made(&f, &[])).len(), some);
        }
        // What is mounted over `/` hides nothing from a program that runs already (run).
        for over in ["tmpfs / tmpfs rw", "/dev/vdc1 / ext4 rw"] {
            let mut f = deb();
            mount(&mut f, over);
            assert_eq!(not_mounted(&made(&f, &[])), []);
            here(&mut f.df)[0].device = over.split_once(' ').unwrap().0.into();
            assert_eq!(not_mounted(&made(&f, &[])), []);
        }
    }

    /// `load` doesn't mount this one, where something else on a btrfs was mounted by hand.
    #[test]
    fn nothing_goes_into_what_load_leaves_out() {
        let mut f = on_btrfs(&[
            ("/", "subvol=@rootfs", "subvolid=256,subvol=/@rootfs"),
            ("/mnt/x", "", "subvolid=300,subvol=/@x"),
        ]);
        data_disk(&mut f, "/srv");
        mount(&mut f, "tmpfs /srv tmpfs rw");
        below(&mut f, "srv", 12);
        assert_eq!(not_mounted(&made(&f, &[])).len(), 1);
        here(&mut f.fstab).last_mut().unwrap().options = "noauto".into();
        assert_eq!(not_mounted(&made(&f, &[])), []);
    }

    /// Some of it can be in the backup from another place.
    #[test]
    fn what_was_hidden_can_have_been_seen_elsewhere() {
        let own = "/dev/vdb1 /srv ext4 rw";
        let tops = [own, "/dev/vdb1 /mnt/b ext4 rw", "tmpfs /srv tmpfs rw"];
        let mut f = over("/srv", "ext4", &tops, 12);
        let risk = |f: &Facts| not_mounted(&made(f, &[]))[0].1.to_string();
        assert!(risk(&f).starts_with("what was in the ext4 on vdb1 itself isn't in this backup"));
        below(&mut f, "mnt/b", 40);
        let want = "of the ext4 on vdb1 itself this backup has only what was to be seen at \
                    /mnt/b.  The files from /srv go into it instead; if they don't fit there, the \
                    restore stops halfway";
        assert_eq!(risk(&f), want);
        // But not if that was hidden too.
        mount(&mut f, "tmpfs /mnt tmpfs rw");
        assert!(risk(&f).starts_with("what was in the ext4 on vdb1 itself isn't in this backup"));
    }

    /// Without files there `mount_empty` has it, and says why.
    #[test]
    fn what_was_on_top_can_have_had_no_files() {
        let why = |mounts: &[&str], place: &str| {
            let f = over(place, "ext4", mounts, 0);
            let v = made(&f, &["vdb.use=yes"]);
            assert_eq!(not_mounted(&v), []);
            told(&v, "mount_empty", "why").to_string()
        };
        let rest = "the backup has no files of it, and nothing shows whether there were any";
        let own = "/dev/vdb1 /srv/data ext4 rw";
        assert_eq!(
            why(&[own], "/srv/data"),
            format!("it was mounted, but {rest}")
        );
        assert_eq!(
            why(&[own, "tmpfs /srv/data tmpfs rw"], "/srv/data"),
            format!("during the backup /srv/data was tmpfs, so {rest}")
        );
        assert_eq!(
            why(&[own, "/dev/vdc1 /srv ext4 rw"], "/srv/data"),
            format!(
                "during the backup /srv/data was a directory of /dev/vdc1 (ext4), which was \
                 mounted at /srv, so {rest}"
            )
        );
    }

    /// What was larger can fill what is there now: that is counted where it goes.
    #[test]
    fn the_room_counts_what_was_on_top() {
        let tops = ["/dev/vdb1 /srv ext4 rw", "/dev/vdc1 /srv ext4 rw"];
        let mut f = over("/srv", "ext4", &tops, 500_000);
        assert!(!all_open(&made(&f, &[])).contains(&"may_not_fit"));
        f.names.sets.insert(vec!["srv".into()], 200);
        let v = made(&f, &[]);
        assert!(told(&v, "may_not_fit", "what").contains("/srv"));
        assert_eq!(not_mounted(&v).len(), 1);
    }

    /// Each has its own side of it: where the subvolume's files go, and what is lost below.
    #[test]
    fn a_subvolume_on_top_of_an_ext4_is_told_of_from_both_sides() {
        let mut f = on_btrfs(&[("/", "subvol=@rootfs", "subvolid=256,subvol=/@rootfs")]);
        data_disk(&mut f, "/srv");
        mount(&mut f, "/dev/vdb1 /srv ext4 rw");
        mount(&mut f, "/dev/vda3 /srv btrfs rw,subvolid=260,subvol=/@srv");
        below(&mut f, "srv", 12);
        let v = made(&f, &[]);
        assert!(told(&v, "mount_empty", "what").contains("subvolume @srv"));
        let want = "/srv was /dev/vda3 (btrfs), on top of the ext4 on vdb1 that ";
        assert!(not_mounted(&v)[0].0.starts_with(want));
        assert_eq!(not_mounted(&v).len(), 1);
    }

    /// What was on top of a btrfs's own place is told of there, and once.
    #[test]
    fn what_was_on_top_of_a_btrfs_is_told_of_once() {
        let places = [
            ("/", "subvol=@rootfs", "subvolid=256,subvol=/@rootfs"),
            ("/srv", "subvol=@srv", "subvolid=260,subvol=/@srv"),
        ];
        for (source, kind) in [("tmpfs", "tmpfs"), ("/dev/vdc1", "xfs")] {
            let mut f = on_btrfs(&places);
            below(&mut f, "srv", 12);
            let differs = |v: &Value| {
                let all = v.arr_at(&["mondo", "open"]).iter();
                let all = all.filter(|o| o.get_str("code") == Some("subvolume_differs"));
                all.count()
            };
            assert_eq!(differs(&made(&f, &[])), 0);
            mount(&mut f, &format!("{source} /srv {kind} rw"));
            here(&mut f.df).retain(|d| d.target != "/srv");
            by_df(&mut f, source, "/srv", kind);
            let v = made(&f, &[]);
            let what = told(&v, "subvolume_differs", "what");
            assert!(what.contains("/srv"), "{what}");
            assert_eq!((differs(&v), not_mounted(&v).len()), (1, 0), "{source}");
        }
    }

    /// `load` makes it with its log on itself, and doesn't change fstab.
    #[test]
    fn an_empty_disk_whose_log_was_elsewhere_does_not_mount() {
        for (option, optional) in [
            ("logdev=/dev/vdc1", false),
            ("rtdev=/dev/vdc1", false),
            ("journal_path=/dev/vdc1", false),
            ("logdev=/dev/vdc1", true),
        ] {
            let mut f = deb();
            data_disk(&mut f, "/srv");
            let l = here(&mut f.fstab).last_mut().unwrap();
            let nofail = if optional { ",nofail" } else { "" };
            l.options = format!("noatime,{option}{nofail}");
            // Left out, as it is by itself, that is all there is to say.
            let v = made(&f, &[]);
            assert!(!open(&v).contains(&"mount_missing"));
            assert!(!notes(&v).contains(&"mount_missing"));
            let v = made(&f, &["vdb.use=yes"]);
            let what = format!(
                "/srv is made with its log and its data on vdb1 alone, but /etc/fstab has it with \
                 {option}"
            );
            if optional {
                assert!(!open(&v).contains(&"mount_missing"));
                assert!(note(&v, "mount_missing").unwrap().starts_with(&what));
                continue;
            }
            let mut all = v.arr_at(&["mondo", "open"]).iter();
            let o = all.find(|o| o.get_str("code") == Some("mount_missing"));
            let o = o.expect(option);
            assert_eq!(o.get_str("what"), Some(what.as_str()));
            assert_eq!(o.get_str("level"), Some("start"));
            assert_eq!(
                o.get_str("risk"),
                Some(
                    "the restored system can't mount it at boot, and may stop there: take that \
                     option out of /etc/fstab before the first start"
                )
            );
            let paths = r#"["/storage/fstab/5/options"]"#;
            assert_eq!(o.get("paths").unwrap().compact(), paths);
        }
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
