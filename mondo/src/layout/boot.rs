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
    use super::super::facts::EspFile;
    use super::super::fdisk::{PartKind, TableKind};
    use super::super::testing::*;
    use super::super::{Found, NotUnderstood as Odd};
    use super::*;

    #[test]
    fn kernels_need_their_modules_and_are_sorted_by_number() {
        let f = rlvm();
        let want = [
            "6.12.0-55.12.1.el10_0.x86_64",
            "6.12.0-211.73.1.el10_2.x86_64",
            "6.12.0-264.25.1.el10_3.x86_64",
        ];
        assert_eq!(kernels(&f), want);
        let mut f = deb();
        f.names.kept.remove("usr/lib/modules/6.1.0-57-amd64");
        assert_eq!(kernels(&f), ["6.1.0-58-amd64"]);
        // The place before /usr was merged.
        keep(&mut f, "lib/modules/6.1.0-57-amd64");
        assert_eq!(kernels(&f).len(), 2);
    }

    #[test]
    fn the_running_kernel_is_the_command_lines() {
        let v = made(&rlvm(), &[]);
        let all = v.arr_at(&["boot", "kernels", "installed"]);
        let running: Vec<_> = all
            .iter()
            .filter(|k| k.get_bool("running") == Some(true))
            .collect();
        assert_eq!(running.len(), 1);
        let want = Some("6.12.0-264.25.1.el10_3.x86_64");
        assert_eq!(running[0].get_str("version"), want);
        assert_eq!(v.str_at(&["os", "kernel_release"]), want);
        let mut f = deb();
        f.cmdline = Found::Absent;
        let v = made(&f, &[]);
        assert_eq!(open(&v), ["ext_features", "running_kernel"]);
        let is = at(&v, "/boot/kernels/installed/1/running");
        assert_eq!(is.as_bool(), Some(true));
        assert_eq!(v.str_at(&["os", "kernel_release"]), Some("6.1.0-58-amd64"));
        // Each could have been the one.
        for i in 0..2 {
            let path = format!("/boot/kernels/installed/{i}/running");
            assert_eq!(from(&v, &path), "derived", "{path}");
        }
        let text = "6.1.0-58-amd64, the newest kernel, is taken for the one that was running; it \
                    may have been 6.1.0-57-amd64";
        assert_eq!(told(&v, "running_kernel", "what"), text);
        f.names.kept.remove("boot/vmlinuz-6.1.0-57-amd64");
        let v = made(&f, &[]);
        assert!(told(&v, "running_kernel", "what").ends_with("the one that was running"));
    }

    /// Red Hat's rescue entry, and a damaged name.
    #[test]
    fn a_running_kernel_without_a_version_is_a_guess() {
        for image in ["0-rescue-0123456789abcdef", "&.1.0-58-amd64"] {
            let mut f = deb();
            f.cmdline = Found::Here(cmdline(&format!("BOOT_IMAGE=/vmlinuz-{image} ro quiet")));
            let v = made(&f, &[]);
            assert_eq!(open(&v), ["ext_features", "running_kernel"], "{image}");
            let want = format!(
                "Mondo's log has vmlinuz-{image} for it, which isn't the version of a kernel"
            );
            assert_eq!(told(&v, "running_kernel", "why"), want);
            let is = at(&v, "/boot/kernels/installed/1/running");
            assert_eq!(is.as_bool(), Some(true));
        }
    }

    /// kali-old-kernel: the restored system started another one.
    #[test]
    fn a_newer_kernel_than_the_one_that_ran_is_told_of() {
        let note = |ran: &str| {
            let mut f = deb();
            f.cmdline = Found::Here(cmdline(&format!("BOOT_IMAGE=/vmlinuz-{ran} ro quiet")));
            let v = made(&f, &[]);
            let all = v.arr_at(&["mondo", "notes"]).iter();
            let mut all = all.filter(|n| n.get_str("code") == Some("newer_kernel"));
            all.next().map(|n| n.get_str("text").unwrap().to_string())
        };
        let text = note("6.1.0-57-amd64").unwrap();
        assert!(
            text.starts_with("6.1.0-57-amd64 was running, but 6.1.0-58-amd64 is newer"),
            "{text}"
        );
        assert_eq!(note("6.1.0-58-amd64"), None);
        // One that isn't in the backup is an open point.
        assert_eq!(note("6.1.0-56-amd64"), None);
    }

    #[test]
    fn the_real_esp_and_its_entry() {
        let v = made(&ubuefi(), &[]);
        let files = v.arr_at(&["boot", "esps", "0", "contents", "files"]);
        assert_eq!(files[0].get_str("same_as"), Some("EFI/ubuntu/shimx64.efi"));
        assert_eq!(files[7].get_str("same_as"), Some("EFI/BOOT/BOOTX64.EFI"));
        assert_eq!(files[5].get_u64("size"), Some(2_660_232));
        let e = at(&v, "/boot/efi/entries/0");
        assert_eq!(e.get_str("description"), Some("Ubuntu"));
        assert_eq!(e.get_str("file"), Some("\\EFI\\ubuntu\\shimx64.efi"));
        assert_eq!(e.u64_at(&["partition", "sectors"]), Some(1_562_624));
        assert_eq!(v.bool_at(&["boot", "loader", "via_shim"]), Some(true));
        assert_eq!(
            v.str_at(&["boot", "grub", "grub_cfg", "lang"]),
            Some("en_US")
        );
    }

    /// Another manager's database is a tool's, and no reason to name that one.
    #[test]
    fn whose_packages_goes_by_the_family_and_its_own_database() {
        let db = |f: &Facts, set: &[&str]| {
            let v = made(f, set);
            let named = v.arr_at(&["mondo", "values"]).iter();
            let named = named.filter(|e| e.get_str("path") == Some("/boot/package_db"));
            let db = v.at(&["boot", "package_db"]).map(|d| d.as_str().unwrap());
            assert_eq!(named.count(), usize::from(db.is_some()));
            db.map(str::to_string)
        };
        for (f, own, name, other) in [
            (deb(), &[DPKG_DB][..], "dpkg", &RPM_DB[..]),
            (rlvm(), &RPM_DB[..], "rpm", &[DPKG_DB][..]),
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
                let id = if name == "dpkg" {
                    "os=debian:12"
                } else {
                    "os=rocky:10"
                };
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

    #[test]
    fn a_label_that_cannot_be_used_gives_way_to_the_directory() {
        let long = "x".repeat(65);
        for label in ["", " ", "a\nb", &long] {
            let mut f = ubuefi();
            f.esps[0].csv = [(
                "ubuntu".to_string(),
                Found::Here(vec![("SHIMX64.EFI".into(), label.into())]),
            )]
            .into();
            let v = made(&f, &[]);
            let e = at(&v, "/boot/efi/entries/0/description");
            assert_eq!(e.as_str(), Some("ubuntu"));
        }
        // Without shim it is GRUB itself.
        let mut f = ubuefi();
        f.esps[0].files.pop();
        let v = made(&f, &[]);
        let e = at(&v, "/boot/efi/entries/0/file");
        assert_eq!(e.as_str(), Some("\\EFI\\ubuntu\\grubx64.efi"));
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
        let f = two_loaders(&"d".repeat(64));
        let s = stopped(&f, &[]);
        assert_eq!(s.why.code, "needs_answer");
        assert_eq!(s.needs[0].name, "boot.entry");
        assert_eq!(s.needs[0].offer.as_deref(), Some("ubuntu"));
        let v = made(&f, &["boot.entry=ubuntu"]);
        assert_eq!(open(&v), ["efi_entry", "ext_features"]);
        // The fallback is the other system's: `load` sees that by this.
        let first = at(&v, "/boot/esps/0/contents/files/0/same_as");
        assert_eq!(first.as_str(), Some("EFI/debian/shimx64.efi"));
        let v = made(&f, &["boot.entry=debian"]);
        let e = at(&v, "/boot/efi/entries/0/file");
        assert_eq!(e.as_str(), Some("\\EFI\\debian\\shimx64.efi"));
        refused(&f, &["boot.entry=fedora"], "usage", "no such directory");

        // A fallback that is a copy of neither.
        let v = made(&two_loaders(&"e".repeat(64)), &["boot.entry=ubuntu"]);
        assert_eq!(
            open(&v),
            ["efi_entry", "efi_fallback_owner", "ext_features"]
        );
        // One that couldn't be read is no better, with Windows beside it.
        let mut f = ubuefi();
        f.esps[0].files[0] = plain("EFI/BOOT/BOOTX64.EFI");
        let v = made(&f, &[]);
        assert_eq!(open(&v), ["efi_entry", "ext_features", "not_known"]);
        f.esps[0]
            .files
            .push(plain("EFI/Microsoft/Boot/bootmgfw.efi"));
        assert_eq!(
            open(&made(&f, &[])),
            [
                "efi_entry",
                "efi_fallback_owner",
                "ext_features",
                "not_known"
            ]
        );
    }

    #[test]
    fn a_fallback_alone_gets_no_entry() {
        let mut f = ubuefi();
        f.esps[0].files.retain(|f| f.path.starts_with("EFI/BOOT/"));
        let v = made(&f, &[]);
        assert_eq!(open(&v), ["efi_fallback", "ext_features"]);
        assert!(at(&v, "/boot/efi").is_null());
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
        files.push(EspFile {
            path: "EFI/a\"b/shimx64.efi".into(),
            size: None,
            sha256: None,
        });
        refused(&f, &[], "not_understood", "a directory in EFI/");
    }

    #[test]
    fn the_esp_is_fat_on_a_partition_of_its_type() {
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
        let mut f = ubuefi();
        *vda(&mut f) = disk(
            "/dev/vda",
            17_179_869_184,
            TableKind::Dos,
            "11223344",
            &["1 2048 1562624 ef", "2 1564672 31987712 83"],
        );
        for g in f.grub_cfg.values_mut() {
            if let Found::Here(g) = g {
                g.modules.clear();
            }
        }
        let v = made(&f, &[]);
        let table = at(&v, "/boot/efi/entries/0/partition/table");
        assert_eq!(table.as_str(), Some("dos"));
        assert_eq!(open(&v), ["efi_entry", "ext_features"]);
    }

    #[test]
    fn only_grub_2_is_a_loader() {
        let name = |f: &mut Facts, n: Option<&str>| {
            if let Found::Here(c) = &mut f.config {
                c.loader_name = n.map(Into::into);
            }
        };
        let mut f = deb();
        name(&mut f, Some("LILO"));
        refused(&f, &[], "loader", "the loader is LILO");
        name(&mut f, None);
        refused(&f, &[], "loader", "names none");
        // GRUB 1 has a menu.lst.
        let mut f = deb();
        f.names.kept.remove("boot/grub/grub.cfg");
        keep(&mut f, "boot/grub/menu.lst");
        refused(&f, &[], "loader", "no /boot/grub/grub.cfg");
        // UEFI goes by the files: Mondo writes GRUB whatever it is.
        let mut f = ubuefi();
        name(&mut f, Some("ELILO"));
        assert_eq!(open(&made(&f, &[])), ["efi_entry", "ext_features"]);
    }

    #[test]
    fn what_makes_the_initramfs() {
        let mut f = deb();
        f.names.kept.remove(DPKG[1]);
        keep(&mut f, "usr/bin/dracut");
        let v = made(&f, &[]);
        assert_eq!(open(&v), ["ext_features", "generator"]);
        let got = |v: &Value| {
            v.str_at(&["boot", "initramfs", "generator"])
                .unwrap()
                .to_string()
        };
        assert_eq!(got(&v), "dracut");
        let v = made(&f, &["boot.generator=initramfs-tools"]);
        assert_eq!(
            (got(&v).as_str(), open(&v)),
            ("initramfs-tools", vec!["ext_features"])
        );
        // Against what alone is there: `load` would find nothing to run.
        refused(
            &deb(),
            &["boot.generator=dracut"],
            "usage",
            "isn't installed",
        );

        let mut f = deb();
        f.names
            .kept
            .retain(|n, _| !n.contains("mkinitramfs") && !n.contains("initramfs-tools"));
        let s = stopped(&f, &[]);
        assert_eq!(
            (s.why.code, s.needs[0].name.as_str()),
            ("needs_answer", "boot.generator")
        );
        assert_eq!(
            open(&made(&f, &["boot.generator=dracut"])),
            ["ext_features"]
        );
        keep(&mut f, "usr/bin/dracut");
        assert_eq!(open(&made(&f, &[])), ["ext_features", "generator"]);

        // Ubuntu 26.04 has initramfs-tools-core beside dracut, and any system can
        // have dracut-core: the package that uses it decides.
        let mut f = deb();
        f.names.kept.remove(DPKG[1]);
        keep(&mut f, &format!("usr/bin/dracut {}", DPKG[0]));
        let v = made(&f, &[]);
        assert_eq!(
            (got(&v).as_str(), open(&v)),
            ("dracut", vec!["ext_features"])
        );
        // Its tool is lost.
        f.names.kept.remove("usr/bin/dracut");
        let v = made(&f, &[]);
        assert_eq!(got(&v), "dracut");
        assert_eq!(open(&v), ["ext_features", "generator"]);
        let mut f = deb();
        keep(&mut f, &format!("usr/bin/dracut {}", DPKG[1]));
        let v = made(&f, &[]);
        let want = ("initramfs-tools", vec!["ext_features"]);
        assert_eq!((got(&v).as_str(), open(&v)), want);
        keep(&mut f, DPKG[0]);
        assert_eq!(open(&made(&f, &[])), ["ext_features", "generator"]);
        // All of dracut is lost: the core of initramfs-tools proves nothing.
        let mut f = deb();
        f.names.kept.remove(DPKG[1]);
        let v = made(&f, &[]);
        assert_eq!(got(&v), "initramfs-tools");
        assert_eq!(open(&v), ["ext_features", "generator"]);

        // Red Hat's `load` runs dracut alone, whatever else is there.
        let tools = &["boot.generator=initramfs-tools"];
        refused(&rlvm(), tools, "usage", "isn't installed");
        let mut f = rlvm();
        keep(&mut f, "usr/sbin/mkinitramfs");
        assert_eq!(open(&made(&f, &[])), ["xfs_features"]);
        f.names.kept.retain(|n, _| !n.contains("dracut"));
        let s = stopped(&f, &[]);
        let needs = (s.needs[0].name.as_str(), s.needs[0].offer.as_deref());
        assert_eq!(needs, ("boot.generator", Some("dracut")));
        refused(&f, tools, "usage", "isn't installed");
        made(&f, &["boot.generator=dracut"]);
    }

    /// WHAT of the open point CODE, and its paths.
    fn said(v: &Value, code: &str) -> (String, Vec<String>) {
        let mut all = v.arr_at(&["mondo", "open"]).iter();
        let o = all.find(|o| o.get_str("code") == Some(code)).unwrap();
        let paths = o.arr_at(&["paths"]).iter().filter_map(Value::as_str);
        (
            o.get_str("what").unwrap().into(),
            paths.map(Into::into).collect(),
        )
    }

    #[test]
    fn a_kernel_that_is_not_whole_is_told() {
        // The one that was running, which the log names.
        let mut f = deb();
        f.names.kept.remove("boot/vmlinuz-6.1.0-58-amd64");
        let v = made(&f, &[]);
        let (what, paths) = said(&v, "kernel_missing");
        assert_eq!(
            what,
            "kernels that aren't whole in the backup: 6.1.0-58-amd64, which was running, has no \
             /boot/vmlinuz-6.1.0-58-amd64.  The layout goes by 6.1.0-57-amd64"
        );
        assert_eq!(paths, ["/boot/kernels/installed", "/os/kernel_release"]);
        // One that only GRUB's menu still has.
        let mut f = ubuefi();
        let menu = here(f.grub_cfg.get_mut("/boot/grub/grub.cfg").unwrap());
        menu.kernels.insert("6.8.0-1-generic".into());
        let (what, paths) = said(&made(&f, &[]), "kernel_missing");
        assert_eq!(
            what,
            "kernels that aren't whole in the backup: 6.8.0-1-generic has no \
             /boot/vmlinuz-6.8.0-1-generic and no /usr/lib/modules/6.8.0-1-generic"
        );
        assert_eq!(paths, ["/boot/kernels/installed"]);
        // Modules that a removed one left behind, and a copy of one, are none.
        let mut f = deb();
        keep(
            &mut f,
            "usr/lib/modules/6.1.0-9-amd64 boot/vmlinuz-6.1.0-58-amd64.old",
        );
        assert_eq!(open(&made(&f, &[])), ["ext_features"]);
    }

    /// On Ubuntu `config-` and `System.map-` stay behind with a removed
    /// kernel: they are of another package than the image.
    #[test]
    fn what_a_removed_kernel_leaves_is_no_kernel() {
        let left = "boot/config-6.8.0-1-generic boot/System.map-6.8.0-1-generic";
        let cfg = "/boot/grub/grub.cfg";
        let of = |f: &Facts| open(&made(f, &[])).contains(&"kernel_missing");
        let mut f = ubuefi();
        keep(&mut f, left);
        here(f.grub_cfg.get_mut(cfg).unwrap()).kernels = ["6.8.0-139-generic", "6.8.0-149-generic"]
            .map(Into::into)
            .into();
        assert!(!of(&f));
        // An image without its modules is one that the new menu will have.
        let mut one = f.clone();
        keep(&mut one, "boot/vmlinuz-6.8.0-1-generic");
        assert!(of(&one));
        // Without the menu nobody can say.
        let mut one = f.clone();
        one.grub_cfg.insert(cfg.into(), bad("set 3 is damaged"));
        assert!(of(&one));
        here(f.grub_cfg.get_mut(cfg).unwrap()).kernels.clear();
        assert!(of(&f));
    }

    /// shim starts the GRUB beside it, and nothing else does.
    #[test]
    fn grub_that_is_missing_beside_shim_is_told() {
        let without = |names: &[&str]| {
            let mut f = ubuefi();
            f.esps[0]
                .files
                .retain(|f| !names.iter().any(|n| f.path == format!("EFI/ubuntu/{n}")));
            f
        };
        let both = ["grubx64.efi", "grub.cfg"];
        for (names, what) in [
            (&both[..1], "EFI/ubuntu/grubx64.efi isn't in the backup"),
            (&both[1..], "EFI/ubuntu/grub.cfg isn't in the backup"),
            (
                &both,
                "EFI/ubuntu/grubx64.efi and EFI/ubuntu/grub.cfg aren't in the backup",
            ),
        ] {
            let mut f = without(names);
            let v = made(&f, &[]);
            assert_eq!(said(&v, "efi_grub").0, what);
            assert!(risk(&v, "efi_grub").contains("install GRUB again"));
            // grub2-install isn't run there with UEFI.
            red_hat(&mut f);
            let risk = risk(&made(&f, &[]), "efi_grub");
            assert!(risk.contains("the restore doesn't put"), "{risk}");
        }
        // What only some firmware or a menu of its own wants.
        for name in ["mmx64.efi", "BOOTX64.CSV"] {
            assert!(!open(&made(&without(&[name]), &[])).contains(&"efi_grub"));
        }
        // KDE neon has its own directory, and Ubuntu's for its GRUB.
        let mut f = ubuefi();
        for file in &mut f.esps[0].files {
            file.path = file.path.replace("EFI/ubuntu", "EFI/neon");
        }
        f.esps[0].csv = [("neon".into(), f.esps[0].csv["ubuntu"].clone())].into();
        assert!(!open(&made(&f, &[])).contains(&"efi_grub"));
        let what = "EFI/ubuntu/grub.cfg isn't in the backup";
        let mut neon = f.clone();
        here(&mut neon.os_release).insert("ID".into(), "neon".into());
        let v = made(&neon, &[]);
        assert_eq!(said(&v, "efi_grub").0, what);
        let end = "If EFI/ubuntu/grub.cfg isn't there then, copy EFI/neon/grub.cfg to it";
        assert!(risk(&v, "efi_grub").ends_with(end));
        // Of another one by the directory that is left.
        f.names.kept.insert("boot/efi/EFI/ubuntu".into(), Some(1));
        assert_eq!(said(&made(&f, &[]), "efi_grub").0, what);
        // Debian's GRUB doesn't look there: another system left it.
        let mut debian = f.clone();
        let os = here(&mut debian.os_release);
        os.remove("ID_LIKE");
        os.remove("UBUNTU_CODENAME");
        os.insert("ID".into(), "debian".into());
        os.insert("VERSION_ID".into(), "13".into());
        assert!(!all_open(&made(&debian, &[])).contains(&"efi_grub"));
        for (key, value) in [("ID_LIKE", "debian ubuntu"), ("UBUNTU_CODENAME", "noble")] {
            let mut of_it = debian.clone();
            here(&mut of_it.os_release).insert(key.into(), value.into());
            assert_eq!(said(&made(&of_it, &[]), "efi_grub").0, what, "{key}");
        }
        // One that only the user has named is made from Ubuntu all the same.
        let mut nameless = f.clone();
        nameless.os_release = Found::Absent;
        for (set, there) in [("os=zorin:18", true), ("os=debian:13", false)] {
            let v = made(&nameless, &[set]);
            assert_eq!(all_open(&v).contains(&"efi_grub"), there, "{set}");
        }
        f.esps[0].files.push(EspFile {
            path: "EFI/ubuntu/grub.cfg".into(),
            size: None,
            sha256: None,
        });
        assert!(!open(&made(&f, &[])).contains(&"efi_grub"));
        // GRUB alone has all in itself.
        let mut f = without(&["shimx64.efi", "grub.cfg", "mmx64.efi"]);
        f.esps[0].csv.clear();
        assert!(!open(&made(&f, &[])).contains(&"efi_grub"));
    }

    fn risk(v: &Value, code: &str) -> String {
        let mut all = v.arr_at(&["mondo", "open"]).iter();
        let o = all.find(|o| o.get_str("code") == Some(code)).unwrap();
        o.get_str("risk").unwrap().into()
    }

    /// Rocky's grub.cfg has no kernels: `blscfg` reads them from files.
    #[test]
    fn a_menu_without_its_entries_is_told() {
        let f = rlvm();
        let v = made(&f, &[]);
        assert!(!notes(&v).contains(&"no_entry"));
        let cfg = "/boot/grub2/grub.cfg";
        let mut none = f.clone();
        none.loader_entries.clear();
        let v = made(&none, &[]);
        assert_eq!(open(&v), ["no_entries", "xfs_features"]);
        let what = "/boot/loader/entries has no files in the backup";
        assert_eq!(said(&v, "no_entries").0, what);
        // By its setting, and where nothing tells.
        here(none.grub_cfg.get_mut(cfg).unwrap()).bls = false;
        assert_eq!(open(&made(&none, &[])), ["xfs_features"]);
        let mut set = none.clone();
        here(&mut set.default_grub).insert("GRUB_ENABLE_BLSCFG".into(), "true".into());
        assert_eq!(open(&made(&set, &[])), ["no_entries", "xfs_features"]);
        none.grub_cfg.insert(cfg.into(), bad("set 3 is damaged"));
        assert!(open(&made(&none, &[])).contains(&"no_entries"));
        // One of three.
        let mut one = f.clone();
        one.loader_entries
            .remove("6.12.0-55.12.1.el10_0.x86_64.conf");
        let v = made(&one, &[]);
        assert_eq!(open(&v), ["xfs_features"]);
        let mut all = v.arr_at(&["mondo", "notes"]).iter();
        let n = all.find(|n| n.get_str("code") == Some("no_entry")).unwrap();
        let want = "GRUB's menu won't have 6.12.0-55.12.1.el10_0.x86_64: no file in \
                    /boot/loader/entries is for it";
        assert_eq!(n.get_str("text"), Some(want));
        // Debian's menu is made anew from the images.
        let mut f = deb();
        f.grub_cfg
            .insert("/boot/grub/grub.cfg".into(), bad("set 3 is damaged"));
        assert!(!open(&made(&f, &[])).contains(&"no_entries"));
    }

    #[test]
    fn shim_that_is_missing_is_told() {
        let mut f = ubuefi();
        f.esps[0].files.retain(|f| !f.path.ends_with("shimx64.efi"));
        let v = made(&f, &[]);
        let (what, paths) = said(&v, "efi_shim");
        assert!(what.starts_with("EFI/ubuntu/shimx64.efi isn't in the backup"));
        assert_eq!(paths, ["/boot/loader/via_shim", "/boot/efi/entries/0/file"]);
        // Nothing says that it ever was there.
        f.esps[0].files.retain(|f| !f.path.ends_with("mmx64.efi"));
        f.esps[0].csv.clear();
        assert!(!open(&made(&f, &[])).contains(&"efi_shim"));
    }

    #[test]
    fn selinux_without_labels_is_an_open_point() {
        let mut f = rlvm();
        here(&mut f.config).xattrs = false;
        here(&mut f.config).star = false;
        let v = made(&f, &[]);
        assert_eq!(open(&v), ["no_labels", "xfs_features"]);
        let what = "the files come back without their SELinux labels";
        assert_eq!(said(&v, "no_labels").0, what);
        // In the rescue system / is another one.
        assert!(risk(&v, "no_labels").contains("`touch /mnt/bko-target/.autorelabel`"));
        f.selinux = shell(&[("SELINUX", "permissive")]);
        assert_eq!(open(&made(&f, &[])), ["xfs_features"]);
        // One that can't be used may say so too.
        f.selinux = bad("set 0 is damaged");
        assert_eq!(open(&made(&f, &[])), ["no_labels", "xfs_features"]);
        // Nor does one that is missing, or has another word, say that it is off.
        f.selinux = shell(&[("SELINUX", "enforcinc")]);
        assert_eq!(open(&made(&f, &[])), ["no_labels", "xfs_features"]);
        f.selinux = Found::Absent;
        assert_eq!(open(&made(&f, &[])), ["no_labels", "xfs_features"]);
    }

    /// The note of a backup made without `-z`.
    fn lost(f: &Facts) -> Option<String> {
        let v = made(f, &[]);
        let mut all = v.arr_at(&["mondo", "notes"]).iter();
        let n = all.find(|n| n.get_str("code") == Some("no_attributes"))?;
        n.get_str("text").map(Into::into)
    }

    /// Mondo has star keep the attributes in any case, but not those of big
    /// files.
    #[test]
    fn a_star_backup_without_attributes_lacks_those_of_big_files() {
        let mut f = rlvm();
        assert_eq!(lost(&f), None);
        here(&mut f.config).xattrs = false;
        let labels = |f: &Facts| said(&made(f, &[]), "no_labels").0;
        let want = "the 4 big files, which Mondo keeps by themselves, come back without their \
                    SELinux labels";
        assert_eq!(labels(&f), want);
        let want = "made without Mondo's `-z`, so not in the backup: file capabilities and other \
                    extended attributes of the 4 big files, which Mondo keeps by themselves";
        assert_eq!(lost(&f).as_deref(), Some(want));
        f.names.bigs = [("srv".into(), 1)].into();
        let want = "the one big file, which Mondo keeps by itself, comes back without its \
                    SELinux label";
        assert_eq!(labels(&f), want);
        // Without any all is there, but for what star left out.
        f.names.bigs.clear();
        assert_eq!(open(&made(&f, &[])), ["xfs_features"]);
        assert_eq!(lost(&f), None);
        here(&mut f.config).acls = false;
        let want = "made without Mondo's `-z`, so not in the backup: some files' ACLs";
        assert_eq!(lost(&f).as_deref(), Some(want));
    }

    /// Debian has no labels, but `ping` has a capability.
    #[test]
    fn lost_attributes_are_noted() {
        let mut f = deb();
        assert_eq!(lost(&f), None);
        here(&mut f.config).xattrs = false;
        let want = "made without Mondo's `-z`, so not in the backup: file capabilities and other \
                    extended attributes of the files";
        assert_eq!(lost(&f).as_deref(), Some(want));
        here(&mut f.config).acls = false;
        let want = "made without Mondo's `-z`, so not in the backup: ACLs, file capabilities and \
                    other extended attributes of the files";
        assert_eq!(lost(&f).as_deref(), Some(want));
        assert_eq!(open(&made(&f, &[])), ["ext_features"]);
    }

    #[test]
    fn the_notes_of_the_real_machines() {
        let all = |f: Facts| made(&f, &[]);
        let deb = all(deb());
        assert_eq!(
            notes(&deb),
            ["debconf_device", "disk_left_out", "left_out", "no_label"]
        );
        let ubuefi = all(ubuefi());
        assert_eq!(
            notes(&ubuefi),
            [
                "disk_left_out",
                "left_out",
                "multipath_conf",
                "no_label",
                "not_recorded"
            ]
        );
        let rlvm = all(rlvm());
        assert_eq!(
            notes(&rlvm),
            [
                "disk_left_out",
                "left_out",
                "lvm_devices",
                "no_label",
                "not_recorded",
                "pmbr_active"
            ]
        );
    }

    #[test]
    fn a_swap_files_offset_is_passed_on() {
        let mut f = ubuefi();
        let words = format!("root=UUID={UROOT} resume=UUID={UROOT} resume_offset=34816");
        f.cmdline = Found::Here(cmdline(&words));
        let v = made(&f, &[]);
        let offset = at(&v, "/boot/cmdline/storage/resume_offset");
        assert_eq!(offset.as_str(), Some("34816"));
        assert!(notes(&v).contains(&"resume_offset"));
    }

    #[test]
    fn a_firmware_that_is_neither_is_not_understood() {
        let mut f = deb();
        if let Found::Here(c) = &mut f.config {
            c.boot_type = Some("MIXED".into());
        }
        refused(&f, &[], "not_understood", "MIXED");
        // That it isn't there is said as what it means.
        let want = "the backup doesn't say whether the machine started with BIOS or UEFI: \
                    mondorestore.cfg ";
        here(&mut f.config).boot_type = None;
        refused(
            &f,
            &[],
            "not_understood",
            &format!("{want}has no boot-type.  "),
        );
        f.config = Found::Absent;
        refused(&f, &[], "not_understood", &format!("{want}isn't in it.  "));
        f.config = Found::Bad(super::super::Bad::NotUnderstood(Odd {
            what: "mondorestore.cfg".into(),
            line: 4,
            text: "?".into(),
        }));
        refused(&f, &[], "not_understood", "line 4");
    }
}
