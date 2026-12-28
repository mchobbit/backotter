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
    use super::super::conf::Shell;
    use super::super::facts::{Esp, Facts};
    use super::super::fdisk::TableKind;
    use super::super::gather::fixture;
    use super::super::testing::*;
    use super::super::{Found, Small, facts};
    use crate::json::Value;

    const CRYPTODISK: &str = "GRUB_ENABLE_CRYPTODISK";
    const MENU: &str = "/boot/grub/grub.cfg";

    /// The open point of a layout.  Others of the same code have another source.
    fn point(v: &Value) -> Option<&Value> {
        let source = "the files and parts of the log that are named";
        let mut all = v.arr_at(&["mondo", "open"]).iter();
        all.find(|o| o.get_str("source") == Some(source))
    }

    /// The open point's texts and its paths, each in their order.
    #[track_caller]
    fn says_with(f: &Facts, set: &[&str], texts: &[&str], paths: &[&str]) {
        // autorewritten
        let v = made(f, set);
        let Some(o) = point(&v) else {
            assert_eq!((texts, paths), (&[][..], &[][..]), "nothing is said");
            return;
        };
        let what = format!("not known: {}", texts.join("; "));
        assert_eq!(o.get_str("what"), Some(&what[..]));
        let all = o.arr_at(&["paths"]).iter();
        let all: Vec<&str> = all.filter_map(Value::as_str).collect();
        assert_eq!(all, paths);
    }

    #[track_caller]
    fn says(f: &Facts, text: &str, path: &str) {
        says_with(f, &[], &[text], &[path]);
    }

    #[track_caller]
    fn silent(f: &Facts) {
        says_with(f, &[], &[], &[]);
    }

    /// A changed one: `with(deb, |f| ..)`.
    fn with(machine: fn() -> Facts, change: impl FnOnce(&mut Facts)) -> Facts {
        let mut f = machine();
        change(&mut f);
        f
    }

    fn drop_in(f: &mut Facts, name: &str, file: Found<Shell>) {
        f.grub_drop_ins.insert(name.into(), file);
    }

    /// `vdb`, with PART alone on it.
    fn second_disk(f: &mut Facts, part: &str) {
        let id = "aaaaaaaa-cf12-462e-ac15-9e95ec9245a6";
        here(&mut f.partitions).push(("vdb1".into(), 781_312));
        here(&mut f.fdisk)[1] = disk("/dev/vdb", 10 << 30, TableKind::Gpt, id, &[part]);
    }

    #[test]
    fn a_whole_backup_lacks_nothing() {
        for f in [deb(), ubuefi(), rlvm()] {
            silent(&f);
        }
    }

    /// Something of every kind at once: one point, in the order of the sources.
    #[test]
    fn all_of_it_is_one_open_point() {
        // autorewritten
        let mut f = ubuefi();
        f.hostname = bad("damaged");
        here(&mut f.os_release).remove("VERSION_CODENAME");
        f.default_grub = bad("damaged");
        f.grub_cfg.insert(MENU.into(), bad("damaged"));
        f.resume = bad("damaged");
        f.mounts = bad("damaged");
        f.swaps = Found::Absent;
        f.df = Found::Absent;
        f.esps[0].files[0].sha256 = None;
        let files = [
            "the machine's name (/etc/hostname can't be used)",
            "the name of the system's version, VERSION_CODENAME (/etc/os-release doesn't say)",
            "what GRUB's menu calls the system, GRUB_DISTRIBUTOR (/etc/default/grub can't be used)",
            "whether GRUB can open encrypted disks, GRUB_ENABLE_CRYPTODISK (/etc/default/grub \
             can't be used)",
            "the language of GRUB's menu, which will be English (/boot/grub/grub.cfg can't be used)",
            "where a hibernated system is looked for, RESUME (/etc/initramfs-tools/conf.d/resume \
             can't be used)",
        ];
        let log = [
            "with which options the file systems were mounted, so `load` goes by /etc/fstab's \
             alone (the list of mounts in Mondo's log can't be used)",
            "which swap was in use (the list of swaps in Mondo's log isn't in the backup)",
            "how full vda2 was, so `load` can't tell beforehand whether the files fit on a \
             smaller disk (the list of `df` in Mondo's log isn't in the backup)",
            "how much of vda2 is kept for root: 5 % now, as mke2fs does it (the list of `df` in \
             Mondo's log isn't in the backup)",
            "how the FAT on vda1 was made, so mkfs.fat decides on the size of its clusters (`df` \
             in Mondo's log doesn't tell)",
        ];
        let copies = "which loaders on /boot/efi are copies of each other (EFI/BOOT/BOOTX64.EFI \
                      can't be read)";
        // GRUB's two settings have one path.
        let paths = [
            "/host/hostname",
            "/os/version_codename",
            "/boot/grub/default_grub",
            "/boot/grub/grub_cfg/lang",
            "/boot/initramfs/resume",
            "/storage/mounts",
            "/storage/swaps",
            "/storage/disks/0/partitions/1/content/free_blocks",
            "/storage/disks/0/partitions/1/content/reserved_blocks",
            "/storage/disks/0/partitions/0/content/sectors_per_cluster",
            "/boot/esps/0/contents/files",
        ];
        says_with(&f, &[], &[&files[..], &log, &[copies]].concat(), &paths);

        let v = made(&f, &[]);
        let own = point(&v).unwrap();
        assert_eq!(own.get_str("code"), Some("not_known"));
        let why = "nothing else in the backup says it";
        assert_eq!(own.get_str("why"), Some(why));
    }

    /// That there is no log is said elsewhere, once.
    #[test]
    fn without_any_log_its_parts_are_not_blamed() {
        // autorewritten
        let v = made(&no_log(deb()), &[]);
        let what = point(&v).unwrap().get_str("what").unwrap();
        let texts: Vec<&str> = what.split("; ").collect();
        let want = [
            "not known: with which options the file systems were mounted, so `load` goes by \
             /etc/fstab's alone",
            "which swap was in use",
            "how full vda1, vda3 were, so `load` can't tell beforehand whether the files fit on a \
             smaller disk",
            "how much of vda1, vda3 is kept for root: 5 % now, as mke2fs does it",
        ];
        assert_eq!(texts, want);
    }

    #[test]
    fn the_machines_name() {
        let what = "the machine's name (/etc/hostname isn't in the backup)";
        let f = with(deb, |f| f.hostname = Found::Absent);
        says(&f, what, "/host/hostname");
    }

    #[test]
    fn the_systems_version() {
        // autorewritten
        let (key, path) = ("VERSION_CODENAME", "/os/version_codename");
        let what = "the name of the system's version, VERSION_CODENAME (/etc/os-release doesn't \
                    say)";
        let mut f = deb();
        here(&mut f.os_release).remove(key);
        says(&f, what, path);
        // The line is there, and empty.
        here(&mut f.os_release).insert(key.into(), String::new());
        says(&f, what, path);

        // All others are refused without this one.
        let (key, path) = ("VERSION_ID", "/os/version_id");
        let what = "the system's version, VERSION_ID (/etc/os-release doesn't say)";
        let mut f = deb();
        here(&mut f.os_release).insert("ID".into(), "kali".into());
        silent(&f);
        here(&mut f.os_release).remove(key);
        says(&f, what, path);
        here(&mut f.os_release).insert(key.into(), String::new());
        says(&f, what, path);

        // The user has named the system: what `os_release` has then is no file's.
        let f = with(deb, |f| f.os_release = Found::Absent);
        let what = "the name of the system's version, VERSION_CODENAME (no os-release says it)";
        says_with(&f, &["os=debian:12"], &[what], &["/os/version_codename"]);
    }

    #[test]
    fn what_grubs_menu_calls_the_system() {
        // autorewritten
        let says = |f: &Facts, why: &str| {
            let what = format!("what GRUB's menu calls the system, GRUB_DISTRIBUTOR ({why})");
            says(f, &what, "/boot/grub/default_grub");
        };
        let mut f = ubuefi();
        here(&mut f.default_grub).remove("GRUB_DISTRIBUTOR");
        says(&f, "/etc/default/grub doesn't say");
        // The main file is blamed, also where there is only another one.
        f.default_grub = Found::Absent;
        drop_in(&mut f, "a.cfg", shell(&[]));
        says(&f, "/etc/default/grub isn't in the backup");
        drop_in(&mut f, "a.cfg", shell(&[("GRUB_DISTRIBUTOR", "Mint")]));
        silent(&f);
        // An empty name is one too.
        f.default_grub = shell(&[("GRUB_DISTRIBUTOR", "")]);
        f.grub_drop_ins.clear();
        silent(&f);
    }

    /// A file that can't be used, and is read after the one with a setting, could have
    /// another.
    #[test]
    fn a_later_file_of_grubs_that_can_not_be_used() {
        // autorewritten
        let distributor = "what GRUB's menu calls the system, GRUB_DISTRIBUTOR";
        let cryptodisk = "whether GRUB can open encrypted disks, GRUB_ENABLE_CRYPTODISK";
        let mut f = ubuefi();
        drop_in(&mut f, "a.cfg", bad("damaged"));
        drop_in(&mut f, "b.cfg", shell(&[("GRUB_DISTRIBUTOR", "Mint")]));
        let path = "/boot/grub/default_grub";
        let what = format!("{cryptodisk} (/etc/default/grub.d/a.cfg can't be used)");
        says(&f, &what, path);
        drop_in(&mut f, "c\\d.cfg", bad("damaged"));
        let why = r"(/etc/default/grub.d/c\\d.cfg can't be used)";
        let what = [distributor, cryptodisk].map(|w| format!("{w} {why}"));
        says_with(&f, &[], &[&what[0], &what[1]], &[path]);
    }

    /// A line that isn't understood takes a value away only if the file has it.
    #[test]
    fn a_setting_of_grubs_in_a_line_that_is_not_understood_is_told() {
        // autorewritten
        let of = |main: &str, over: &str| {
            let mut b = fixture::load("ubuefi");
            for (name, text) in [
                ("etc/default/grub", main),
                ("etc/default/grub.d/x.cfg", over),
            ] {
                b.names.kept.insert(name.into(), Some(1));
                b.files.insert(name.into(), Small::Bytes(text.into()));
            }
            let v = made(&facts::read(&b), &[]);
            let text = point(&v).and_then(|o| o.get_str("what"));
            let text = text.unwrap_or_default().to_string();
            (at(&v, "/boot/grub/default_grub").compact(), text)
        };
        let main = "GRUB_DISTRIBUTOR=Mint\n";
        let (own, text) = of(main, &format!("{CRYPTODISK}=y \\\n"));
        assert_eq!(own, r#"{"GRUB_DISTRIBUTOR":"Mint"}"#);
        let want = "not known: whether GRUB can open encrypted disks, GRUB_ENABLE_CRYPTODISK \
                    (/etc/default/grub.d/x.cfg can't be used)";
        assert_eq!(text, want);

        // Another setting of that file, or a comment, is no reason to drop it.
        let main = format!("{main}{CRYPTODISK}=y\n");
        let odd_timeout = "GRUB_TIMEOUT=5 \\\n".to_string();
        let comment = format!("#{CRYPTODISK}=n\nGRUB_X=1 \\\n");
        for over in [odd_timeout, comment] {
            let (own, text) = of(&main, &over);
            let want = r#"{"GRUB_DISTRIBUTOR":"Mint","GRUB_ENABLE_CRYPTODISK":"y"}"#;
            assert_eq!((&own[..], &text[..]), (want, ""));
        }

        // The first file itself; what is after it has the last word.
        let odd = format!("{main}{CRYPTODISK}=y \\\n");
        let (_, text) = of(&odd, "");
        assert!(text.contains("(/etc/default/grub can't be used)"), "{text}");
        let (own, text) = of(&odd, &format!("GRUB_DISTRIBUTOR=Mint\n{CRYPTODISK}=n\n"));
        assert!(own.contains(r#""GRUB_ENABLE_CRYPTODISK":"n""#), "{own}");
        assert_eq!(text, "");
    }

    #[test]
    fn the_language_of_grubs_menu() {
        // autorewritten
        let says = |f: &Facts, why: &str| {
            let what = format!(
                "the language of GRUB's menu, which will be English (/boot/grub/grub.cfg {why})"
            );
            says(f, &what, "/boot/grub/grub_cfg/lang");
        };
        let mut f = ubuefi();
        f.grub_cfg.insert(MENU.into(), bad("damaged"));
        says(&f, "can't be used");
        // There is a line for it, but its language can't be used.
        let mut f = ubuefi();
        let menu = here(f.grub_cfg.get_mut(MENU).unwrap());
        (menu.lang, menu.lang_odd) = (None, true);
        says(&f, "doesn't say");
    }

    /// Without the file nothing was set; with it, something was.
    #[test]
    fn where_a_hibernated_system_is_looked_for() {
        // autorewritten
        silent(&with(deb, |f| f.resume = Found::Absent));
        for (resume, why) in [
            (shell(&[("RESUME", "")]), "doesn't say"),
            (shell(&[]), "doesn't say"),
            (bad("damaged"), "can't be used"),
        ] {
            let what = format!(
                "where a hibernated system is looked for, RESUME \
                 (/etc/initramfs-tools/conf.d/resume {why})"
            );
            let f = with(deb, |f| f.resume = resume);
            says(&f, &what, "/boot/initramfs/resume");
        }
    }

    #[track_caller]
    fn not_mounted(f: &Facts, what: &str) {
        let text = format!(
            "with which options these were mounted: {what} (Mondo's log doesn't have them so)"
        );
        says(f, &text, "/storage/mounts");
    }

    fn unmount(f: &mut Facts, target: &str) {
        here(&mut f.mounts).retain(|m| m.target != target);
    }

    #[test]
    fn a_file_system_that_was_not_mounted() {
        // autorewritten
        let mut f = deb();
        unmount(&mut f, "/boot");
        not_mounted(&f, "vda1 at /boot");
        // Nobody asked for it, so it wasn't mounted.
        for (options, by_hand) in [("rw,noauto", true), ("noautox", false), ("x-noauto", false)] {
            here(&mut f.fstab)[1].options = options.into();
            if by_hand {
                silent(&f);
            } else {
                not_mounted(&f, "vda1 at /boot");
            }
        }
        // It was, but at another place.
        here(&mut f.fstab)[1].options = "noauto".into();
        mount(&mut f, "/dev/vda1 /mnt/a\\1 ext4 rw");
        mount(&mut f, "/dev/vda1 /mnt/b ext4 rw");
        not_mounted(&f, r"vda1 at /boot, but at /mnt/a\\1, /mnt/b");

        // A list without a line is one all the same.
        let f = with(rlvm, |f| f.mounts = Found::Here(Vec::new()));
        not_mounted(&f, "rl_rocky10-lvm/root at /, vda2 at /boot");
    }

    /// Each subvolume of a btrfs is mounted for itself.
    #[test]
    fn a_subvolume_that_was_not_mounted() {
        let of = |options: &str| {
            on_btrfs(&[
                ("/", "subvol=@", "subvolid=256,subvol=/@"),
                ("/data\\1", options, ""),
            ])
        };
        silent(&of("subvol=@data,noauto"));
        not_mounted(&of("subvol=@data"), r"vda3 at /data\\1, but at /");
    }

    #[track_caller]
    fn idle_swap(f: &Facts, what: &str, has: &str) {
        let text = format!("whether {what} was in use as swap (Mondo's log has {has})");
        says(f, &text, "/storage/swaps");
    }

    #[test]
    fn a_swap_device_that_was_not_in_use() {
        // autorewritten
        let mut f = deb();
        here(&mut f.swaps)[0].path = "/dev/vdx2".into();
        idle_swap(&f, "/dev/vda2", "the partition /dev/vdx2");
        here(&mut f.swaps).clear();
        idle_swap(&f, "/dev/vda2", "none");
        // Its line in fstab is for the same device, which is told once.
        here(&mut f.fstab)[2].spec = "/dev/vda2".into();
        idle_swap(&f, "/dev/vda2", "none");

        // One on a disk that isn't made is of no interest.
        let mut f = deb();
        row(&mut f, "/dev/vdb1 swap swap 781312");
        second_disk(&mut f, "1 2048 1562624 Linux swap");
        says_with(&f, &["vdb.use=no"], &[], &[]);

        // The log can have another name for it.
        let mut f = rlvm();
        here(&mut f.swaps)[0].path = "/dev/rl_rocky10-lvm/swap".into();
        silent(&f);
    }

    #[test]
    fn a_swap_file_that_was_not_in_use() {
        // autorewritten
        let mut f = ubuefi();
        // Neither is a device of the layout, and that doesn't make them the same.
        here(&mut f.swaps)[0].path = "/other\\1".into();
        idle_swap(&f, "/swap.img", r"the file /other\\1");
        line(&mut f, "/more\\1 none swap sw");
        idle_swap(&f, r"/swap.img, /more\\1", r"the file /other\\1");
        here(&mut f.fstab).pop();
        here(&mut f.fstab).last_mut().unwrap().options = "sw,noauto".into();
        silent(&f);
        // What is bound to another place is a path too, and no swap.
        let mut f = ubuefi();
        line(&mut f, "/srv /export none bind");
        silent(&f);
    }

    const DF: &str = "(the list of `df` in Mondo's log isn't in the backup)";

    fn how_full(on: &str) -> String {
        format!(
            "how full {on}, so `load` can't tell beforehand whether the files fit on a smaller \
             disk {DF}"
        )
    }

    fn kept_for_root(on: &str) -> String {
        format!("how much of {on} is kept for root: 5 % now, as mke2fs does it {DF}")
    }

    #[test]
    fn how_full_the_file_systems_were() {
        // autorewritten
        let f = with(deb, |f| f.df = Found::Absent);
        let paths = [
            "/storage/disks/0/partitions/0/content/free_blocks",
            "/storage/disks/0/partitions/2/content/free_blocks",
            "/storage/disks/0/partitions/0/content/reserved_blocks",
            "/storage/disks/0/partitions/2/content/reserved_blocks",
        ];
        let (full, kept) = (how_full("vda1, vda3 were"), kept_for_root("vda1, vda3"));
        says_with(&f, &[], &[&full, &kept], &paths);
        // Of a new size the old numbers say nothing.
        let (full, kept) = (how_full("vda1 was"), kept_for_root("vda1"));
        let set = ["vda3.sectors=26000000"];
        says_with(&f, &set, &[&full, &kept], &[paths[0], paths[2]]);

        // XFS keeps nothing for root.
        let f = with(rlvm, |f| f.df = Found::Absent);
        let full = how_full("rl_rocky10-lvm/root, vda2 were");
        let paths = [
            "/storage/dm_devices/0/content/free_blocks",
            "/storage/disks/0/partitions/1/content/free_blocks",
        ];
        says_with(&f, &[], &[&full], &paths);
    }

    #[test]
    fn how_a_fat_was_made() {
        // autorewritten
        let what = "how the FAT on vda1 was made, so mkfs.fat decides on the size of its clusters \
                    (`df` in Mondo's log doesn't tell)";
        let bits = "/storage/disks/0/partitions/0/content/fat_bits";
        let cluster = "/storage/disks/0/partitions/0/content/sectors_per_cluster";
        let mut f = ubuefi();
        here(&mut f.df).retain(|r| r.target != "/boot/efi");
        says(&f, what, cluster);
        // Of a new size too, and one too small for a guess has no bits either.
        let set = ["vda1.sectors=100000"];
        says_with(&f, &set, &[what], &[bits, cluster]);
    }

    /// `ubuefi` with another ESP at `/efi`, that stands first in the facts and second in
    /// the layout.
    fn two_esps() -> Facts {
        // autorewritten
        let mut f = ubuefi();
        row(&mut f, "/dev/vdb1 /efi vfat 781312 AF75-11F7");
        line(&mut f, "UUID=AF75-11F7 /efi vfat defaults");
        mount(&mut f, "/dev/vdb1 /efi vfat rw");
        free(&mut f, "/dev/vdb1", "/efi", 779_748, 6288, 773_460);
        inodes(&mut f, "/dev/vdb1", 0, 0);
        below(&mut f, "efi", 8);
        second_disk(&mut f, "1 2048 1562624 EFI System");
        let second = Esp {
            mount: "/efi".into(),
            files: vec![loader("EFI/a\\b/grubx64.efi", 1, "00")],
            ..Esp::default()
        };
        f.esps.insert(0, second);
        f
    }

    #[test]
    fn loaders_that_can_not_be_read() {
        // autorewritten
        // Files that are no loaders are never read.
        let mut f = two_esps();
        silent(&f);
        let first = "which loaders on /boot/efi are copies of each other (EFI/ubuntu/grubx64.efi, \
                     EFI/ubuntu/shimx64.efi can't be read)";
        // A size alone tells no copy.
        f.esps[1].files[5].sha256 = None;
        f.esps[1].files[7].sha256 = None;
        says(&f, first, "/boot/esps/0/contents/files");
        f.esps[0].files[0].sha256 = None;
        let second = "which loaders on /efi are copies of each other (EFI/a\\\\b/grubx64.efi can't \
                      be read)";
        let paths = [0, 1].map(|k| format!("/boot/esps/{k}/contents/files"));
        says_with(&f, &[], &[first, second], &[&paths[0], &paths[1]]);
    }
}
