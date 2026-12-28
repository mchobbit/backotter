//! Everything under `boot`, and `os`, `host` and `firmware`.

use super::disks::ESP;
use super::facts::{Esp, EspFile, Facts};
use super::grubcfg::GrubFacts;
use super::make::{USAGE, Words, Work, efi_dir};
use super::names::{DPKG, DPKG_DB, RPM_DB};
use super::refs::Refs;
use super::refuse::{self, Family};
use super::{Found, NotUnderstood, Whence, system};
use crate::entry::show;
use crate::json::{Obj, Value};
use crate::report::Refusal;
use std::cmp::Ordering;
use std::collections::BTreeSet;

const ESP_SOURCE: &str = "the files of the EFI system partition";

/// The parts of the layout that aren't `storage`'s disks and volumes.
#[derive(Debug, Clone)]
pub(super) struct Boot {
    pub refs: Refs,
    pub host: Value,
    pub os: Value,
    pub firmware: Value,
    /// The layout's `boot`.
    pub section: Value,
}

/// The versions of the kernels in `/boot` that have their modules, oldest
/// first.
pub(super) fn kernels(facts: &Facts) -> Vec<String> {
    // autoreviewed: original kept
    let kept = &facts.names.kept;
    let mut all: Vec<String> = kept
        .keys()
        .filter_map(|n| n.strip_prefix("boot/vmlinuz-"))
        // `vmlinuz-0-rescue-...` is a copy of one.
        .filter(|v| super::fs::is_kernel(v))
        .filter(|v| {
            let there = |d: &str| kept.contains_key(&format!("{d}/{v}"));
            there("usr/lib/modules") || there("lib/modules")
        })
        .map(Into::into)
        .collect();
    all.sort_by(|a, b| by_number(a, b));
    all
}

/// Numbers by their value, all else by its letters.
fn by_number(a: &str, b: &str) -> Ordering {
    // autoreviewed: original kept
    let next = |s: &str| {
        let digits = s.starts_with(|c: char| c.is_ascii_digit());
        s.find(|c: char| c.is_ascii_digit() != digits)
            .unwrap_or(s.len())
    };
    let mut rest = (a, b);
    while !rest.0.is_empty() && !rest.1.is_empty() {
        let (one, other) = (rest.0.split_at(next(rest.0)), rest.1.split_at(next(rest.1)));
        let order = match (one.0.parse::<u64>(), other.0.parse::<u64>()) {
            (Ok(one), Ok(other)) => one.cmp(&other),
            _ => one.0.cmp(other.0),
        };
        if order != Ordering::Equal {
            return order;
        }
        rest = (one.1, other.1);
    }
    rest.0.len().cmp(&rest.1.len())
}

/// # Errors
///
/// `loader`, `esp`, or an answer that is needed and missing.
pub(super) fn plan(work: &mut Work<'_>, refs: Refs) -> Result<Boot, Refusal> {
    // autorewritten
    let facts = work.facts;
    let grub = grub(work)?;
    let generator = generator(work)?;
    let database = package_db(work);
    let (esps, efi, via_shim) = if work.uefi {
        firmware_files(work)?
    } else {
        (Vec::new(), Value::Null, false)
    };
    let (installed, kernel) = installed(work);
    let mode = if work.uefi { "uefi" } else { "bios" };
    work.marks
        .value("/firmware/mode".into(), Whence::Record, "boot-type");

    let resume = facts.resume.here().and_then(|r| r.get("RESUME"));
    let resume = resume.filter(|r| !r.is_empty());
    let offset = word(facts, "resume_offset");
    if let Some(offset) = offset {
        let text = format!(
            "resume_offset={}: hibernation into a swap file must be set up again",
            show(offset.as_bytes())
        );
        work.marks.note("resume_offset", text);
    }

    let loader = Obj::new()
        .set("name", "grub")
        .set("firmware", mode)
        .set("via_shim", via_shim);
    let initramfs = Obj::new().set("generator", generator).set("resume", resume);
    let storage = Obj::new().set("resume_offset", offset);
    let section = Obj::new()
        .set("loader", loader)
        .set("grub", grub)
        .set("initramfs", initramfs)
        .set("kernels", Obj::new().set("installed", installed))
        .set("cmdline", Obj::new().set("storage", storage))
        // Never null: `load` asks only whether it is there.
        .set_some("package_db", database)
        .set("esps", esps)
        .set("efi", efi)
        .build();
    tell(work);
    Ok(Boot {
        refs,
        host: host(work),
        os: os(work, kernel),
        firmware: Obj::new().set("mode", mode).build(),
        section,
    })
}

/// The value of the first NAME on the kernel's command line.
fn word<'a>(facts: &'a Facts, name: &str) -> Option<&'a str> {
    let mut words = facts.cmdline.here()?.iter();
    words.find(|(k, _)| k == name)?.1.as_deref()
}

/// `boot.kernels.installed`, and the version the layout goes by: that of the
/// kernel that was running, or of the newest if that one isn't whole.
fn installed(work: &mut Work<'_>) -> (Vec<Value>, Option<String>) {
    // autorewritten
    let all = kernels(work.facts);
    let image = word(work.facts, "BOOT_IMAGE").and_then(|i| i.rsplit_once("vmlinuz-"));
    let image = image.map(|(_, version)| version);
    // Red Hat's `0-rescue-...` is a copy of one: of which, nothing says.
    let ran = image.filter(|v| super::fs::is_kernel(v));
    parts(work, ran, &all);
    entries(work, &all);
    let running = match ran {
        Some(ran) => all.iter().find(|v| *v == ran).cloned(),
        None => newest(work, &all, image),
    };
    if let (Some(running), Some(last)) = (&running, all.last()) {
        if by_number(running, last) == Ordering::Less {
            let text = format!(
                "{} was running, but {} is newer and installed too: GRUB usually starts the \
                 newest, so the restored system may run another kernel than the old one did",
                show(running.as_bytes()),
                show(last.as_bytes())
            );
            work.marks.note("newer_kernel", text);
        }
    }
    let path = "/boot/kernels/installed".into();
    work.marks.value(path, Whence::File, "the names in /boot");
    let list = all.iter().map(|v| {
        let kernel = Obj::new().set("version", v);
        kernel.set("running", running.as_ref() == Some(v)).build()
    });
    let list = list.collect();
    (list, running.or_else(|| all.last().cloned()))
}

/// The newest of ALL, for the kernel that was running.  That is a guess at each
/// of them: whether it was that one.  IMAGE is what the log calls it, where that
/// is no version.
fn newest(work: &mut Work<'_>, all: &[String], image: Option<&str>) -> Option<String> {
    // autoreviewed: original kept
    let (newest, older) = all.split_last()?;
    let name = |v: &String| show(v.as_bytes());
    let mut what = format!(
        "{}, the newest kernel, is taken for the one that was running",
        name(newest)
    );
    if !older.is_empty() {
        let some: Vec<String> = older.iter().rev().take(KERNELS_MAX).map(name).collect();
        what = format!("{what}; it may have been {}", some.join(" or "));
        if some.len() < older.len() {
            what.push_str(" or an older one");
        }
    }
    let words = Words {
        what,
        why: match image {
            Some(i) => format!(
                "Mondo's log has vmlinuz-{} for it, which isn't the version of a kernel",
                show(i.as_bytes())
            ),
            None => "Mondo's log doesn't say which it was".into(),
        },
        risk: "only the layout says it wrongly: which one starts is up to GRUB's menu, usually \
               the newest"
            .into(),
        ..Words::default()
    };
    let paths = (0..all.len()).map(|i| format!("/boot/kernels/installed/{i}/running"));
    let paths = paths.chain(["/os/kernel_release".into()]).collect();
    let from = (Whence::Derived, "the installed kernels");
    work.marks.guess("running_kernel", paths, from, words);
    Some(newest.clone())
}

/// Kernels in one open point: more nobody reads.
const KERNELS_MAX: usize = 100;

/// The kernels that aren't whole in the backup: RAN, the one that was running,
/// those GRUB's menu has, and the images in `/boot`.  A removed one often
/// leaves its modules or `config-` behind; the latter counts only where the
/// menu doesn't tell.  WHOLE are those the layout goes by.
fn parts(work: &mut Work<'_>, ran: Option<&str>, whole: &[String]) {
    // autoreviewed: original kept
    let facts = work.facts;
    let kept = &facts.names.kept;
    let menus = facts.grub_cfg.values().chain(facts.loader_entries.values());
    // Of the loader entries one can be missing.
    let mut own = facts.grub_cfg.values().map(Found::here);
    let told = own
        .clone()
        .any(|g| g.is_some_and(|g| !g.kernels.is_empty()));
    let told = told && own.all(|g| g.is_some());
    let named = menus.filter_map(Found::here).flat_map(|g| &g.kernels);
    let mut all: BTreeSet<&str> = named.map(String::as_str).collect();
    all.extend(ran);
    let files = kept.keys().filter_map(|n| n.strip_prefix("boot/"));
    all.extend(files.filter_map(|n| {
        let kinds = ["vmlinuz-", "config-", "System.map-"];
        let mut kinds = kinds[..if told { 1 } else { 3 }].iter();
        kinds.find_map(|k| n.strip_prefix(k))
    }));
    // `vmlinuz-6.1.0.old` is what `make install` keeps of 6.1.0.
    let old = |v: &str| {
        whole
            .iter()
            .any(|w| v.strip_prefix(&w[..]).is_some_and(|r| r.starts_with('.')))
    };
    let broken = all
        .into_iter()
        .filter(|v| super::fs::is_kernel(v) && !old(v) && !whole.iter().any(|w| w == v));
    let lacks: Vec<String> = broken
        .map(|v| {
            let image = format!("boot/vmlinuz-{v}");
            let mut no = Vec::new();
            if !kept.contains_key(&image) {
                no.push(format!("/{image}"));
            }
            let modules = format!("usr/lib/modules/{v}");
            if !kept.contains_key(&modules) && !kept.contains_key(&modules[4..]) {
                no.push(format!("/{modules}"));
            }
            let ran = if ran == Some(v) {
                ", which was running,"
            } else {
                ""
            };
            let (v, no) = (show(v.as_bytes()), show(no.join(" and no ").as_bytes()));
            format!("{v}{ran} has no {no}")
        })
        .collect();
    if lacks.is_empty() {
        return;
    }
    let mut paths = vec!["/boot/kernels/installed".to_string()];
    let mut what = lacks[..lacks.len().min(KERNELS_MAX)].join("; ");
    if lacks.len() > KERNELS_MAX {
        what.push_str("; and more");
    }
    if ran.is_some_and(|r| !whole.iter().any(|w| w == r)) {
        paths.push("/os/kernel_release".into());
        let newest = whole.last().map_or("none", |w| w);
        what = format!("{what}.  The layout goes by {}", show(newest.as_bytes()));
    }
    let words = Words {
        what: format!("kernels that aren't whole in the backup: {what}"),
        why: "Mondo's log, GRUB's menu or a file in /boot names them".into(),
        risk: "GRUB usually starts the newest kernel; if that is one of these, choose another in \
               its menu"
            .into(),
        ..Words::default()
    };
    let from = (Whence::File, "the names in the backup");
    work.marks.left_out("kernel_missing", paths, from, words);
}

/// Where GRUB's menu is made of the files in `/boot/loader/entries`: whether
/// they are in the backup.  grub2-mkconfig doesn't make them.  WHOLE are the
/// kernels.
fn entries(work: &mut Work<'_>, whole: &[String]) {
    // autoreviewed: original kept
    let facts = work.facts;
    let files = &facts.loader_entries;
    let set = facts.grub_setting("GRUB_ENABLE_BLSCFG");
    let mut menus = facts.grub_cfg.values().filter_map(Found::here).peekable();
    // Red Hat's systems do it so, if nothing says otherwise.
    let usual = work.family == Family::RedHat && menus.peek().is_none();
    let why = if menus.any(|g| g.bls) {
        "GRUB's menu is made of them, by grub.cfg".into()
    } else if let Some((file, "true")) = &set {
        format!("GRUB's menu is made of them, by {}", show(file.as_bytes()))
    } else if usual {
        "GRUB's menu is made of them on such a system".into()
    } else {
        return;
    };
    if files.is_empty() {
        let words = Words {
            what: "/boot/loader/entries has no files in the backup".into(),
            why,
            risk: "the menu is empty then, and the system doesn't start: nothing in the restore \
                   makes them again"
                .into(),
            ..Words::default()
        };
        let from = (Whence::File, "the names in /boot");
        work.marks.left_out("no_entries", Vec::new(), from, words);
        return;
    }
    let has = |v: &String| {
        let named = |(name, g): (&String, &Found<GrubFacts>)| {
            name.contains(&v[..]) || g.here().is_some_and(|g| g.kernels.contains(v))
        };
        files.iter().any(named)
    };
    let without: Vec<&str> = whole.iter().filter(|v| !has(v)).map(|v| &v[..]).collect();
    if !without.is_empty() {
        let text = format!(
            "GRUB's menu won't have {}: no file in /boot/loader/entries is for it",
            show(without.join(", ").as_bytes())
        );
        work.marks.note("no_entry", text);
    }
}

