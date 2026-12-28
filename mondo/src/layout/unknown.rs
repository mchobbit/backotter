//! What the machine had and nothing in the backup says: one open point for
//! all of it, so that none of it is missing from the layout in silence.

use super::btrfs;
use super::facts::Facts;
use super::fs::{Content, resized};
use super::grubcfg::GrubFacts;
use super::make::{Words, Work};
use super::names::is_loader;
use super::refuse::Family;
use super::tables::{FstabLine, Swap};
use super::{Found, Whence};
use crate::entry::show;
use crate::json::Value;
use std::collections::BTreeMap;

/// Why SOURCE says nothing: it isn't in the backup, can't be used, or is there
/// without it.
fn lacks<T>(source: &str, found: &Found<T>) -> String {
    let why = match found {
        Found::Absent => "isn't in the backup",
        Found::Bad(_) => "can't be used",
        Found::Here(_) => "doesn't say",
    };
    format!("{source} {why}")
}

/// The same of a part of Mondo's log, ` (...)`.  Nothing where there is no log
/// at all: that is said of the whole, once.
fn log_lacks<T>(facts: &Facts, part: &str, found: &Found<T>) -> String {
    if !facts.has_log() {
        return String::new();
    }
    let why = lacks(&format!("the {part} in Mondo's log"), found);
    format!(" ({why})")
}

/// Collects what isn't known, and where in the layout it would be.
#[derive(Default)]
struct Unknown {
    paths: Vec<String>,
    texts: Vec<String>,
}

impl Unknown {
    /// Two texts can be about the same path, which is then listed once.
    fn add(&mut self, paths: impl IntoIterator<Item = String>, text: String) {
        for path in paths {
            if !self.paths.contains(&path) {
                self.paths.push(path);
            }
        }
        self.texts.push(text);
    }
}

/// SECTION is the layout's `boot`, MOUNTS its `storage.mounts`.
pub(super) fn plan(work: &mut Work<'_>, section: &Value, mounts: &[Value]) {
    // autorewritten
    let mut out = Unknown::default();
    files(work, section, &mut out);
    mounted(work, mounts, &mut out);
    swaps(work, &mut out);
    full(work, &mut out);
    clusters(work, &mut out);
    copies(work.facts, section, &mut out);
    if out.texts.is_empty() {
        return;
    }
    let from = (
        Whence::File,
        "the files and parts of the log that are named",
    );
    let words = Words {
        what: format!("not known: {}", out.texts.join("; ")),
        why: "nothing else in the backup says it".into(),
        risk: "no file is lost by it; where `load` wants to know one of these, it goes by its \
               own default"
            .into(),
        ..Words::default()
    };
    work.marks.left_out("not_known", out.paths, from, words);
}

/// What a file of the system would say, and every system has.
fn files(work: &Work<'_>, section: &Value, out: &mut Unknown) {
    // autorewritten
    let facts = work.facts;
    if facts.hostname.here().is_none() {
        let why = lacks("/etc/hostname", &facts.hostname);
        add_file_gap(out, "/host/hostname", "the machine's name", &why);
    }
    os_version(work, out);
    grub_defaults(facts, out);
    menu_language(facts, section, out);
    resume(facts, out);
}

/// WHAT isn't known, which would be at PATH, and WHY not.
fn add_file_gap(out: &mut Unknown, path: &str, what: &str, why: &str) {
    out.add([path.into()], format!("{what} ({why})"));
}

fn os_version(work: &Work<'_>, out: &mut Unknown) {
    // autorewritten
    let facts = work.facts;
    let os = facts.os_release.here();
    // A line without a value says as little as none.
    let unsaid = |key: &str| os.and_then(|o| o.get(key)).is_none_or(String::is_empty);
    // With the user's answer in its place, `os_release` isn't the file's.
    let why = || match facts.os_set {
        Some(_) => "no os-release says it".into(),
        None => lacks("/etc/os-release", &facts.os_release),
    };
    if work.family == Family::Debian && unsaid("VERSION_CODENAME") {
        let what = "the name of the system's version, VERSION_CODENAME";
        add_file_gap(out, "/os/version_codename", what, &why());
    }
    // Kali is taken without it; the others are told by it.
    if os.is_some() && unsaid("VERSION_ID") {
        let what = "the system's version, VERSION_ID";
        add_file_gap(out, "/os/version_id", what, &why());
    }
}