fn host(work: &mut Work<'_>) -> Value {
    let name = work.facts.hostname.here();
    if name.is_some() {
        work.marks
            .value("/host/hostname".into(), Whence::File, "/etc/hostname");
    }
    Obj::new().set("hostname", name).build()
}

fn os(work: &mut Work<'_>, kernel: Option<String>) -> Value {
    // autorewritten
    let facts = work.facts;
    let get = |key: &str| {
        let value = facts.os_release.here()?.get(key)?;
        Some(value).filter(|v| !v.is_empty())
    };
    let value = Obj::new()
        .set("id", get("ID"))
        .set("version_id", get("VERSION_ID"))
        .set("version_codename", get("VERSION_CODENAME"))
        .set("machine", "x86_64")
        .set("kernel_release", kernel)
        .build();
    let file = if facts.os_copy.is_some() {
        "/usr/lib/os-release"
    } else {
        "/etc/os-release"
    };
    // Those of os-release that it has.
    let mut keys = vec!["id", "version_id", "version_codename"];
    keys.retain(|k| value.get_str(k).is_some());
    let paths: Vec<String> = keys.iter().map(|k| format!("/os/{k}")).collect();

    for (key, path) in keys.iter().zip(&paths) {
        let given = facts.os_set.as_ref().is_some_and(|s| s.keys.contains(key));
        let (from, source) = if given {
            (Whence::User, "--set")
        } else {
            (Whence::File, file)
        };
        work.marks.value(path.clone(), from, source);
    }
    system::say(work);
    if let Some(why) = &facts.os_copy {
        let system = keys.iter().filter_map(|k| value.get_str(k));
        let system: Vec<String> = system.map(|v| show(v.as_bytes())).collect();
        let words = Words {
            what: format!("the system is taken to be {}", system.join(" ")),
            why: format!("/etc/os-release can't be used ({why})"),
            risk: "a system that was made from this one can start in another way, and then \
                   doesn't start"
                .into(),
            ..Words::default()
        };
        work.marks
            .guess("os_release_copy", paths, (Whence::File, file), words);
    }
    let path = "/os/kernel_release".into();
    work.marks
        .value(path, Whence::Derived, "the installed kernels");
    value
}

/// What the user is told of the boot, and one thing to accept.
fn tell(work: &mut Work<'_>) {
    // autorewritten
    if !work.uefi {
        if work.family == Family::Debian {
            work.marks.note(
                "debconf_device",
                "grub-pc remembers its disk by the hardware: its next update asks for the new \
                 one",
            );
        }
        if let Some(d) = work.disks.iter().find(|d| d.grub && d.gpt) {
            let text = format!(
                "whether the active flag was set in the protective MBR of {} isn't recorded, \
                 so it isn't: some old firmware wants it",
                d.name
            );
            work.marks.note("pmbr_active", text);
        }
    }
    if work.facts.names.kept.contains_key("etc/multipath.conf") {
        work.marks.note(
            "multipath_conf",
            "/etc/multipath.conf is there, but no record has a disk on multipath",
        );
    }
    attributes(work);
    let gpt = work.disks.iter().filter(|d| d.gpt);
    let gpt: Vec<&str> = gpt.map(|d| d.name.as_str()).collect();
    if !gpt.is_empty() {
        let text = format!(
            "not recorded: the partitions' GUIDs and names on {}, which are new, and their \
             attributes, of which none is set",
            gpt.join(", ")
        );
        work.marks.note("not_recorded", text);
    }
    let contents = work.contents.iter();
    let without = contents.filter(|(_, c)| c.label.is_none() && c.kind != "LVM2_member");
    let without: Vec<String> = without.map(|(name, _)| work.called(name)).collect();
    if !without.is_empty() {
        let text = format!(
            "nothing in the backup names a label of {}: if there was one, it is lost",
            without.join(", ")
        );
        work.marks.note("no_label", text);
    }
}

/// What of the files' attributes a backup made without `-z` lacks.
fn attributes(work: &mut Work<'_>) {
    // autorewritten
    let facts = work.facts;
    let Some(config) = facts.config.here().filter(|c| !c.xattrs) else {
        return;
    };
    // Mondo has star keep them always, in its own sets.
    let many = "come back without their SELinux labels";
    let whose = match (config.star, facts.names.all_bigs()) {
        (false, _) => Some(("the files".to_string(), many)),
        (true, 0) => None,
        (true, 1) => Some((
            "the one big file, which Mondo keeps by itself,".into(),
            "comes back without its SELinux label",
        )),
        (true, n) => {
            let whose = format!("the {n} big files, which Mondo keeps by themselves,");
            Some((whose, many))
        }
    };
    if let (Some((whose, come_back)), Some(selinux)) = (&whose, selinux(work)) {
        let words = Words {
            what: format!("{whose} {come_back}"),
            why: format!(
                "the backup was made without Mondo's `-z`, which keeps them, and {selinux}"
            ),
            risk: "the system may not start until it is relabelled.  Right after `bko-mondo \
                   unpack`, give `touch /mnt/bko-target/.autorelabel`: the first start does it \
                   then"
                .into(),
            ..Words::default()
        };
        let from = (Whence::Record, "mondorestore.cfg");
        work.marks.left_out("no_labels", Vec::new(), from, words);
    }
    let lost = match (whose, config.acls) {
        (Some((whose, _)), acls) => format!(
            "{}file capabilities and other extended attributes of {}",
            if acls { "" } else { "ACLs, " },
            whose.trim_end_matches(',')
        ),
        // star runs a second time without them.
        (None, false) => "some files' ACLs".into(),
        (None, true) => return,
    };
    let text = format!("made without Mondo's `-z`, so not in the backup: {lost}");
    work.marks.note("no_attributes", text);
}

/// Why the files' labels are needed, if they are.
fn selinux(work: &Work<'_>) -> Option<&'static str> {
    // autorewritten
    match &work.facts.selinux {
        Found::Here(s) => match s.get("SELINUX").map(String::as_str) {
            Some("enforcing") => Some("SELinux is enforcing"),
            Some("permissive" | "disabled") => None,
            _ => Some("SELinux may be enforcing: /etc/selinux/config doesn't say"),
        },
        // It is there, so it may be.
        Found::Bad(_) => Some("SELinux may be enforcing: /etc/selinux/config can't be used"),
        // All systems of this family have it.
        Found::Absent if work.family == Family::RedHat => {
            Some("SELinux may be enforcing: /etc/selinux/config isn't in the backup")
        }
        Found::Absent => None,
    }
}

/// `boot.grub`, once it is sure that GRUB 2 is the loader.
fn grub(work: &mut Work<'_>) -> Result<Value, Refusal> {
    // autorewritten
    let facts = work.facts;
    let no = |why: String| Err(Refusal::new("loader", why));
    // UEFI goes by the files: Mondo writes GRUB whatever it is.
    if !work.uefi {
        let name = facts.config.here().and_then(|c| c.loader_name.as_deref());
        match name.unwrap_or("") {
            "" => return no("no loader was found (mondorestore.cfg names none)".into()),
            n if n.eq_ignore_ascii_case("GRUB") => {}
            n => {
                let name = show(n.as_bytes());
                return no(format!("the loader is {name}; only GRUB 2 is supported"));
            }
        }
    }
    let dir = match work.family {
        Family::Debian => "boot/grub",
        Family::RedHat => "boot/grub2",
    };
    let file = format!("{dir}/grub.cfg");
    if !facts.names.kept.contains_key(&file) {
        return no(format!("no GRUB 2 was found (the backup has no /{file})"));
    }
    let mut cfgs = facts.grub_cfg.iter();
    let cfg = cfgs.find(|(path, _)| refuse::slashless(path) == file);
    let lang = cfg.and_then(|(_, g)| g.here()?.lang.as_deref());
    if lang.is_some() {
        let path = "/boot/grub/grub_cfg/lang".into();
        work.marks.value(path, Whence::File, &format!("/{file}"));
    }
    let mut settings = Obj::new();
    for key in ["GRUB_DISTRIBUTOR", "GRUB_ENABLE_CRYPTODISK"] {
        // A file that can't be used may have another value for it.
        if facts.grub_unread(key).is_none() {
            // Between the words of a command a tab is as good as a space.
            let value = facts.grub_setting(key).map(|(_, v)| v.replace('\t', " "));
            settings.put_some(key, value);
        }
    }
    work.marks
        .value("/boot/grub/dir".into(), Whence::File, "the names in /boot");
    Ok(Obj::new()
        .set("dir", format!("/{dir}"))
        .set("grub_cfg", Obj::new().set("lang", lang))
        .set("default_grub", settings)
        .build())
}

/// `boot.initramfs.generator`.
fn generator(work: &mut Work<'_>) -> Result<&'static str, Refusal> {
    // autorewritten
    const DRACUT: &str = "dracut";
    const TOOLS: &str = "initramfs-tools";
    const ANSWER: &str = "boot.generator";
    let debian = work.family == Family::Debian;
    let kept = &work.facts.names.kept;
    let any = |names: [&str; 2]| names.iter().any(|n| kept.contains_key(*n));
    let dracut_runs = any(["usr/bin/dracut", "usr/lib/dracut/dracut-init.sh"]);
    let tools_run = any(["usr/sbin/mkinitramfs", "usr/share/initramfs-tools/hooks"]);
    let [dracut_listed, tools_listed] = DPKG.map(|n| kept.contains_key(n));
    // Ubuntu has had dracut since 25.10, with most of initramfs-tools beside it:
    // there the one that dpkg lists is it, if its program is there too.
    let by_dpkg = match (dracut_listed, tools_listed) {
        (true, false) if debian && dracut_runs => Some(DRACUT),
        (false, true) if debian && tools_run => Some(TOOLS),
        _ => None,
    };
    let dracut = dracut_runs || dracut_listed;
    // `load` runs its own family's, and there is no other in Red Hat's.
    let tools = debian && (tools_run || tools_listed);
    let found = by_dpkg
        .or(dracut.then_some(DRACUT))
        .or(tools.then_some(TOOLS));
    // Without dpkg's word the core of initramfs-tools may be all there is of it.
    let sure = by_dpkg.is_some() || !debian && dracut;
    let path = "/boot/initramfs/generator".to_string();
    let source = if by_dpkg.is_some() && dracut {
        "the names in /usr and /var/lib/dpkg"
    } else {
        "the names in /usr"
    };

    if let Some(given) = work.asked.get(ANSWER) {
        let (given, there, other) = if given == DRACUT {
            (DRACUT, dracut, tools)
        } else {
            (TOOLS, tools, dracut)
        };
        if !there && (other || !debian && given == TOOLS) {
            let text = format!("--set {ANSWER}={given}: that isn't installed in the backup");
            return Err(Refusal::new(USAGE, text));
        }
        // Where both are installed neither is what the backup says.
        let backup = found.filter(|_| sure).map(|f| (f, source));
        work.marks.answered(ANSWER, path, given, backup);
        return Ok(given);
    }
    let Some(found) = found else {
        let usual = if debian { TOOLS } else { DRACUT };
        let why = "what makes the initramfs: the backup has neither dracut nor initramfs-tools";
        work.marks.need(ANSWER.into(), why, Some(usual.into()));
        return Ok(usual);
    };
    if sure {
        work.marks.value(path, Whence::File, source);
        return Ok(found);
    }
    // Only Debian's come here, and with both of them it is dracut.
    let mut change = Vec::new();
    let why = if dracut && tools {
        change.push(format!("{ANSWER}={TOOLS}"));
        format!("{DRACUT} and {TOOLS} are both installed")
    } else if dracut {
        format!("{TOOLS} is usual on this system, but isn't installed")
    } else if tools_listed {
        format!("of {TOOLS} the backup has only dpkg's list, and not its program")
    } else {
        format!("of {TOOLS} the backup has only the program, and not dpkg's list")
    };
    let words = Words {
        what: format!("the initramfs is made with {found}"),
        why,
        risk: "made with the wrong one, the system may not start".into(),
        change,
        ..Words::default()
    };
    work.marks
        .guess("generator", vec![path], (Whence::Derived, source), words);
    Ok(found)
}

/// `boot.package_db`: the package manager whose list a dump of this system would have, by
/// the system's family; one that is there beside it is a tool.  `None` where the backup
/// hasn't got that one's database.
fn package_db(work: &mut Work<'_>) -> Option<&'static str> {
    // autorewritten
    let (name, places, source) = match work.family {
        Family::Debian => ("dpkg", &[DPKG_DB][..], "the names in /var"),
        Family::RedHat => ("rpm", &RPM_DB[..], "the names in /usr and /var"),
    };
    let kept = &work.facts.names.kept;
    if !places.iter().any(|p| kept.contains_key(*p)) {
        return None;
    }
    work.marks
        .value("/boot/package_db".into(), Whence::File, source);
    Some(name)
}

fn same(a: &str, b: &str) -> bool {
    a.eq_ignore_ascii_case(b)
}

fn file<'a>(esp: &'a Esp, path: &str) -> Option<&'a EspFile> {
    esp.files.iter().find(|f| same(&f.path, path))
}

/// The directories in `EFI/` with a shim or a GRUB of their own.
fn directories(esp: &Esp) -> Vec<String> {
    // autoreviewed: original kept
    let mut all: Vec<String> = Vec::new();
    for f in &esp.files {
        let mut parts = f.path.split('/');
        let (Some(_), Some(dir), Some(name), None) =
            (parts.next(), parts.next(), parts.next(), parts.next())
        else {
            continue;
        };
        let loader = same(name, "shimx64.efi") || same(name, "grubx64.efi");
        let others = same(dir, "BOOT") || same(dir, "Microsoft");
        if loader && !others && !all.iter().any(|d| same(d, dir)) {
            all.push(dir.into());
        }
    }
    all
}

/// `boot.esps`, `boot.efi`, and whether shim comes first.
fn firmware_files(work: &mut Work<'_>) -> Result<(Vec<Value>, Value, bool), Refusal> {
    // autoreviewed: original kept
    let facts = work.facts;
    let mut esps = Vec::new();
    // The one with the system's own loader, in the order of the usual places.
    let mut all: Vec<&Esp> = facts.esps.iter().collect();
    let place = |e: &&Esp| {
        ["/boot/efi", "/efi", "/boot"]
            .iter()
            .position(|m| **m == *e.mount)
    };
    all.sort_by_key(place);
    for e in &all {
        let name = work.at(&e.mount).map(ToString::to_string);
        let mount = show(e.mount.as_bytes());
        let bad = |why: &str| {
            Err(Refusal::new(
                "esp",
                format!("the EFI system partition {mount} {why}"),
            ))
        };
        let Some(name) = name else {
            return bad("is no file system of its own in the records");
        };
        if work.contents[&name].kind != "vfat" {
            return bad("isn't FAT");
        }
        let Some((i, j)) = work.part(&name) else {
            return bad("isn't on a partition");
        };
        let d = &work.disks[i];
        let kind = if d.gpt { ESP } else { "0xef" };
        if d.parts[j].kind != kind {
            return bad(&format!(
                "has a partition of another type, {}.  If it is one, give `--set {name}.type={kind}`",
                d.parts[j].kind
            ));
        }
        esps.push((*e, name));
    }
    let has = |e: &Esp| !directories(e).is_empty() || file(e, "EFI/BOOT/BOOTX64.EFI").is_some();
    let own = esps.iter().find(|(e, _)| !directories(e).is_empty());
    let Some((esp, device)) = own.or_else(|| esps.iter().find(|(e, _)| has(e))) else {
        let systemd = |e: &&Esp| file(e, "EFI/systemd/systemd-bootx64.efi").is_some();
        let why = if all.iter().any(systemd) {
            "the loader is systemd-boot; only GRUB 2 is supported"
        } else {
            "no loader was found (EFI/ has no directory with shimx64.efi or grubx64.efi)"
        };
        return Err(Refusal::new("loader", why));
    };
    let (efi, via_shim) = entry(work, esp, device)?;
    let lists = esps.iter().enumerate().map(|(k, (e, device))| {
        let path = format!("/boot/esps/{k}/contents/files");
        work.marks.value(path, Whence::File, ESP_SOURCE);
        Obj::new()
            .set("device", device.as_str())
            .set("mounted_at", e.mount.as_str())
            .set("contents", Obj::new().set("files", files(e)))
            .build()
    });
    Ok((lists.collect(), efi, via_shim))
}

fn files(esp: &Esp) -> Vec<Value> {
    // autoreviewed: original kept
    let twin = |f: &EspFile| {
        let of = |o: &&EspFile| o.path != f.path && f.sha256.is_some() && o.sha256 == f.sha256;
        esp.files.iter().find(of).map(|o| o.path.as_str())
    };
    let one = |f: &EspFile| {
        let mut o = Obj::new().set("path", f.path.as_str());
        o.put_some("size", f.size);
        o.put_some("same_as", twin(f));
        o.build()
    };
    esp.files.iter().map(one).collect()
}

/// `boot.efi` with the one entry made up for ESP on DEVICE, and whether that one
/// starts shim.
fn entry(work: &mut Work<'_>, esp: &Esp, device: &str) -> Result<(Value, bool), Refusal> {
    // autorewritten
    let dirs = directories(esp);
    let given = work.asked.get("boot.entry");
    let Some(dir) = own_directory(work, &dirs, given)? else {
        no_entry(work);
        return Ok((Value::Null, false));
    };
    if !efi_dir(dir) {
        return Err(NotUnderstood {
            what: ESP_SOURCE.into(),
            line: 0,
            text: format!("a directory in EFI/ is called {dir}"),
        }
        .into());
    }
    let shim = file(esp, &format!("EFI/{dir}/shimx64.efi"));
    let Some(loader) = shim.or_else(|| file(esp, &format!("EFI/{dir}/grubx64.efi"))) else {
        let why = "no loader was found (EFI/ is empty)";
        return Err(Refusal::new("loader", why));
    };
    let (label, source) = match csv_label(esp, dir, &loader.path) {
        Some(label) => (label, format!("EFI/{dir}/BOOTX64.CSV")),
        None => (dir, ESP_SOURCE.into()),
    };
    let entry = Obj::new()
        .set("number", "0000")
        .set("description", label)
        .set("active", true)
        .set("file", format!("\\{}", loader.path.replace('/', "\\")))
        .set("partition", partition(work, device));
    let efi = Obj::new()
        .set("boot_order", vec!["0000"])
        .set("entries", vec![entry])
        .build();
    let words = Words {
        what: format!(
            "the firmware's entry {} for {}",
            show(label.as_bytes()),
            loader.path
        ),
        why: "Mondo doesn't record the firmware's boot entries".into(),
        risk: "the firmware may not find the system by itself, or show it by another name".into(),
        change: other_entries(&dirs, dir),
        ..Words::default()
    };
    let paths = vec!["/boot/efi/entries/0".into()];
    work.marks
        .guess("efi_entry", paths, (Whence::Derived, &source), words);
    if given.is_some() {
        let path = "/boot/efi/entries/0/file".into();
        work.marks.value(path, Whence::User, "--set");
    }
    if shim.is_some() {
        lost_grub(work, esp, dir);
    } else {
        lost_shim(work, esp, dir);
    }
    fallback(work, esp, &dirs, dir);
    Ok((efi, shim.is_some()))
}

/// Which of DIRS is this system's: the one GIVEN, or the only one.  Of more the
/// first stands in until the user has said which.
fn own_directory<'a>(
    work: &mut Work<'_>,
    dirs: &'a [String],
    given: Option<&str>,
) -> Result<Option<&'a str>, Refusal> {
    // autorewritten
    if let Some(given) = given {
        let Some(named) = dirs.iter().find(|d| same(d, given)) else {
            let text =
                format!("--set boot.entry={given}: EFI/ has no such directory with a loader");
            return Err(Refusal::new(USAGE, text));
        };
        return Ok(Some(named));
    }
    if dirs.len() > 1 {
        let all: Vec<String> = dirs.iter().map(|d| show(d.as_bytes())).collect();
        let why = format!(
            "which directory in EFI/ is this system's ({})",
            all.join(", ")
        );
        let offer = own_id(work.facts, dirs);
        work.marks.need("boot.entry".into(), why, offer);
    }
    Ok(dirs.first().map(String::as_str))
}

/// What `BOOTX64.CSV` in the directory DIR calls the loader at PATH, if that can
/// be the name of an entry.
fn csv_label<'a>(esp: &'a Esp, dir: &str, path: &str) -> Option<&'a str> {
    let name = path.rsplit('/').next()?;
    let (_, csv) = esp.csv.iter().find(|(d, _)| same(d, dir))?;
    let (_, label) = csv.here()?.iter().find(|(f, _)| same(f, name))?;
    let label = label.trim();
    let fits = (1..=64).contains(&label.chars().count());
    (fits && !label.contains(char::is_control)).then_some(label)
}

/// The partition DEVICE, as an entry of the firmware's has it.
fn partition(work: &Work<'_>, device: &str) -> Obj {
    // autorewritten
    let (i, j) = work.part(device).unwrap_or_default();
    let disk = &work.disks[i];
    let part = &disk.parts[j];
    Obj::new()
        .set("number", part.number)
        .set("table", if disk.gpt { "gpt" } else { "dos" })
        .set("device", device)
        .set("start_lba", part.start)
        .set("sectors", part.sectors)
}

/// What else is in the directory DIR of ESP says that shim was there too.
fn lost_shim(work: &mut Work<'_>, esp: &Esp, dir: &str) {
    // autorewritten
    let csvs = esp.csv.iter().filter(|(d, _)| same(d, dir));
    let mut rows = csvs.filter_map(|(_, csv)| csv.here()).flatten();
    let why = if rows.any(|(f, _)| same(f, "shimx64.efi")) {
        "BOOTX64.CSV there names it"
    } else if file(esp, &format!("EFI/{dir}/mmx64.efi")).is_some() {
        "mmx64.efi there is only of use with it"
    } else {
        return;
    };
    let words = Words {
        what: format!(
            "EFI/{dir}/shimx64.efi isn't in the backup: the firmware's entry is for GRUB"
        ),
        why: why.into(),
        risk: "with Secure Boot on, the firmware doesn't start the system".into(),
        ..Words::default()
    };
    let paths = vec![
        "/boot/loader/via_shim".into(),
        "/boot/efi/entries/0/file".into(),
    ];
    work.marks
        .left_out("efi_shim", paths, (Whence::File, ESP_SOURCE), words);
}

/// shim starts the GRUB beside it, and that one reads the `grub.cfg` there.
///
/// But the GRUB that Ubuntu signs has `EFI/ubuntu` built in, so that systems made
/// from it can have a second `grub.cfg` there.  KDE neon always has: its
/// installer copies it, and grub-install doesn't.  Of others that are made from
/// Ubuntu only the directory tells that there was one; of the rest it is another
/// system's, whose files may be gone for long.
fn lost_grub(work: &mut Work<'_>, esp: &Esp, dir: &str) {
    // autorewritten
    const COPY: &str = "EFI/ubuntu/grub.cfg";
    let kept = &work.facts.names.kept;
    let ubuntu = format!("{}/EFI/ubuntu", refuse::slashless(&esp.mount));
    let has_copy = !same(dir, "ubuntu")
        && (work.system.0 == "neon" || kept.contains_key(&ubuntu) && from_ubuntu(work.facts));
    let copy_lost = has_copy && file(esp, COPY).is_none();

    let mut gone = vec![
        format!("EFI/{dir}/grubx64.efi"),
        format!("EFI/{dir}/grub.cfg"),
    ];
    gone.retain(|path| file(esp, path).is_none());
    if copy_lost {
        gone.push(COPY.into());
    }
    let (is, it) = match gone.len() {
        0 => return,
        1 => ("isn't", "it"),
        _ => ("aren't", "them"),
    };
    // What `load` does: grub-install on Debian's, and grub2-mkconfig alone on
    // Red Hat's.
    let mut risk = match work.family {
        Family::Debian => format!(
            "the system doesn't start without {it}.  The last steps of the restore install GRUB \
             again, which should put {it} back: look for {it} before the first start"
        ),
        Family::RedHat => format!(
            "the system doesn't start without {it}, and the restore doesn't put {it} back: \
             install the packages of GRUB and shim again before the first start"
        ),
    };
    if copy_lost {
        let more = format!(".  If {COPY} isn't there then, copy EFI/{dir}/grub.cfg to it");
        risk.push_str(&more);
    }
    let words = Words {
        what: format!("{} {is} in the backup", gone.join(" and ")),
        why: "the firmware starts shim, which is there, and shim starts GRUB beside it".into(),
        risk,
        ..Words::default()
    };
    let paths = vec!["/boot/esps".into()];
    work.marks
        .left_out("efi_grub", paths, (Whence::File, ESP_SOURCE), words);
}