/// The settings in `/etc/default/grub` and in the files that are over it.
fn grub_defaults(facts: &Facts, out: &mut Unknown) {
    // autorewritten
    let path = "/boot/grub/default_grub";
    let unread = |key: &str| {
        let file = facts.grub_unread(key)?;
        Some(format!("{} can't be used", show(file.as_bytes())))
    };

    let key = "GRUB_DISTRIBUTOR";
    let unset = || {
        let none = facts.grub_setting(key).is_none();
        none.then(|| lacks("/etc/default/grub", &facts.default_grub))
    };
    if let Some(why) = unread(key).or_else(unset) {
        let what = format!("what GRUB's menu calls the system, {key}");
        add_file_gap(out, path, &what, &why);
    }

    // Without a line nothing was set; in a file that can't be used there is one,
    // or can be.
    let key = "GRUB_ENABLE_CRYPTODISK";
    if let Some(why) = unread(key) {
        let what = format!("whether GRUB can open encrypted disks, {key}");
        add_file_gap(out, path, &what, &why);
    }
}

fn menu_language(facts: &Facts, section: &Value, out: &mut Unknown) {
    // autorewritten
    let dir = section.str_at(&["grub", "dir"]).unwrap_or_default();
    let file = format!("{dir}/grub.cfg");
    let Some(menu) = facts.grub_cfg.get(&file) else {
        return;
    };
    if menu.here().is_none_or(GrubFacts::lang_lost) {
        let what = "the language of GRUB's menu, which will be English";
        add_file_gap(out, "/boot/grub/grub_cfg/lang", what, &lacks(&file, menu));
    }
}

fn resume(facts: &Facts, out: &mut Unknown) {
    // autorewritten
    // Without the file nothing was set.
    if facts.resume == Found::Absent {
        return;
    }
    let set = facts.resume.here().and_then(|r| r.get("RESUME"));
    if set.is_none_or(String::is_empty) {
        let what = "where a hibernated system is looked for, RESUME";
        let why = lacks("/etc/initramfs-tools/conf.d/resume", &facts.resume);
        add_file_gap(out, "/boot/initramfs/resume", what, &why);
    }
}

/// Whether L is only mounted when somebody asks for it.
fn by_hand(l: &FstabLine) -> bool {
    l.options.split(',').any(|o| o == "noauto")
}

/// The devices whose file system's mount point `mount` doesn't have in the
/// log, and where it has them.
fn mounted(work: &Work<'_>, mounts: &[Value], out: &mut Unknown) {
    // autorewritten
    let path = "/storage/mounts";
    let facts = work.facts;
    if facts.mounts.here().is_none() {
        let why = log_lacks(facts, "list of mounts", &facts.mounts);
        let text = format!(
            "with which options the file systems were mounted, so `load` goes by /etc/fstab's \
             alone{why}"
        );
        return out.add([path.into()], text);
    }

    let mut targets: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for m in mounts {
        if let (Some(device), Some(target)) = (m.get_str("device"), m.get_str("target")) {
            targets.entry(device).or_default().push(target);
        }
    }
    let left_to_the_user = |place: &str| {
        let mut lines = facts.fstab.here().into_iter().flatten();
        lines.any(|l| l.file == place && by_hand(l))
    };

    let mut missing = Vec::new();
    for (name, content) in &work.contents {
        let targets = targets.get(name.as_str()).map_or(&[][..], Vec::as_slice);
        // Each subvolume of a btrfs is mounted for itself.
        let can_be_idle = targets.is_empty() || content.kind == btrfs::KIND;
        for place in content.mounts() {
            if targets.contains(&place.as_str()) || can_be_idle && left_to_the_user(place) {
                continue;
            }
            let but = if targets.is_empty() {
                String::new()
            } else {
                let elsewhere: Vec<_> = targets.iter().map(|t| show(t.as_bytes())).collect();
                format!(", but at {}", elsewhere.join(", "))
            };
            let (device, place) = (work.called(name), show(place.as_bytes()));
            missing.push(format!("{device} at {place}{but}"));
        }
    }
    if !missing.is_empty() {
        let text = format!(
            "with which options these were mounted: {} (Mondo's log doesn't have them so)",
            missing.join(", ")
        );
        out.add([path.into()], text);
    }
}