/// Whether the system is Ubuntu, or made from it by its own word.
fn from_ubuntu(facts: &Facts) -> bool {
    facts.os_release.here().is_some_and(|os| {
        let ids = ["ID", "ID_LIKE"].iter().filter_map(|k| os.get(*k));
        let mut ids = ids.flat_map(|v| v.split_ascii_whitespace());
        ids.any(|id| id == "ubuntu") || os.contains_key("UBUNTU_CODENAME")
    })
}

fn no_entry(work: &mut Work<'_>) {
    // autorewritten
    let words = Words {
        what: "no entry is made for the firmware, neither for shim nor for GRUB: only \
               EFI/BOOT/BOOTX64.EFI is there"
            .into(),
        why: "EFI/ has no directory of the system's own with a loader".into(),
        risk: "firmware that doesn't try the fallback path doesn't find the system".into(),
        ..Words::default()
    };
    let paths = vec!["/boot/efi".into(), "/boot/loader/via_shim".into()];
    work.marks
        .guess("efi_fallback", paths, (Whence::Derived, ESP_SOURCE), words);
}

/// The answers that take another of DIRS than OWN.
fn other_entries(dirs: &[String], own: &str) -> Vec<String> {
    let others = dirs.iter().filter(|d| *d != own && efi_dir(d));
    others.map(|d| format!("boot.entry={d}")).collect()
}

/// The directory called as the system's `ID`, for an offer.
fn own_id(facts: &Facts, dirs: &[String]) -> Option<String> {
    let id = facts.os_release.here()?.get("ID")?;
    dirs.iter().find(|d| same(d, id)).cloned()
}

/// Whose `EFI/BOOT/BOOTX64.EFI` is, where another system could own it.
fn fallback(work: &mut Work<'_>, esp: &Esp, dirs: &[String], own: &str) {
    // autorewritten
    let Some(fallback) = file(esp, "EFI/BOOT/BOOTX64.EFI") else {
        return;
    };
    let windows = |f: &EspFile| f.path.to_ascii_lowercase().starts_with("efi/microsoft/");
    if dirs.len() < 2 && !esp.files.iter().any(windows) {
        return;
    }
    let elsewhere = |f: &EspFile| {
        let mut parts = f.path.split('/');
        parts.nth(1).is_some_and(|dir| !same(dir, "BOOT"))
    };
    let copy = |f: &EspFile| f.sha256 == fallback.sha256 && elsewhere(f);
    // One that couldn't be read is a copy of nothing.
    if fallback.sha256.is_some() && esp.files.iter().any(copy) {
        return;
    }
    let words = Words {
        what: format!("EFI/BOOT/BOOTX64.EFI is taken for the one of EFI/{own}"),
        why: "more than one system has a loader there, and it is a copy of none of them".into(),
        risk: "another system's fallback loader is replaced".into(),
        change: other_entries(dirs, own),
        ..Words::default()
    };
    let from = (Whence::Derived, ESP_SOURCE);
    work.marks
        .guess("efi_fallback_owner", vec!["/boot/esps".into()], from, words);
}

#[cfg(test)]
mod tests {
    use super::super::NotUnderstood as Odd;
    use super::super::fdisk::{PartKind, TableKind};
    use super::super::testing::*;
    use super::super::{Bad, Found};
    use super::*;

    const DEB_CFG: &str = "/boot/grub/grub.cfg";
    const FILE: &str = "/boot/efi/entries/0/file";
    const LABEL: &str = "/boot/efi/entries/0/description";