/// The swaps that fstab or the mountlist has, and the log not in use.
fn swaps(work: &Work<'_>, out: &mut Unknown) {
    // autorewritten
    let path = "/storage/swaps";
    let facts = work.facts;
    let Some(used) = facts.swaps.here() else {
        let why = log_lacks(facts, "list of swaps", &facts.swaps);
        return out.add([path.into()], format!("which swap was in use{why}"));
    };

    // The log can have another name for the same device.
    let used_devices: Vec<String> = used.iter().filter_map(|s| work.device(&s.path)).collect();
    let is_idle = |path: &str| {
        let device = work.device(path);
        device.is_some_and(|d| !used_devices.contains(&d))
    };
    let rows = facts.mountlist.here().into_iter().flatten();
    let devices = rows
        .filter(|r| r.mount == "swap" && is_idle(&r.device))
        .map(|r| &r.device);

    // A line for a device is a row of the mountlist too.  A file has only its path.
    let is_file = |spec: &str| spec.starts_with('/') && !spec.starts_with("/dev/");
    let lines = facts.fstab.here().into_iter().flatten();
    let files = lines
        .filter(|l| l.fstype == "swap" && is_file(&l.spec) && !by_hand(l))
        .map(|l| &l.spec)
        .filter(|file| used.iter().all(|s| s.path != **file));

    let idle: Vec<String> = devices.chain(files).map(|p| show(p.as_bytes())).collect();
    if idle.is_empty() {
        return;
    }

    let has = if used.is_empty() {
        "none".into()
    } else {
        let the = |s: &Swap| format!("the {} {}", s.kind, show(s.path.as_bytes()));
        used.iter().map(the).collect::<Vec<_>>().join(", ")
    };
    let idle = idle.join(", ");
    let text = format!("whether {idle} was in use as swap (Mondo's log has {has})");
    out.add([path.into()], text);
}

/// The file systems for which LOST holds: where KEY of each would be in the layout,
/// and what the user calls its device.
fn without(work: &Work<'_>, key: &str, lost: fn(&Content) -> bool) -> (Vec<String>, Vec<String>) {
    // autorewritten
    let (mut paths, mut on) = (Vec::new(), Vec::new());
    for (name, content) in &work.contents {
        // Of a new size the old numbers say nothing.
        if lost(content) && !resized(work, name) {
            paths.push(format!("{}/content/{key}", work.path(name)));
            on.push(work.called(name));
        }
    }
    (paths, on)
}

/// How much of each file system was free, and kept for root.
fn full(work: &Work<'_>, out: &mut Unknown) {
    // autorewritten
    let why = || log_lacks(work.facts, "list of `df`", &work.facts.df);

    let (paths, on) = without(work, "free_blocks", |c| {
        (c.ext() || c.kind == "xfs") && c.free_blocks.is_none()
    });
    if !on.is_empty() {
        let was = if on.len() == 1 { "was" } else { "were" };
        let text = format!(
            "how full {} {was}, so `load` can't tell beforehand whether the files fit on a \
             smaller disk{}",
            on.join(", "),
            why()
        );
        out.add(paths, text);
    }

    let (paths, on) = without(work, "reserved_blocks", |c| {
        c.ext() && c.reserved_blocks.is_none()
    });
    if !on.is_empty() {
        let text = format!(
            "how much of {} is kept for root: 5 % now, as mke2fs does it{}",
            on.join(", "),
            why()
        );
        out.add(paths, text);
    }
}

/// The clusters of each FAT.
fn clusters(work: &Work<'_>, out: &mut Unknown) {
    // autorewritten
    let (mut paths, mut on) = (Vec::new(), Vec::new());
    for (name, content) in &work.contents {
        if content.kind != "vfat" || content.cluster.is_some() {
            continue;
        }
        let at = format!("{}/content", work.path(name));
        if content.fat_bits.is_none() {
            paths.push(format!("{at}/fat_bits"));
        }
        paths.push(format!("{at}/sectors_per_cluster"));
        on.push(work.called(name));
    }
    if on.is_empty() {
        return;
    }
    let text = format!(
        "how the FAT on {} was made, so mkfs.fat decides on the size of its clusters (`df` in \
         Mondo's log doesn't tell)",
        on.join(", ")
    );
    out.add(paths, text);
}

/// The loaders that couldn't be read: whose copy one is can't be seen.
fn copies(facts: &Facts, section: &Value, out: &mut Unknown) {
    // autorewritten
    for (k, esp) in section.arr_at(&["esps"]).iter().enumerate() {
        let mount = esp.get_str("mounted_at").unwrap_or_default();
        let Some(found) = facts.esps.iter().find(|e| e.mount == mount) else {
            continue;
        };
        let loaders = found.files.iter().filter(|f| is_loader(&f.path));
        let unread = loaders.filter(|f| f.sha256.is_none());
        let unread: Vec<String> = unread.map(|f| show(f.path.as_bytes())).collect();
        if unread.is_empty() {
            continue;
        }
        let text = format!(
            "which loaders on {} are copies of each other ({} can't be read)",
            show(mount.as_bytes()),
            unread.join(", ")
        );
        out.add([format!("/boot/esps/{k}/contents/files")], text);
    }
}

#[cfg(test)]
mod tests {
    use super::super::gather::fixture;
    use super::super::testing::*;
    use super::super::{Answers, Small, facts, make};
    use super::*;

    /// The parts of the open point, and its paths.
    fn said(f: &Facts) -> (Vec<String>, Vec<String>) {
        let v = make::make(f, &Answers::default()).unwrap();
        let all = v.arr_at(&["mondo", "open"]);
        let one = all.iter().find(|o| o.get_str("code") == Some("not_known"));
        let Some(o) = one else {
            return Default::default();
        };
        let what = o.get_str("what").unwrap().strip_prefix("not known: ");
        let what = what.unwrap().split("; ").map(Into::into).collect();
        let paths = o.arr_at(&["paths"]).iter().filter_map(Value::as_str);
        (what, paths.map(Into::into).collect())
    }

    fn is(f: &Facts, what: &str, paths: &[&str]) {
        assert_eq!(
            said(f),
            (
                vec![what.to_string()],
                paths.iter().map(|p| (*p).into()).collect()
            )
        );
    }