    /// The open point CODE of V.
    fn point<'a>(v: &'a Value, code: &str) -> &'a Value {
        let mut all = v.arr_at(&["mondo", "open"]).iter();
        let found = all.find(|o| o.get_str("code") == Some(code));
        found.unwrap_or_else(|| panic!("no {code}"))
    }

    fn list<'a>(v: &'a Value, key: &str) -> Vec<&'a str> {
        v.arr_at(&[key]).iter().filter_map(Value::as_str).collect()
    }

    fn paths<'a>(v: &'a Value, code: &str) -> Vec<&'a str> {
        list(point(v, code), "paths")
    }

    /// The `--set` that CODE's open point offers.
    fn change<'a>(v: &'a Value, code: &str) -> Vec<&'a str> {
        list(point(v, code), "change")
    }

    /// The text of V's note CODE.
    fn note<'a>(v: &'a Value, code: &str) -> Option<&'a str> {
        let mut all = v.arr_at(&["mondo", "notes"]).iter();
        all.find(|n| n.get_str("code") == Some(code))?
            .get_str("text")
    }

    /// Path, whence and source of the values this file gives, in their order.
    fn sources(v: &Value) -> Vec<[&str; 3]> {
        let ours = ["/boot/", "/os/", "/host/", "/firmware/"];
        let all = v.arr_at(&["mondo", "values"]).iter();
        let all = all.map(|o| ["path", "from", "source"].map(|k| o.get_str(k).unwrap()));
        all.filter(|[path, ..]| ours.iter().any(|p| path.starts_with(p)))
            .collect()
    }

    /// Kernels with their modules.
    fn whole(f: &mut Facts, versions: &[&str]) {
        for v in versions {
            keep(f, &format!("boot/vmlinuz-{v} usr/lib/modules/{v}"));
        }
    }

    /// A `deb` started with LINE.
    fn started(line: &str) -> Facts {
        let mut f = deb();
        f.cmdline = Found::Here(cmdline(line));
        f
    }

    fn release(v: &Value) -> Option<&str> {
        v.str_at(&["os", "kernel_release"])
    }

    fn running(v: &Value) -> Vec<&str> {
        let all = v.arr_at(&["boot", "kernels", "installed"]).iter();
        all.filter(|k| k.get_bool("running") == Some(true))
            .filter_map(|k| k.get_str("version"))
            .collect()
    }

    fn made_with(v: &Value) -> &str {
        v.str_at(&["boot", "initramfs", "generator"]).unwrap()
    }

    // The kernels.

    #[test]
    fn kernels_need_their_modules_and_are_sorted_by_number() {
        // autorewritten
        let want = [
            "6.12.0-55.12.1.el10_0.x86_64",
            "6.12.0-211.73.1.el10_2.x86_64",
            "6.12.0-264.25.1.el10_3.x86_64",
        ];
        assert_eq!(kernels(&rlvm()), want);
        let mut f = deb();
        f.names.kept.remove("usr/lib/modules/6.1.0-57-amd64");
        assert_eq!(kernels(&f), ["6.1.0-58-amd64"]);
        // The place before /usr was merged.
        keep(&mut f, "lib/modules/6.1.0-57-amd64");
        assert_eq!(kernels(&f).len(), 2);
    }

    #[test]
    fn versions_are_compared_by_their_numbers() {
        // autorewritten
        for (a, b, want) in [
            ("6.9", "6.10", Ordering::Less),
            ("6.1.0-rc2", "6.1.0-rc10", Ordering::Less),
            ("6.1-a", "6.1-b", Ordering::Less),
            // More behind the same start.
            ("6.1", "6.1.1", Ordering::Less),
            ("6.1", "6.1-rt", Ordering::Less),
            ("6.01", "6.1", Ordering::Equal),
            // No number of 64 bits: by its letters.
            ("5", "18446744073709551616", Ordering::Greater),
        ] {
            assert_eq!(by_number(a, b), want, "{a} {b}");
            assert_eq!(by_number(b, a), want.reverse(), "{b} {a}");
        }
    }

    #[test]
    fn the_running_kernel_is_the_command_lines() {
        // autorewritten
        let v = made(&rlvm(), &[]);
        let want = "6.12.0-264.25.1.el10_3.x86_64";
        assert_eq!(running(&v), [want]);
        assert_eq!(release(&v), Some(want));
        // What is after the last `vmlinuz-`.
        let v = made(
            &started("BOOT_IMAGE=/vmlinuz-a/vmlinuz-6.1.0-57-amd64"),
            &[],
        );
        assert_eq!(running(&v), ["6.1.0-57-amd64"]);
        assert_eq!(release(&v), Some("6.1.0-57-amd64"));
        // One that isn't in the backup: none of the others was running.
        let v = made(&started("BOOT_IMAGE=/vmlinuz-6.1.0-56-amd64"), &[]);
        assert!(running(&v).is_empty());
        assert_eq!(release(&v), Some("6.1.0-58-amd64"));
        assert_eq!(open(&v), ["ext_features", "kernel_missing"]);
    }

    #[test]
    fn without_the_command_line_it_is_guessed_to_be_the_newest() {
        // autorewritten
        let mut f = deb();
        f.cmdline = Found::Absent;
        let v = made(&f, &[]);
        assert_eq!(open(&v), ["ext_features", "running_kernel"]);
        assert_eq!(running(&v), ["6.1.0-58-amd64"]);
        assert_eq!(release(&v), Some("6.1.0-58-amd64"));
        // Each could have been the one.
        let want = [
            "/boot/kernels/installed/0/running",
            "/boot/kernels/installed/1/running",
            "/os/kernel_release",
        ];
        assert_eq!(paths(&v, "running_kernel"), want);
        for path in want {
            assert_eq!(from(&v, path), "derived", "{path}");
        }
        let text = "6.1.0-58-amd64, the newest kernel, is taken for the one that was running; it \
                    may have been 6.1.0-57-amd64";
        assert_eq!(told(&v, "running_kernel", "what"), text);
        let why = "Mondo's log doesn't say which it was";
        assert_eq!(told(&v, "running_kernel", "why"), why);
        f.names.kept.remove("boot/vmlinuz-6.1.0-57-amd64");
        let v = made(&f, &[]);
        assert!(told(&v, "running_kernel", "what").ends_with("the one that was running"));
    }

    /// Red Hat's rescue entry, and a damaged name.
    #[test]
    fn a_running_kernel_without_a_version_is_a_guess() {
        // autorewritten
        for image in ["0-rescue-0123456789abcdef", "&.1.0-58-amd64"] {
            let v = made(
                &started(&format!("BOOT_IMAGE=/vmlinuz-{image} ro quiet")),
                &[],
            );
            assert_eq!(open(&v), ["ext_features", "running_kernel"], "{image}");
            let want = format!(
                "Mondo's log has vmlinuz-{image} for it, which isn't the version of a kernel"
            );
            assert_eq!(told(&v, "running_kernel", "why"), want);
            assert_eq!(running(&v), ["6.1.0-58-amd64"]);
        }
        // The first such word counts, also without a value.
        let v = made(
            &started("BOOT_IMAGE BOOT_IMAGE=/vmlinuz-6.1.0-57-amd64"),
            &[],
        );
        assert_eq!(running(&v), ["6.1.0-58-amd64"]);
    }

    /// kali-old-kernel: the restored system started another one.
    #[test]
    fn a_newer_kernel_than_the_one_that_ran_is_told_of() {
        // autorewritten
        let v = made(&started("BOOT_IMAGE=/vmlinuz-6.1.0-57-amd64 ro quiet"), &[]);
        let text = note(&v, "newer_kernel").unwrap();
        let want = "6.1.0-57-amd64 was running, but 6.1.0-58-amd64 is newer";
        assert!(text.starts_with(want), "{text}");
        // The newest, and one that isn't in the backup: that is an open point.
        for ran in ["6.1.0-58-amd64", "6.1.0-56-amd64"] {
            let v = made(
                &started(&format!("BOOT_IMAGE=/vmlinuz-{ran} ro quiet")),
                &[],
            );
            assert_eq!(note(&v, "newer_kernel"), None, "{ran}");
        }
        // Another name of the same number is no newer one.
        let mut f = started("BOOT_IMAGE=/vmlinuz-7.01");
        whole(&mut f, &["7.01", "7.1"]);
        assert_eq!(note(&made(&f, &[]), "newer_kernel"), None);
    }

    #[test]
    fn a_kernel_that_is_not_whole_is_told() {
        // autorewritten
        // The one that was running, which the log names.
        let mut f = deb();
        f.names.kept.remove("boot/vmlinuz-6.1.0-58-amd64");
        let v = made(&f, &[]);
        assert_eq!(
            told(&v, "kernel_missing", "what"),
            "kernels that aren't whole in the backup: 6.1.0-58-amd64, which was running, has no \
             /boot/vmlinuz-6.1.0-58-amd64.  The layout goes by 6.1.0-57-amd64"
        );
        let want = ["/boot/kernels/installed", "/os/kernel_release"];
        assert_eq!(paths(&v, "kernel_missing"), want);
        // One that only GRUB's menu still has.
        let mut f = ubuefi();
        let menu = here(f.grub_cfg.get_mut(DEB_CFG).unwrap());
        menu.kernels.insert("6.8.0-1-generic".into());
        let v = made(&f, &[]);
        assert_eq!(
            told(&v, "kernel_missing", "what"),
            "kernels that aren't whole in the backup: 6.8.0-1-generic has no \
             /boot/vmlinuz-6.8.0-1-generic and no /usr/lib/modules/6.8.0-1-generic"
        );
        assert_eq!(paths(&v, "kernel_missing"), want[..1]);
        // Its modules can be in the place before /usr was merged.
        keep(&mut f, "lib/modules/6.8.0-1-generic");
        let v = made(&f, &[]);
        let what = told(&v, "kernel_missing", "what");
        assert!(what.ends_with(" has no /boot/vmlinuz-6.8.0-1-generic"));
        // One that only an entry's file has.
        let mut f = ubuefi();
        let mut entry = f.grub_cfg[DEB_CFG].clone();
        here(&mut entry).kernels.insert("6.8.0-2-generic".into());
        f.loader_entries.insert("a.conf".into(), entry);
        let v = made(&f, &[]);
        let what = told(&v, "kernel_missing", "what");
        assert!(what.contains(": 6.8.0-2-generic has no "), "{what}");
        // Modules that a removed one left behind, and a copy of one, are none.
        let mut f = deb();
        keep(
            &mut f,
            "usr/lib/modules/6.1.0-9-amd64 boot/vmlinuz-6.1.0-58-amd64.old",
        );
        assert_eq!(open(&made(&f, &[])), ["ext_features"]);
        // But one that only starts as another does is one.
        keep(&mut f, "boot/vmlinuz-6.1.0-58-amd64-rt");
        assert_eq!(open(&made(&f, &[])), ["ext_features", "kernel_missing"]);
    }

    /// On Ubuntu `config-` and `System.map-` stay behind with a removed
    /// kernel: they are of another package than the image.
    #[test]
    fn what_a_removed_kernel_leaves_is_no_kernel() {
        // autorewritten
        let missing = |f: &Facts| open(&made(f, &[])).contains(&"kernel_missing");
        let mut f = ubuefi();
        here(f.grub_cfg.get_mut(DEB_CFG).unwrap()).kernels =
            ["6.8.0-139-generic", "6.8.0-149-generic"]
                .map(Into::into)
                .into();
        for left in [
            "boot/config-6.8.0-1-generic",
            "boot/System.map-6.8.0-1-generic",
        ] {
            let mut f = f.clone();
            keep(&mut f, left);
            assert!(!missing(&f), "{left}");
            // Without the whole menu nobody can say.
            let mut one = f.clone();
            one.grub_cfg.insert(DEB_CFG.into(), bad("set 3 is damaged"));
            assert!(missing(&one), "{left}");
            let mut one = f.clone();
            let second = "/boot/grub2/grub.cfg".into();
            one.grub_cfg.insert(second, bad("set 3 is damaged"));
            assert!(missing(&one), "{left}");
            here(f.grub_cfg.get_mut(DEB_CFG).unwrap()).kernels.clear();
            assert!(missing(&f), "{left}");
        }
        // An image without its modules is one that the new menu will have.
        keep(&mut f, "boot/vmlinuz-6.8.0-1-generic");
        assert!(missing(&f));
    }

    #[test]
    fn an_open_point_names_no_more_than_100_kernels() {
        // autorewritten
        assert_eq!(KERNELS_MAX, 100);
        // Beside the newest there is one more of its own.
        let mut f = deb();
        f.cmdline = Found::Absent;
        let more: Vec<String> = (1..100).map(|i| format!("5.{i}.0")).collect();
        whole(&mut f, &more.iter().map(String::as_str).collect::<Vec<_>>());
        let names = |f: &Facts| {
            let v = made(f, &[]);
            let what = told(&v, "running_kernel", "what");
            (
                what.matches(" or ").count() + 1,
                what.ends_with(" or an older one"),
            )
        };
        assert_eq!(names(&f), (100, false));
        whole(&mut f, &["5.0.0"]);
        assert_eq!(names(&f), (101, true));

        let mut f = deb();
        for i in 0..100 {
            keep(&mut f, &format!("boot/vmlinuz-5.{i}.0"));
        }
        let names = |f: &Facts| {
            let v = made(f, &[]);
            let what = told(&v, "kernel_missing", "what");
            (
                what.matches(" has no ").count(),
                what.ends_with("; and more"),
            )
        };
        assert_eq!(names(&f), (100, false));
        keep(&mut f, "boot/vmlinuz-5.100.0");
        assert_eq!(names(&f), (100, true));
    }

    /// Rocky's grub.cfg has no kernels: `blscfg` reads them from files.
    #[test]
    fn a_menu_without_its_entries_is_told() {
        // autorewritten
        let v = made(&rlvm(), &[]);
        assert_eq!(note(&v, "no_entry"), None);
        let cfg = "/boot/grub2/grub.cfg";
        let mut none = rlvm();
        none.loader_entries.clear();
        let v = made(&none, &[]);
        assert_eq!(open(&v), ["no_entries", "xfs_features"]);
        let what = "/boot/loader/entries has no files in the backup";
        assert_eq!(told(&v, "no_entries", "what"), what);
        let why = "GRUB's menu is made of them, by grub.cfg";
        assert_eq!(told(&v, "no_entries", "why"), why);
        // By its setting, which has that one word for it.
        here(none.grub_cfg.get_mut(cfg).unwrap()).bls = false;
        assert_eq!(open(&made(&none, &[])), ["xfs_features"]);
        let mut set = none.clone();
        for (word, told) in [("true", true), ("false", false), ("True", false)] {
            here(&mut set.default_grub).insert("GRUB_ENABLE_BLSCFG".into(), word.into());
            let v = made(&set, &[]);
            assert_eq!(open(&v).contains(&"no_entries"), told, "{word}");
            if told {
                let why = point(&v, "no_entries").get_str("why").unwrap();
                assert!(why.ends_with("by /etc/default/grub"), "{why}");
            }
        }
        // Where nothing tells.
        none.grub_cfg.insert(cfg.into(), bad("set 3 is damaged"));
        assert!(open(&made(&none, &[])).contains(&"no_entries"));
        // Debian's menu is made anew from the images.
        let mut f = deb();
        f.grub_cfg.insert(DEB_CFG.into(), bad("set 3 is damaged"));
        assert!(!open(&made(&f, &[])).contains(&"no_entries"));
    }

    #[test]
    fn a_kernel_without_its_entry_is_noted() {
        // autorewritten
        // One of three.
        let mut f = rlvm();
        let gone = f.loader_entries.remove("6.12.0-55.12.1.el10_0.x86_64.conf");
        let v = made(&f, &[]);
        assert_eq!(open(&v), ["xfs_features"]);
        let want = "GRUB's menu won't have 6.12.0-55.12.1.el10_0.x86_64: no file in \
                    /boot/loader/entries is for it";
        assert_eq!(note(&v, "no_entry"), Some(want));
        // The machine's id stands before the version, and any name will do for
        // a file that has the kernel in it.
        let mut entry = gone.unwrap();
        let mut by_name = f.clone();
        let name = "a5d0a11e-6.12.0-55.12.1.el10_0.x86_64.conf";
        by_name.loader_entries.insert(name.into(), entry.clone());
        assert_eq!(note(&made(&by_name, &[]), "no_entry"), None);
        here(&mut entry)
            .kernels
            .insert("6.12.0-55.12.1.el10_0.x86_64".into());
        f.loader_entries.insert("old.conf".into(), entry);
        assert_eq!(note(&made(&f, &[]), "no_entry"), None);
    }

    // What the user is told.

    /// The layout has them in this order, and `accept` knows it by its hash.
    #[test]
    fn the_values_come_in_their_order_with_their_sources() {
        // autorewritten
        let esp = "the files of the EFI system partition";
        let os = "/etc/os-release";
        let want = [
            ["/boot/grub/grub_cfg/lang", "file", DEB_CFG],
            ["/boot/grub/dir", "file", "the names in /boot"],
            ["/boot/initramfs/generator", "file", "the names in /usr"],
            ["/boot/package_db", "file", "the names in /var"],
            ["/boot/efi/entries/0", "derived", "EFI/ubuntu/BOOTX64.CSV"],
            [FILE, "user", "--set"],
            ["/boot/esps/0/contents/files", "file", esp],
            ["/boot/kernels/installed", "file", "the names in /boot"],
            ["/firmware/mode", "record", "boot-type"],
            ["/host/hostname", "file", "/etc/hostname"],
            ["/os/id", "file", os],
            ["/os/version_id", "file", os],
            ["/os/version_codename", "file", os],
            ["/os/kernel_release", "derived", "the installed kernels"],
        ];
        assert_eq!(sources(&made(&ubuefi(), &["boot.entry=ubuntu"])), want);
        let v = made(&ubuefi(), &[]);
        let unasked: Vec<_> = want.into_iter().filter(|w| w[0] != FILE).collect();
        assert_eq!(sources(&v), unasked);
    }

    #[test]
    fn the_notes_come_in_their_order() {
        // autorewritten
        let mut f = started("BOOT_IMAGE=/vmlinuz-6.1.0-57-amd64 resume_offset=1");
        keep(&mut f, "etc/multipath.conf");
        here(&mut f.config).xattrs = false;
        let v = made(&f, &[]);
        let all = v.arr_at(&["mondo", "notes"]).iter();
        let all: Vec<_> = all.filter_map(|n| n.get_str("code")).collect();
        let want = [
            "disk_left_out",
            "newer_kernel",
            "resume_offset",
            "debconf_device",
            "multipath_conf",
            "no_attributes",
            "no_label",
            "left_out",
        ];
        assert_eq!(all, want);
    }

    #[test]
    fn the_open_points_come_in_their_order() {
        // autorewritten
        let mut f = lacking(&["grub.cfg"]);
        f.names.kept.remove(DPKG[1]);
        f.os_copy = Some("set 2 is damaged".into());
        f.cmdline = Found::Absent;
        keep(&mut f, "boot/vmlinuz-6.8.0-1-generic");
        let files = &mut f.esps[0].files;
        files[0] = loader("EFI/BOOT/BOOTX64.EFI", 5, &"e".repeat(64));
        files.push(plain("EFI/Microsoft/Boot/bootmgfw.efi"));
        let want = [
            "generator",
            "efi_entry",
            "efi_grub",
            "efi_fallback_owner",
            "kernel_missing",
            "running_kernel",
            "os_release_copy",
        ];
        let v = made(&f, &[]);
        let all = v.arr_at(&["mondo", "open"]).iter();
        let mut all: Vec<_> = all.filter_map(|o| o.get_str("code")).collect();
        all.retain(|code| want.contains(code));
        assert_eq!(all, want);
    }

    #[test]
    fn the_notes_of_the_real_machines() {
        // autorewritten
        let want = ["debconf_device", "disk_left_out", "left_out", "no_label"];
        assert_eq!(notes(&made(&deb(), &[])), want);
        let want = [
            "disk_left_out",
            "left_out",
            "multipath_conf",
            "no_label",
            "not_recorded",
        ];
        assert_eq!(notes(&made(&ubuefi(), &[])), want);
        let want = [
            "disk_left_out",
            "left_out",
            "lvm_devices",
            "no_label",
            "not_recorded",
            "pmbr_active",
        ];
        let v = made(&rlvm(), &[]);
        assert_eq!(notes(&v), want);
        // Swap can have a label, a physical volume can't.
        let want = "nothing in the backup names a label of rl_rocky10-lvm/root, \
                    rl_rocky10-lvm/swap, vda2: if there was one, it is lost";
        assert_eq!(note(&v, "no_label"), Some(want));
    }

    /// GRUB is on the first disk, which has an MBR.
    #[test]
    fn the_active_flag_matters_only_where_grub_is() {
        // autorewritten
        let mut f = deb();
        here(&mut f.fdisk)[1] = disk(
            "/dev/vdb",
            12_884_901_888,
            TableKind::Gpt,
            "aaaaaaaa-1ce1-4f69-b7fd-dc78158014ff",
            &["1 2048 20967424 Linux filesystem"],
        );
        here(&mut f.partitions).push(("vdb1".into(), 10_483_712));
        row(&mut f, &format!("/dev/vdb1 /srv ext4 10483712 {UROOT}"));
        line(&mut f, &format!("UUID={UROOT} /srv ext4 defaults 2"));
        mount(&mut f, "/dev/vdb1 /srv ext4 rw,relatime");
        free(&mut f, "/dev/vdb1", "/srv", 10_218_772, 24, 9_678_000);
        below(&mut f, "srv", 1);
        let v = made(&f, &[]);
        let text = note(&v, "not_recorded").unwrap();
        assert!(text.contains("names on vdb, which"), "{text}");
        assert_eq!(note(&v, "pmbr_active"), None);
    }

    #[test]
    fn selinux_without_labels_is_an_open_point() {
        // autorewritten
        let mut f = rlvm();
        here(&mut f.config).xattrs = false;
        here(&mut f.config).star = false;
        let v = made(&f, &[]);
        assert_eq!(open(&v), ["no_labels", "xfs_features"]);
        let what = "the files come back without their SELinux labels";
        assert_eq!(told(&v, "no_labels", "what"), what);
        assert!(told(&v, "no_labels", "why").ends_with("and SELinux is enforcing"));
        // In the rescue system / is another one.
        assert!(told(&v, "no_labels", "risk").contains("`touch /mnt/bko-target/.autorelabel`"));
        for off in ["permissive", "disabled"] {
            f.selinux = shell(&[("SELINUX", off)]);
            assert_eq!(open(&made(&f, &[])), ["xfs_features"], "{off}");
        }
        // Neither one that can't be used, nor one that is missing or has another
        // word or none, says that it is off.
        for (selinux, why) in [
            (bad("set 0 is damaged"), "can't be used"),
            (shell(&[("SELINUX", "enforcinc")]), "doesn't say"),
            (shell(&[]), "doesn't say"),
            (Found::Absent, "isn't in the backup"),
        ] {
            f.selinux = selinux;
            let v = made(&f, &[]);
            assert_eq!(open(&v), ["no_labels", "xfs_features"], "{why}");
            assert!(told(&v, "no_labels", "why").ends_with(why), "{why}");
        }
    }

    /// Mondo has star keep the attributes in any case, but not those of big
    /// files.
    #[test]
    fn a_star_backup_without_attributes_lacks_those_of_big_files() {
        // autorewritten
        let mut f = rlvm();
        assert_eq!(note(&made(&f, &[]), "no_attributes"), None);
        here(&mut f.config).xattrs = false;
        for (bigs, whose, come_back) in [
            (
                [("srv".into(), 1), ("usr".into(), 3)].into(),
                "the 4 big files, which Mondo keeps by themselves",
                "come back without their SELinux labels",
            ),
            (
                [("srv".into(), 1)].into(),
                "the one big file, which Mondo keeps by itself",
                "comes back without its SELinux label",
            ),
        ] {
            f.names.bigs = bigs;
            let v = made(&f, &[]);
            let want = format!("{whose}, {come_back}");
            assert_eq!(told(&v, "no_labels", "what"), want);
            let want = format!(
                "made without Mondo's `-z`, so not in the backup: file capabilities and other \
                 extended attributes of {whose}"
            );
            assert_eq!(note(&v, "no_attributes"), Some(&want[..]));
        }
        // Without any all is there, but for what star left out.
        f.names.bigs.clear();
        let v = made(&f, &[]);
        assert_eq!(open(&v), ["xfs_features"]);
        assert_eq!(note(&v, "no_attributes"), None);
        here(&mut f.config).acls = false;
        let want = "made without Mondo's `-z`, so not in the backup: some files' ACLs";
        assert_eq!(note(&made(&f, &[]), "no_attributes"), Some(want));
    }

    /// Debian has no labels, but `ping` has a capability.
    #[test]
    fn lost_attributes_are_noted() {
        // autorewritten
        let mut f = deb();
        assert_eq!(note(&made(&f, &[]), "no_attributes"), None);
        here(&mut f.config).xattrs = false;
        let want = "made without Mondo's `-z`, so not in the backup: file capabilities and other \
                    extended attributes of the files";
        assert_eq!(note(&made(&f, &[]), "no_attributes"), Some(want));
        here(&mut f.config).acls = false;
        let want = "made without Mondo's `-z`, so not in the backup: ACLs, file capabilities and \
                    other extended attributes of the files";
        let v = made(&f, &[]);
        assert_eq!(note(&v, "no_attributes"), Some(want));
        assert_eq!(open(&v), ["ext_features"]);
    }

    #[test]
    fn hibernation_is_passed_on() {
        // autorewritten
        let offset = "/boot/cmdline/storage/resume_offset";
        let mut f = ubuefi();
        let words = format!("root=UUID={UROOT} resume=UUID={UROOT} resume_offset=34816");
        f.cmdline = Found::Here(cmdline(&words));
        let v = made(&f, &[]);
        assert_eq!(at(&v, offset).as_str(), Some("34816"));
        let text = note(&v, "resume_offset").unwrap();
        assert!(text.starts_with("resume_offset=34816: "), "{text}");
        // The first such word counts, also without a value.
        let v = made(&started("resume_offset resume_offset=1"), &[]);
        assert!(at(&v, offset).is_null());
        assert_eq!(note(&v, "resume_offset"), None);

        let resume = "/boot/initramfs/resume";
        let mut f = deb();
        let want = format!("UUID={SWAP}");
        assert_eq!(at(&made(&f, &[]), resume).as_str(), Some(&want[..]));
        f.resume = shell(&[("RESUME", "")]);
        assert!(at(&made(&f, &[]), resume).is_null());
    }

    // The system and its packages.

    #[test]
    fn the_system_is_os_releases_or_the_users() {
        // autorewritten
        let of = |v: &Value, key: &str| {
            let path = format!("/os/{key}");
            let is = sources(v).into_iter().filter(|s| s[0] == path);
            is.map(|s| s[2].to_string()).collect::<Vec<_>>()
        };
        // The user's word counts only for what the file hasn't got.
        let mut f = deb();
        f.os_release = shell(&[("ID", ""), ("VERSION_CODENAME", "bookworm")]);
        let v = made(&f, &["os=debian:12"]);
        assert_eq!(v.str_at(&["os", "id"]), Some("debian"));
        assert_eq!(of(&v, "id"), ["--set"]);
        assert_eq!(of(&v, "version_id"), ["--set"]);
        assert_eq!(of(&v, "version_codename"), ["/etc/os-release"]);
        // An empty one is none.
        here(&mut f.os_release).insert("VERSION_CODENAME".into(), String::new());
        let v = made(&f, &["os=debian:12"]);
        assert!(at(&v, "/os/version_codename").is_null());
        assert!(of(&v, "version_codename").is_empty());

        // Its copy is taken, and that is said once more at each value.
        let mut f = deb();
        f.os_copy = Some("set 2 is damaged".into());
        let v = made(&f, &[]);
        assert_eq!(open(&v), ["ext_features", "os_release_copy"]);
        let what = "the system is taken to be debian 12 bookworm";
        assert_eq!(told(&v, "os_release_copy", "what"), what);
        let why = "/etc/os-release can't be used (set 2 is damaged)";
        assert_eq!(told(&v, "os_release_copy", "why"), why);
        let want = ["/os/id", "/os/version_id", "/os/version_codename"];
        assert_eq!(paths(&v, "os_release_copy"), want);
        for key in ["id", "version_id", "version_codename"] {
            assert_eq!(of(&v, key), ["/usr/lib/os-release"; 2], "{key}");
        }
    }

    /// Another manager's database is a tool's, and no reason to name that one.
    #[test]
    fn whose_packages_goes_by_the_family_and_its_own_database() {
        // autorewritten
        let db = |f: &Facts, set: &[&str]| {
            let v = made(f, set);
            let db = v.at(&["boot", "package_db"]).map(|d| d.as_str().unwrap());
            let named = sources(&v).into_iter();
            let named = named.filter(|s| s[0] == "/boot/package_db").count();
            assert_eq!(named, usize::from(db.is_some()));
            db.map(str::to_string)
        };
        for (f, own, name, other, id) in [
            (deb(), &[DPKG_DB][..], "dpkg", &RPM_DB[..], "os=debian:12"),
            (rlvm(), &RPM_DB[..], "rpm", &[DPKG_DB][..], "os=rocky:10"),
        ] {
            let mut none = f.clone();
            for n in own.iter().chain(other) {
                none.names.kept.remove(*n);
            }
            assert_eq!(db(&none, &[]), None);
            for n in own {
                let mut f = none.clone();
                keep(&mut f, n);
                assert_eq!(db(&f, &[]).as_deref(), Some(name), "{n}");
                keep(&mut f, &other.join(" "));
                assert_eq!(db(&f, &[]).as_deref(), Some(name), "{n} and {other:?}");
                // By the user's word for the system as well.
                f.os_release = Found::Absent;
                assert_eq!(db(&f, &[id]).as_deref(), Some(name), "{id}");
            }
            keep(&mut none, &other.join(" "));
            assert_eq!(db(&none, &[]), None, "only {other:?}");
        }
        // As a dump has it: the names, the places and the families.
        let holt = include_str!("../../../holt/src/boot/packages.rs");
        for has in [
            "Self::Dpkg => \"dpkg\"",
            "Self::Rpm => \"rpm\"",
            &format!("Self::Dpkg => sys\n                .read(\"/{DPKG_DB}\")"),
            &format!(
                "sys.is_dir(\"/{}\") || sys.is_dir(\"/{}\")",
                RPM_DB[0], RPM_DB[1]
            ),
            "\"debian\" | \"ubuntu\" => PackageDb::Dpkg",
            "\"fedora\" | \"rhel\" | \"centos\" | ",
        ] {
            assert!(holt.contains(has), "{has}");
        }
    }

    // GRUB, and what makes the initramfs.

    #[test]
    fn only_grub_2_is_a_loader() {
        // autorewritten
        let named = |mut f: Facts, name: Option<&str>| {
            here(&mut f.config).loader_name = name.map(Into::into);
            f
        };
        refused(&named(deb(), Some("LILO")), &[], "loader", "is LILO");
        for none in [None, Some("")] {
            refused(&named(deb(), none), &[], "loader", "names none");
        }
        made(&named(deb(), Some("grub")), &[]);
        // GRUB 1 has a menu.lst.
        let mut f = deb();
        f.names.kept.remove("boot/grub/grub.cfg");
        keep(&mut f, "boot/grub/menu.lst");
        refused(&f, &[], "loader", "no /boot/grub/grub.cfg");
        // UEFI goes by the files: Mondo writes GRUB whatever it is.
        let v = made(&named(ubuefi(), Some("ELILO")), &[]);
        assert_eq!(open(&v), ["efi_entry", "ext_features"]);
    }

    #[test]
    fn grubs_settings_are_passed_on() {
        // autorewritten
        let distributor = |f: &Facts| {
            let v = made(f, &[]);
            let v = at(&v, "/boot/grub/default_grub/GRUB_DISTRIBUTOR");
            v.as_str().unwrap().to_string()
        };
        let mut f = deb();
        let set = |value| shell(&[("GRUB_DISTRIBUTOR", value)]);
        f.default_grub = set("a\tb");
        assert_eq!(distributor(&f), "a b");
        f.grub_drop_ins.insert("a.cfg".into(), set("c"));
        assert_eq!(distributor(&f), "c");
        // One that can't be read may have another.
        f.grub_drop_ins
            .insert("b.cfg".into(), bad("set 3 is damaged"));
        let v = made(&f, &[]);
        let all = at(&v, "/boot/grub/default_grub");
        assert!(all.get("GRUB_DISTRIBUTOR").is_none());
        assert_eq!(v.str_at(&["boot", "grub", "dir"]), Some("/boot/grub"));
        let v = made(&rlvm(), &[]);
        assert_eq!(v.str_at(&["boot", "grub", "dir"]), Some("/boot/grub2"));
    }

    #[test]
    fn what_makes_the_initramfs() {
        // autorewritten
        const DRACUT: &str = "boot.generator=dracut";
        const TOOLS: &str = "boot.generator=initramfs-tools";
        let sure = |f: &Facts, set: &[&str], want: &str| {
            let v = made(f, set);
            assert_eq!(made_with(&v), want);
            assert_eq!(open(&v), ["ext_features"]);
        };
        let guessed = |f: &Facts, want: &str, why: &str, other: &[&str]| {
            let v = made(f, &[]);
            assert_eq!(made_with(&v), want);
            assert_eq!(open(&v), ["ext_features", "generator"]);
            assert_eq!(told(&v, "generator", "why"), why);
            assert_eq!(change(&v, "generator"), other);
        };
        let both = "dracut and initramfs-tools are both installed";
        let mut f = deb();
        f.names.kept.remove(DPKG[1]);
        keep(&mut f, "usr/bin/dracut");
        guessed(&f, "dracut", both, &[TOOLS]);
        sure(&f, &[TOOLS], "initramfs-tools");
        sure(&f, &[DRACUT], "dracut");
        // Against what alone is there: `load` would find nothing to run.
        refused(&deb(), &[DRACUT], "usage", "isn't installed");

        // Neither is there.
        let mut f = deb();
        f.names
            .kept
            .retain(|n, _| !n.contains("mkinitramfs") && !n.contains("initramfs-tools"));
        let s = stopped(&f, &[]);
        assert_eq!(s.why.code, "needs_answer");
        assert_eq!(s.needs[0].name, "boot.generator");
        assert_eq!(s.needs[0].offer.as_deref(), Some("initramfs-tools"));
        sure(&f, &[DRACUT], "dracut");
        keep(&mut f, "usr/bin/dracut");
        let why = "initramfs-tools is usual on this system, but isn't installed";
        guessed(&f, "dracut", why, &[]);

        // Ubuntu 26.04 has initramfs-tools-core beside dracut, and any system can
        // have dracut-core: the package that uses it decides.
        let mut f = deb();
        f.names.kept.remove(DPKG[1]);
        keep(&mut f, &format!("usr/bin/dracut {}", DPKG[0]));
        sure(&f, &[], "dracut");
        let source = "the names in /usr and /var/lib/dpkg";
        let want = ["/boot/initramfs/generator", "file", source];
        assert!(sources(&made(&f, &[])).contains(&want));
        // Against dpkg's word.
        let v = made(&f, &[TOOLS]);
        assert_eq!(made_with(&v), "initramfs-tools");
        assert_eq!(open(&v), ["ext_features", "overruled"]);
        // Its tool is lost.
        f.names.kept.remove("usr/bin/dracut");
        guessed(&f, "dracut", both, &[TOOLS]);
        let mut f = deb();
        keep(&mut f, &format!("usr/bin/dracut {}", DPKG[1]));
        sure(&f, &[], "initramfs-tools");
        keep(&mut f, DPKG[0]);
        guessed(&f, "dracut", both, &[TOOLS]);
        // All of dracut is lost: the core of initramfs-tools proves nothing.
        let mut f = deb();
        f.names.kept.remove(DPKG[1]);
        let why = "of initramfs-tools the backup has only the program, and not dpkg's list";
        guessed(&f, "initramfs-tools", why, &[]);
        let mut f = deb();
        f.names.kept.remove("usr/sbin/mkinitramfs");
        f.names.kept.remove("usr/share/initramfs-tools/hooks");
        let why = "of initramfs-tools the backup has only dpkg's list, and not its program";
        guessed(&f, "initramfs-tools", why, &[]);
    }

    /// Its `load` runs dracut alone, whatever else is there.
    #[test]
    fn red_hats_initramfs_is_dracuts() {
        // autorewritten
        let tools = &["boot.generator=initramfs-tools"];
        refused(&rlvm(), tools, "usage", "isn't installed");
        let mut f = rlvm();
        keep(&mut f, "usr/sbin/mkinitramfs");
        assert_eq!(open(&made(&f, &[])), ["xfs_features"]);
        f.names.kept.retain(|n, _| !n.contains("dracut"));
        let s = stopped(&f, &[]);
        assert_eq!(s.needs[0].name, "boot.generator");
        assert_eq!(s.needs[0].offer.as_deref(), Some("dracut"));
        refused(&f, tools, "usage", "isn't installed");
        assert_eq!(made_with(&made(&f, &["boot.generator=dracut"])), "dracut");
    }

    // The EFI system partition.

    #[test]
    fn the_real_esp_and_its_entry() {
        // autorewritten
        let v = made(&ubuefi(), &[]);
        let files = v.arr_at(&["boot", "esps", "0", "contents", "files"]);
        assert_eq!(files[0].get_str("same_as"), Some("EFI/ubuntu/shimx64.efi"));
        assert_eq!(files[7].get_str("same_as"), Some("EFI/BOOT/BOOTX64.EFI"));
        assert_eq!(files[5].get_u64("size"), Some(2_660_232));
        // A copy of nothing, and one that wasn't read.
        assert!(files[5].get("same_as").is_none());
        assert!(files[1].get("same_as").is_none());
        let e = at(&v, "/boot/efi/entries/0");
        assert_eq!(e.get_str("description"), Some("Ubuntu"));
        assert_eq!(e.get_str("file"), Some("\\EFI\\ubuntu\\shimx64.efi"));
        let part = at(e, "/partition");
        assert_eq!(part.get_u64("number"), Some(1));
        assert_eq!(part.get_str("table"), Some("gpt"));
        assert_eq!(part.get_str("device"), Some("vda1"));
        assert_eq!(part.get_u64("start_lba"), Some(2048));
        assert_eq!(part.get_u64("sectors"), Some(1_562_624));
        assert_eq!(v.bool_at(&["boot", "loader", "via_shim"]), Some(true));
        let lang = at(&v, "/boot/grub/grub_cfg/lang");
        assert_eq!(lang.as_str(), Some("en_US"));
    }

    #[test]
    fn the_esp_is_fat_on_a_partition_of_its_type() {
        // autorewritten
        let mut f = ubuefi();
        vda(&mut f).parts[0].kind = PartKind::Gpt("Linux filesystem".into());
        refused(&f, &[], "esp", "--set vda1.type=c12a7328");
        let v = made(&f, &["vda1.type=C12A7328-F81F-11D2-BA4B-00A0C93EC93B"]);
        assert_eq!(open(&v), ["efi_entry", "ext_features", "overruled"]);
        let mut f = ubuefi();
        here(&mut f.mountlist)[1].format = "ext4".into();
        here(&mut f.mountlist)[1].id = Some(BOOT.into());
        here(&mut f.fstab)[1].fstype = "ext4".into();
        here(&mut f.fstab)[1].spec = format!("UUID={BOOT}");
        here(&mut f.mounts)[1].fstype = "ext4".into();
        refused(&f, &[], "esp", "isn't FAT");
    }

    #[test]
    fn uefi_from_an_mbr() {
        // autorewritten
        let mut f = ubuefi();
        *vda(&mut f) = disk(
            "/dev/vda",
            17_179_869_184,
            TableKind::Dos,
            "11223344",
            &["1 2048 1562624 ef", "2 1564672 31987712 83"],
        );
        // It names the module of the other table.
        for g in f.grub_cfg.values_mut() {
            here(g).modules.clear();
        }
        let v = made(&f, &[]);
        let table = at(&v, "/boot/efi/entries/0/partition/table");
        assert_eq!(table.as_str(), Some("dos"));
        assert_eq!(open(&v), ["efi_entry", "ext_features"]);
        vda(&mut f).parts[0].kind = PartKind::Mbr(0x0c);
        refused(&f, &[], "esp", "--set vda1.type=0xef");
    }

    /// A `ubuefi` with a second ESP at MOUNT, on a disk of its own, listed first.
    fn two_esps(mount_at: &str, files: Vec<EspFile>) -> Facts {
        // autorewritten
        let mut f = ubuefi();
        here(&mut f.fdisk)[1] = disk(
            "/dev/vdb",
            10_737_418_240,
            TableKind::Gpt,
            "aaaaaaaa-1ce1-4f69-b7fd-dc78158014ff",
            &["1 2048 1562624 EFI System"],
        );
        here(&mut f.partitions).push(("vdb1".into(), 781_312));
        row(
            &mut f,
            &format!("/dev/vdb1 {mount_at} vfat 781312 AA75-11F7"),
        );
        line(&mut f, &format!("UUID=AA75-11F7 {mount_at} vfat defaults"));
        mount(&mut f, &format!("/dev/vdb1 {mount_at} vfat rw"));
        free(&mut f, "/dev/vdb1", mount_at, 779_748, 6288, 773_460);
        let second = Esp {
            mount: mount_at.into(),
            files,
            ..Esp::default()
        };
        f.esps.insert(0, second);
        f
    }

    #[test]
    fn of_two_esps_the_one_with_the_systems_own_loader_counts() {
        // autorewritten
        let entry_on = |v: &Value| {
            let device = at(v, "/boot/efi/entries/0/partition/device");
            device.as_str().unwrap().to_string()
        };
        let mounts = |v: &Value| {
            let all = v.arr_at(&["boot", "esps"]).iter();
            let all = all.map(|e| ["mounted_at", "device"].map(|k| e.get_str(k).unwrap().into()));
            all.collect::<Vec<[String; 2]>>()
        };
        let own = || vec![plain("EFI/other/grubx64.efi")];
        // Both have one: the usual places have their order.
        let f = two_esps("/efi", own());
        let v = made(&f, &[]);
        let want = [["/boot/efi", "vda1"], ["/efi", "vdb1"]];
        assert_eq!(mounts(&v), want);
        assert_eq!(entry_on(&v), "vda1");
        let path = "/boot/esps/1/contents/files";
        assert_eq!(from(&v, path), "file");
        // A fallback alone is no loader of the system's own.
        let mut f = two_esps("/efi", own());
        f.esps[1].files.retain(|f| f.path.starts_with("EFI/BOOT/"));
        let v = made(&f, &[]);
        assert_eq!(mounts(&v), want);
        assert_eq!(entry_on(&v), "vdb1");
        // Both must be right, and the first is told of.
        let wrong = || PartKind::Gpt("Linux filesystem".into());
        here(&mut f.fdisk)[1].parts[0].kind = wrong();
        refused(&f, &[], "esp", "/efi has a partition of another type");
        vda(&mut f).parts[0].kind = wrong();
        refused(&f, &[], "esp", "/boot/efi has a partition of another type");
    }

    // The entry for the firmware.

    fn labelled(dir: &str, file: &str, label: &str) -> Facts {
        let mut f = ubuefi();
        let rows = vec![
            ("other.efi".into(), "Other".into()),
            (file.into(), label.into()),
        ];
        f.esps[0].csv = [(dir.to_string(), Found::Here(rows))].into();
        f
    }

    #[test]
    fn a_label_that_cannot_be_used_gives_way_to_the_directory() {
        // autorewritten
        let long = "x".repeat(65);
        for label in ["", " ", "a\nb", &long] {
            let v = made(&labelled("ubuntu", "SHIMX64.EFI", label), &[]);
            assert_eq!(at(&v, LABEL).as_str(), Some("ubuntu"));
            let source = "the files of the EFI system partition";
            let want = ["/boot/efi/entries/0", "derived", source];
            assert!(sources(&v).contains(&want));
        }
        // 64 letters, of two bytes each.
        let long = "\u{e9}".repeat(64);
        for (label, want) in [(" My Linux ", "My Linux"), (&long, &long)] {
            let v = made(&labelled("UBUNTU", "SHIMX64.EFI", label), &[]);
            assert_eq!(at(&v, LABEL).as_str(), Some(want));
        }
    }

    #[test]
    fn without_shim_the_entry_is_for_grub() {
        let mut f = labelled("ubuntu", "grubx64.efi", "GRUB's");
        f.esps[0].files.pop();
        let v = made(&f, &[]);
        assert_eq!(at(&v, FILE).as_str(), Some("\\EFI\\ubuntu\\grubx64.efi"));
        assert_eq!(at(&v, LABEL).as_str(), Some("GRUB's"));
        assert_eq!(v.bool_at(&["boot", "loader", "via_shim"]), Some(false));
    }

    /// With another system's shim in `EFI/debian`.
    fn two_loaders(fallback: &str) -> Facts {
        let mut f = ubuefi();
        let files = &mut f.esps[0].files;
        files.push(loader("EFI/debian/shimx64.efi", 5, &"d".repeat(64)));
        files[0] = loader("EFI/BOOT/BOOTX64.EFI", 5, fallback);
        f
    }

    #[test]
    fn two_loaders_need_an_answer() {
        // autorewritten
        let mut f = two_loaders(&"d".repeat(64));
        let s = stopped(&f, &[]);
        assert_eq!(s.why.code, "needs_answer");
        assert_eq!(s.needs[0].name, "boot.entry");
        let why = "which directory in EFI/ is this system's (ubuntu, debian)";
        assert_eq!(s.needs[0].why, why);
        assert_eq!(s.needs[0].offer.as_deref(), Some("ubuntu"));
        let v = made(&f, &["boot.entry=ubuntu"]);
        assert_eq!(open(&v), ["efi_entry", "ext_features"]);
        assert_eq!(change(&v, "efi_entry"), ["boot.entry=debian"]);
        // The fallback is the other system's: `load` sees that by this.
        let first = at(&v, "/boot/esps/0/contents/files/0/same_as");
        assert_eq!(first.as_str(), Some("EFI/debian/shimx64.efi"));
        // One that can't go into an entry is no answer.
        let mut odd = f.clone();
        odd.esps[0].files.push(plain("EFI/a\"b/shimx64.efi"));
        let v = made(&odd, &["boot.entry=ubuntu"]);
        assert_eq!(change(&v, "efi_entry"), ["boot.entry=debian"]);
        // The offer is the system's own, wherever it stands.
        odd.esps[0].files.reverse();
        let s = stopped(&odd, &[]);
        assert_eq!(s.needs[0].offer.as_deref(), Some("ubuntu"));
        // FAT doesn't tell the cases apart; the entry has the ESP's.
        for given in ["boot.entry=debian", "boot.entry=DEBIAN"] {
            let v = made(&f, &[given]);
            assert_eq!(at(&v, FILE).as_str(), Some("\\EFI\\debian\\shimx64.efi"));
        }
        refused(&f, &["boot.entry=fedora"], "usage", "no such directory");
        // Both answers that are missing are asked for at once.
        f.names.kept.retain(|n, _| !n.contains("initramfs"));
        let names = stopped(&f, &[]).needs.into_iter().map(|n| n.name);
        let names: Vec<String> = names.collect();
        assert_eq!(names, ["boot.generator", "boot.entry"]);
        // With BIOS there is no entry that it could set.
        let set = &["boot.entry=debian"];
        refused(&deb(), set, "usage", "nothing it could set");
    }

    /// What Windows or the fallback has in its directory is no system's own.
    #[test]
    fn the_directories_of_others_are_no_choice() {
        // autorewritten
        let mut f = ubuefi();
        for path in [
            "EFI/boot/grubx64.efi",
            "EFI/microsoft/shimx64.efi",
            "EFI/UBUNTU/GRUBX64.EFI",
            "EFI/debian/mmx64.efi",
            "EFI/debian/old/shimx64.efi",
        ] {
            f.esps[0].files.push(plain(path));
        }
        let v = made(&f, &[]);
        assert_eq!(at(&v, FILE).as_str(), Some("\\EFI\\ubuntu\\shimx64.efi"));
        assert!(change(&v, "efi_entry").is_empty());
    }

    #[test]
    fn a_fallback_that_could_be_another_systems_is_told() {
        // autorewritten
        let owner = "efi_fallback_owner";
        // A copy of neither.
        let v = made(&two_loaders(&"e".repeat(64)), &["boot.entry=ubuntu"]);
        assert_eq!(open(&v), ["efi_entry", owner, "ext_features"]);
        let what = "EFI/BOOT/BOOTX64.EFI is taken for the one of EFI/ubuntu";
        assert_eq!(told(&v, owner, "what"), what);
        assert_eq!(change(&v, owner), ["boot.entry=debian"]);
        // Another file beside it with the same bytes doesn't say whose it is.
        let mut f = two_loaders(&"e".repeat(64));
        let twin = loader("EFI/Boot/fbx64.efi", 5, &"e".repeat(64));
        f.esps[0].files[1] = twin;
        assert!(open(&made(&f, &["boot.entry=ubuntu"])).contains(&owner));
        // One that couldn't be read is no better, with Windows beside it.
        let mut f = ubuefi();
        f.esps[0].files[0] = plain("EFI/BOOT/BOOTX64.EFI");
        let v = made(&f, &[]);
        assert_eq!(open(&v), ["efi_entry", "ext_features", "not_known"]);
        let windows = plain("EFI/Microsoft/Boot/bootmgfw.efi");
        f.esps[0].files.push(windows);
        let want = ["efi_entry", owner, "ext_features", "not_known"];
        assert_eq!(open(&made(&f, &[])), want);
    }

    #[test]
    fn a_fallback_alone_gets_no_entry() {
        // autorewritten
        let mut f = ubuefi();
        f.esps[0].files.retain(|f| f.path.starts_with("EFI/BOOT/"));
        let v = made(&f, &[]);
        assert_eq!(open(&v), ["efi_fallback", "ext_features"]);
        let want = ["/boot/efi", "/boot/loader/via_shim"];
        assert_eq!(paths(&v, "efi_fallback"), want);
        assert!(at(&v, "/boot/efi").is_null());
        assert_eq!(v.bool_at(&["boot", "loader", "via_shim"]), Some(false));
        // systemd-boot, and none at all.
        f.esps[0].files = vec![plain("EFI/systemd/systemd-bootx64.efi")];
        refused(&f, &[], "loader", "systemd-boot");
        f.esps[0].files = vec![plain("EFI/x/y.efi")];
        refused(&f, &[], "loader", "no loader was found");
    }

    #[test]
    fn a_directory_that_could_not_go_into_an_entry() {
        let mut f = ubuefi();
        let files = &mut f.esps[0].files;
        files.retain(|f| !f.path.contains("ubuntu"));
        files.push(plain("EFI/a\"b/shimx64.efi"));
        refused(&f, &[], "not_understood", "a directory in EFI/");
    }

    #[test]
    fn shim_that_is_missing_is_told() {
        // autorewritten
        let lost = |f: &Facts| all_open(&made(f, &[])).contains(&"efi_shim");
        let mut f = ubuefi();
        f.esps[0].files.retain(|f| !f.path.ends_with("shimx64.efi"));
        let v = made(&f, &[]);
        let what = told(&v, "efi_shim", "what");
        assert!(what.starts_with("EFI/ubuntu/shimx64.efi isn't in the backup"));
        assert_eq!(paths(&v, "efi_shim"), ["/boot/loader/via_shim", FILE]);
        // Either of the two alone tells of it.
        let mut csv = labelled("UBUNTU", "SHIMX64.EFI", "Ubuntu");
        csv.esps[0].files = f.esps[0].files.clone();
        csv.esps[0].files.retain(|f| !f.path.ends_with("mmx64.efi"));
        assert!(lost(&csv));
        f.esps[0].csv.clear();
        assert!(lost(&f));
        // Nothing says that it ever was there.
        f.esps[0].files.retain(|f| !f.path.ends_with("mmx64.efi"));
        assert!(!lost(&f));
    }

    /// A `ubuefi` whose `EFI/ubuntu` lacks the files NAMES.
    fn lacking(names: &[&str]) -> Facts {
        let mut f = ubuefi();
        let gone: Vec<String> = names.iter().map(|n| format!("EFI/ubuntu/{n}")).collect();
        f.esps[0].files.retain(|f| !gone.contains(&f.path));
        f
    }

    fn lacks_grub(f: &Facts, set: &[&str]) -> bool {
        all_open(&made(f, set)).contains(&"efi_grub")
    }

    /// shim starts the GRUB beside it, and nothing else does.
    #[test]
    fn grub_that_is_missing_beside_shim_is_told() {
        // autorewritten
        let both = ["grubx64.efi", "grub.cfg"];
        for (names, what) in [
            (&both[..1], "EFI/ubuntu/grubx64.efi isn't in the backup"),
            (&both[1..], "EFI/ubuntu/grub.cfg isn't in the backup"),
            (
                &both,
                "EFI/ubuntu/grubx64.efi and EFI/ubuntu/grub.cfg aren't in the backup",
            ),
        ] {
            let mut f = lacking(names);
            // Its own directory is no second one.
            keep(&mut f, "boot/efi/EFI/ubuntu");
            let v = made(&f, &[]);
            assert_eq!(told(&v, "efi_grub", "what"), what);
            let risk = told(&v, "efi_grub", "risk");
            assert!(risk.contains("install GRUB again"), "{risk}");
            assert!(risk.ends_with("before the first start"), "{risk}");
            // grub2-install isn't run there with UEFI.
            red_hat(&mut f);
            let v = made(&f, &[]);
            let risk = told(&v, "efi_grub", "risk");
            assert!(risk.contains("the restore doesn't put"), "{risk}");
        }
        // What only some firmware or a menu of its own wants.
        for name in ["mmx64.efi", "BOOTX64.CSV"] {
            assert!(!lacks_grub(&lacking(&[name]), &[]), "{name}");
        }
        // GRUB alone has all in itself.
        let mut f = lacking(&["shimx64.efi", "grub.cfg", "mmx64.efi"]);
        f.esps[0].csv.clear();
        assert!(!lacks_grub(&f, &[]));
    }

    /// KDE neon has its own directory, and Ubuntu's for its GRUB.
    #[test]
    fn ubuntus_grub_cfg_is_missed_where_ubuntus_grub_reads_it() {
        // autorewritten
        let copy = "EFI/ubuntu/grub.cfg";
        let what = "EFI/ubuntu/grub.cfg isn't in the backup";
        let is = |f: &mut Facts, key: &str, value: &str| {
            here(&mut f.os_release).insert(key.into(), value.into());
        };
        let mut f = ubuefi();
        for file in &mut f.esps[0].files {
            file.path = file.path.replace("EFI/ubuntu", "EFI/neon");
        }
        f.esps[0].csv = [("neon".into(), f.esps[0].csv["ubuntu"].clone())].into();
        assert!(!lacks_grub(&f, &[]));
        let mut neon = f.clone();
        is(&mut neon, "ID", "neon");
        let v = made(&neon, &[]);
        assert_eq!(told(&v, "efi_grub", "what"), what);
        let end = "If EFI/ubuntu/grub.cfg isn't there then, copy EFI/neon/grub.cfg to it";
        assert!(told(&v, "efi_grub", "risk").ends_with(end));
        // Of another one by the directory that is left.
        keep(&mut f, "boot/efi/EFI/ubuntu");
        assert_eq!(told(&made(&f, &[]), "efi_grub", "what"), what);
        // Where only GRUB is gone, nothing is to be copied.
        let mut there = f.clone();
        there.esps[0].files.push(plain(copy));
        assert!(!lacks_grub(&there, &[]));
        there.esps[0]
            .files
            .retain(|f| f.path != "EFI/neon/grubx64.efi");
        let v = made(&there, &[]);
        assert!(told(&v, "efi_grub", "risk").ends_with("before the first start"));

        // Debian's GRUB doesn't look there: another system left it.
        let mut debian = f.clone();
        here(&mut debian.os_release).remove("UBUNTU_CODENAME");
        is(&mut debian, "ID", "debian");
        is(&mut debian, "VERSION_ID", "13");
        for (key, value, made_from_it) in [
            ("ID_LIKE", "debian", false),
            ("ID_LIKE", "xubuntu", false),
            ("ID_LIKE", "debian ubuntu", true),
            ("UBUNTU_CODENAME", "noble", true),
            ("UBUNTU_CODENAME", "", true),
        ] {
            let mut of_it = debian.clone();
            is(&mut of_it, key, value);
            assert_eq!(lacks_grub(&of_it, &[]), made_from_it, "{key}={value}");
        }
        // One that only the user has named is made from Ubuntu all the same.
        f.os_release = Found::Absent;
        assert!(lacks_grub(&f, &["os=zorin:18"]));
        assert!(!lacks_grub(&f, &["os=debian:13"]));
    }

    // Neither BIOS nor UEFI.

    #[test]
    fn a_firmware_that_is_neither_is_not_understood() {
        // autorewritten
        let mut f = deb();
        here(&mut f.config).boot_type = Some("MIXED".into());
        refused(&f, &[], "not_understood", "MIXED");
        // That it isn't there is said as what it means.
        let want = "the backup doesn't say whether the machine started with BIOS or UEFI: \
                    mondorestore.cfg";
        here(&mut f.config).boot_type = None;
        let no_type = format!("{want} has no boot-type.  ");
        refused(&f, &[], "not_understood", &no_type);
        f.config = Found::Absent;
        let no_file = format!("{want} isn't in it.  ");
        refused(&f, &[], "not_understood", &no_file);
        f.config = Found::Bad(Bad::NotUnderstood(Odd {
            what: "mondorestore.cfg".into(),
            line: 4,
            text: "?".into(),
        }));
        refused(&f, &[], "not_understood", "line 4");
    }
}