    /// A line that isn't understood takes a value away only if the file has it.
    #[test]
    fn a_setting_of_grubs_in_a_line_that_is_not_understood_is_told() {
        const KEY: &str = "GRUB_ENABLE_CRYPTODISK";
        let of = |main: &str, over: &str| {
            let mut b = fixture::load("ubuefi");
            for (name, text) in [
                ("etc/default/grub", main),
                ("etc/default/grub.d/x.cfg", over),
            ] {
                b.names.kept.insert(name.into(), Some(1));
                b.files.insert(name.into(), Small::Bytes(text.into()));
            }
            let v = make::make(&facts::read(&b), &Answers::default()).unwrap();
            let own = v.at(&["boot", "grub", "default_grub"]).unwrap().clone();
            let all = v.arr_at(&["mondo", "open"]).iter();
            let mut texts = all.filter(|o| o.get_str("code") == Some("not_known"));
            let text = texts.next().and_then(|o| o.get_str("what"));
            (own.compact(), text.unwrap_or_default().to_string())
        };
        let (main, over) = ("GRUB_DISTRIBUTOR=Mint\n", format!("{KEY}=y \\\n"));
        let (own, text) = of(main, &over);
        assert_eq!(own, r#"{"GRUB_DISTRIBUTOR":"Mint"}"#);
        let want = "not known: whether GRUB can open encrypted disks, GRUB_ENABLE_CRYPTODISK \
                    (/etc/default/grub.d/x.cfg can't be used)";
        assert_eq!(text, want);
        // Another setting of that file, or a comment, is no reason to drop it.
        let main = format!("{main}{KEY}=y\n");
        for over in [
            "GRUB_TIMEOUT=5 \\\n".to_string(),
            format!("#{KEY}=n\nGRUB_X=1 \\\n"),
        ] {
            let (own, text) = of(&main, &over);
            assert_eq!(
                own,
                r#"{"GRUB_DISTRIBUTOR":"Mint","GRUB_ENABLE_CRYPTODISK":"y"}"#
            );
            assert_eq!(text, "");
        }
        // The first file itself; what is after it has the last word.
        let odd = format!("{main}{KEY}=y \\\n");
        assert!(of(&odd, "").1.contains("(/etc/default/grub can't be used)"));
        let (own, text) = of(&odd, &format!("GRUB_DISTRIBUTOR=Mint\n{KEY}=n\n"));
        assert_eq!(
            (own.contains(r#""GRUB_ENABLE_CRYPTODISK":"n""#), &text[..]),
            (true, "")
        );
    }

    #[test]
    fn a_whole_backup_lacks_nothing() {
        for f in [deb(), ubuefi(), rlvm()] {
            assert_eq!(said(&f).0, [""; 0]);
        }
    }

    #[test]
    fn what_a_file_would_say() {
        let mut f = deb();
        f.hostname = Found::Absent;
        let what = "the machine's name (/etc/hostname isn't in the backup)";
        is(&f, what, &["/host/hostname"]);
        let mut f = ubuefi();
        here(&mut f.default_grub).remove("GRUB_DISTRIBUTOR");
        let what = "what GRUB's menu calls the system, GRUB_DISTRIBUTOR (/etc/default/grub \
                    doesn't say)";
        is(&f, what, &["/boot/grub/default_grub"]);
        // A file that is read after it could have another one.
        let mut f = ubuefi();
        let own = shell(&[("GRUB_DISTRIBUTOR", "Mint")]);
        f.grub_drop_ins = [("b.cfg".into(), own), ("a.cfg".into(), bad("damaged"))].into();
        let what = "whether GRUB can open encrypted disks, GRUB_ENABLE_CRYPTODISK \
                    (/etc/default/grub.d/a.cfg can't be used)";
        is(&f, what, &["/boot/grub/default_grub"]);
        f.grub_drop_ins.insert("c.cfg".into(), bad("damaged"));
        let what = [
            "what GRUB's menu calls the system, GRUB_DISTRIBUTOR (/etc/default/grub.d/c.cfg \
             can't be used)",
            &what.replace("a.cfg", "c.cfg"),
        ];
        let paths = vec!["/boot/grub/default_grub".to_string()];
        assert_eq!(said(&f), (what.map(String::from).to_vec(), paths));
        let mut f = ubuefi();
        *f.grub_cfg.get_mut("/boot/grub/grub.cfg").unwrap() = bad("damaged");
        let (what, paths) = said(&f);
        assert!(what[0].starts_with("the language of GRUB's menu, which will be English"));
        assert_eq!(paths, ["/boot/grub/grub_cfg/lang"]);
        // Only Debian's family has the name of a version.
        let mut f = deb();
        here(&mut f.os_release).remove("VERSION_CODENAME");
        let what = "the name of the system's version, VERSION_CODENAME (/etc/os-release \
                    doesn't say)";
        is(&f, what, &["/os/version_codename"]);
        // The line is there, and empty.
        here(&mut f.os_release).insert("VERSION_CODENAME".into(), String::new());
        is(&f, what, &["/os/version_codename"]);
        // All others are refused without it.
        let mut f = deb();
        here(&mut f.os_release).insert("ID".into(), "kali".into());
        assert_eq!(said(&f).0, [""; 0]);
        here(&mut f.os_release).remove("VERSION_ID");
        let what = "the system's version, VERSION_ID (/etc/os-release doesn't say)";
        is(&f, what, &["/os/version_id"]);
        here(&mut f.os_release).insert("VERSION_ID".into(), String::new());
        is(&f, what, &["/os/version_id"]);
        // Without the file nothing was set; with it, something was.
        let mut f = deb();
        f.resume = Found::Absent;
        assert_eq!(said(&f).0, [""; 0]);
        f.resume = shell(&[("RESUME", "")]);
        let what = "where a hibernated system is looked for, RESUME \
                    (/etc/initramfs-tools/conf.d/resume doesn't say)";
        is(&f, what, &["/boot/initramfs/resume"]);
    }

    #[test]
    fn what_the_log_would_say() {
        let mut f = deb();
        here(&mut f.mounts).retain(|m| m.target != "/boot");
        let what = "with which options these were mounted: vda1 at /boot (Mondo's log doesn't \
                    have them so)";
        is(&f, what, &["/storage/mounts"]);
        // Nobody asked for it, so it wasn't mounted.
        here(&mut f.fstab)[1].options = "noauto".into();
        assert_eq!(said(&f).0, [""; 0]);

        let mut f = deb();
        here(&mut f.swaps)[0].path = "/dev/vdx2".into();
        let what = "whether /dev/vda2 was in use as swap (Mondo's log has the partition \
                    /dev/vdx2)";
        is(&f, what, &["/storage/swaps"]);

        let mut f = deb();
        f.df = Found::Absent;
        let (what, paths) = said(&f);
        assert!(what[0].starts_with("how full vda1, vda3 were"), "{what:?}");
        assert!(what[1].starts_with("how much of vda1, vda3 is kept for root: 5 % now"));
        let at = |n: u8, key: &str| format!("/storage/disks/0/partitions/{n}/content/{key}");
        let of = |key: &str| [at(0, key), at(2, key)];
        assert_eq!(paths, [of("free_blocks"), of("reserved_blocks")].concat());
    }
}
