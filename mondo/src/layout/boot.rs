//! Everything under `boot`, and `os`, `host` and `firmware`.

use super::disks::ESP;
use super::facts::{Esp, EspFile, Facts};
use super::make::{Words, Work, efi_dir};
use super::refs::Refs;
use super::refuse::{self, Family};
use super::{NotUnderstood, Whence};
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
    let facts = work.facts;
    let grub = grub(work)?;
    let generator = generator(work)?;
    let (esps, efi, via_shim) = if work.uefi {
        firmware_files(work)?
    } else {
        (Vec::new(), Value::Null, false)
    };
    let all = kernels(facts);
    let running = facts.cmdline.here().and_then(|c| {
        let image = c.iter().find(|(k, _)| k == "BOOT_IMAGE")?.1.as_deref()?;
        let version = image.rsplit_once("vmlinuz-")?.1;
        all.iter().find(|v| *v == version).cloned()
    });
    let kernel = running.clone().or_else(|| all.last().cloned());
    if running.is_none() {
        let text = "which kernel was running isn't known: the newest one is taken";
        work.marks.note("running_kernel", text);
    }
    let installed: Vec<Value> = all
        .iter()
        .map(|v| {
            let o = Obj::new().set("version", v.as_str());
            o.set("running", running.as_ref() == Some(v)).build()
        })
        .collect();
    work.marks.value(
        "/boot/kernels/installed".into(),
        Whence::File,
        "the names in /boot",
    );
    let mode = if work.uefi { "uefi" } else { "bios" };
    work.marks
        .value("/firmware/mode".into(), Whence::Record, "boot-type");

    let resume = facts.resume.here().and_then(|r| r.get("RESUME"));
    let offset = facts.cmdline.here().into_iter().flatten();
    let offset = offset.into_iter().find(|(k, _)| k == "resume_offset");
    let offset = offset.and_then(|(_, v)| v.clone());
    if let Some(o) = &offset {
        let text = format!(
            "resume_offset={}: hibernation into a swap file must be set up again",
            show(o.as_bytes())
        );
        work.marks.note("resume_offset", text);
    }
    let boot = Obj::new()
        .set(
            "loader",
            Obj::new()
                .set("name", "grub")
                .set("firmware", mode)
                .set("via_shim", via_shim),
        )
        .set("grub", grub)
        .set(
            "initramfs",
            Obj::new()
                .set("generator", generator)
                .set("resume", resume.filter(|r| !r.is_empty())),
        )
        .set("kernels", Obj::new().set("installed", installed))
        .set(
            "cmdline",
            Obj::new().set("storage", Obj::new().set("resume_offset", offset)),
        )
        .set("esps", esps)
        .set("efi", efi)
        .build();
    tell(work);
    Ok(Boot {
        refs,
        host: host(work),
        os: os(work, kernel),
        firmware: Obj::new().set("mode", mode).build(),
        section: boot,
    })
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
    let os = work.facts.os_release.here();
    let get = |k: &str| os.and_then(|o| o.get(k)).filter(|v| !v.is_empty());
    let value = Obj::new()
        .set("id", get("ID"))
        .set("version_id", get("VERSION_ID"))
        .set("version_codename", get("VERSION_CODENAME"))
        .set("machine", "x86_64")
        .set("kernel_release", kernel)
        .build();
    for key in ["id", "version_id", "version_codename"] {
        if value.get_str(key).is_some() {
            work.marks
                .value(format!("/os/{key}"), Whence::File, "/etc/os-release");
        }
    }
    work.marks.value(
        "/os/kernel_release".into(),
        Whence::Derived,
        "the installed kernels",
    );
    value
}

/// What the user is told of the boot, and one thing to accept.
fn tell(work: &mut Work<'_>) {
    let facts = work.facts;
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
    if facts.names.kept.contains_key("etc/multipath.conf") {
        work.marks.note(
            "multipath_conf",
            "/etc/multipath.conf is there, but no record has a disk on multipath",
        );
    }
    let enforcing = facts.selinux.here().and_then(|s| s.get("SELINUX"));
    let enforcing = enforcing.is_some_and(|s| s == "enforcing");
    if enforcing && facts.config.here().is_some_and(|c| !c.xattrs) {
        let words = Words {
            what: "the files come back without their SELinux labels".into(),
            why: "the backup was made without attributes (`-z`), and SELinux is enforcing".into(),
            risk: "the system doesn't start until it is relabelled (`touch /.autorelabel`)".into(),
            ..Words::default()
        };
        let from = (Whence::Record, "mondorestore.cfg");
        work.marks.left_out("no_labels", Vec::new(), from, words);
    }
    let gpt: Vec<&str> = work
        .disks
        .iter()
        .filter(|d| d.gpt)
        .map(|d| d.name.as_str())
        .collect();
    if !gpt.is_empty() {
        let text = format!(
            "the GUIDs and names of the partitions on {}",
            gpt.join(", ")
        );
        work.marks
            .note("not_recorded", format!("not recorded, so new: {text}"));
    }
    let without: Vec<String> = work
        .contents
        .iter()
        .filter(|(_, c)| c.label.is_none() && c.kind != "LVM2_member")
        .map(|(n, _)| work.called(n))
        .collect();
    if !without.is_empty() {
        let text = format!(
            "nothing in the backup names a label of {}: if there was one, it is lost",
            without.join(", ")
        );
        work.marks.note("no_label", text);
    }
}

/// `boot.grub`, once it is sure that GRUB 2 is the loader.
fn grub(work: &mut Work<'_>) -> Result<Value, Refusal> {
    let facts = work.facts;
    let no = |why: String| Err(Refusal::new("loader", why));
    if !work.uefi {
        let name = facts.config.here().and_then(|c| c.loader_name.as_deref());
        match name.filter(|n| !n.is_empty()) {
            Some(n) if n.eq_ignore_ascii_case("GRUB") => {}
            Some(n) => {
                let name = show(n.as_bytes());
                return no(format!("the loader is {name}; only GRUB 2 is supported"));
            }
            None => return no("no loader was found (mondorestore.cfg names none)".into()),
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
    let cfg = facts
        .grub_cfg
        .iter()
        .find(|(p, _)| refuse::slashless(p) == file);
    let lang = cfg.and_then(|(_, g)| g.here()).and_then(|g| g.lang.clone());
    if lang.is_some() {
        let source = format!("/{file}");
        work.marks
            .value("/boot/grub/grub_cfg/lang".into(), Whence::File, &source);
    }
    let mut keys = Obj::new();
    for key in ["GRUB_DISTRIBUTOR", "GRUB_ENABLE_CRYPTODISK"] {
        let value = facts.default_grub.here().and_then(|d| d.get(key));
        // Between the words of a command a tab is as good as a space.
        keys.put_some(key, value.map(|v| v.replace('\t', " ")));
    }
    work.marks
        .value("/boot/grub/dir".into(), Whence::File, "the names in /boot");
    Ok(Obj::new()
        .set("dir", format!("/{dir}"))
        .set("grub_cfg", Obj::new().set("lang", lang))
        .set("default_grub", keys)
        .build())
}

fn generator(work: &mut Work<'_>) -> Result<&'static str, Refusal> {
    const DRACUT: &str = "dracut";
    const TOOLS: &str = "initramfs-tools";
    let any = |names: &[&str]| {
        let kept = &work.facts.names.kept;
        names.iter().any(|n| kept.contains_key(*n))
    };
    let dracut = any(&["usr/bin/dracut", "usr/lib/dracut/dracut-init.sh"]);
    let tools = any(&["usr/sbin/mkinitramfs", "usr/share/initramfs-tools/hooks"]);
    // `load` runs its own family's, and there is no other in Red Hat's.
    let tools = tools && work.family == Family::Debian;
    let found = match (dracut, tools) {
        (true, _) => Some(DRACUT),
        (false, true) => Some(TOOLS),
        (false, false) => None,
    };
    let usual = match work.family {
        Family::Debian => TOOLS,
        Family::RedHat => DRACUT,
    };
    let path = "/boot/initramfs/generator".to_string();
    let (set, source) = ("boot.generator", "the names in /usr");
    if let Some(given) = work.asked.get(set) {
        let (own, other) = if given == DRACUT {
            (dracut, tools)
        } else {
            (tools, dracut)
        };
        if !own && (other || (work.family == Family::RedHat && given == TOOLS)) {
            let text = format!("--set {set}={given}: that isn't installed in the backup");
            return Err(Refusal::new(super::make::USAGE, text));
        }
        // Where both are installed neither is what the backup says.
        let sure = found.filter(|f| dracut != tools && *f == usual);
        work.marks
            .answered(set, path, given, sure.map(|f| (f, source)));
        return Ok(if given == DRACUT { DRACUT } else { TOOLS });
    }
    let Some(found) = found else {
        let why = "what makes the initramfs: the backup has neither dracut nor initramfs-tools";
        work.marks.need(set.into(), why, Some(usual.into()));
        return Ok(usual);
    };
    if dracut != tools && found == usual {
        work.marks.value(path, Whence::File, source);
        return Ok(found);
    }
    let why = if dracut && tools {
        format!("{DRACUT} and {TOOLS} are both installed")
    } else {
        format!("{usual} is usual on this system, but isn't installed")
    };
    let words = Words {
        what: format!("the initramfs is made with {found}"),
        why,
        risk: "made with the wrong one, the system may not start".into(),
        change: match (dracut && tools, found) {
            (false, _) => Vec::new(),
            (true, DRACUT) => vec![format!("{set}={TOOLS}")],
            (true, _) => vec![format!("{set}={DRACUT}")],
        },
        ..Words::default()
    };
    work.marks
        .guess("generator", vec![path], (Whence::Derived, source), words);
    Ok(found)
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

/// `boot.efi` with the one entry made up for ESP on DEVICE.
fn entry(work: &mut Work<'_>, esp: &Esp, device: &str) -> Result<(Value, bool), Refusal> {
    let dirs = directories(esp);
    let set = "boot.entry";
    let given = work.asked.get(set);
    if let Some(g) = given.filter(|g| !dirs.iter().any(|d| same(d, g))) {
        let text = format!("--set {set}={g}: EFI/ has no such directory with a loader");
        return Err(Refusal::new(super::make::USAGE, text));
    }
    let dir = match (given, &dirs[..]) {
        (Some(g), _) => dirs.iter().find(|d| same(d, g)),
        (None, [one]) => Some(one),
        (None, []) => None,
        (None, [first, ..]) => {
            let why = format!("which directory in EFI/ is this system's ({})", list(&dirs));
            work.marks.need(set.into(), why, own_id(work.facts, &dirs));
            Some(first)
        }
    };
    let Some(dir) = dir else {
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
    let grub = file(esp, &format!("EFI/{dir}/grubx64.efi"));
    let Some(loader) = shim.or(grub) else {
        return Err(Refusal::new(
            "loader",
            "no loader was found (EFI/ is empty)",
        ));
    };
    let name = loader.path.rsplit('/').next().unwrap_or("");
    let csv = esp
        .csv
        .iter()
        .find(|(d, _)| same(d, dir))
        .and_then(|(_, c)| c.here());
    let label = csv.into_iter().flatten().find(|(f, _)| same(f, name));
    let label = label.map(|(_, l)| l.trim()).filter(|l| {
        let plain = l.chars().all(|c| !c.is_control());
        !l.is_empty() && l.chars().count() <= 64 && plain
    });
    let source = if label.is_some() {
        format!("EFI/{dir}/BOOTX64.CSV")
    } else {
        ESP_SOURCE.into()
    };
    let label = label.unwrap_or(dir);
    let (i, j) = work.part(device).unwrap_or_default();
    let (disk, part) = (&work.disks[i], &work.disks[i].parts[j]);
    let entry = Obj::new()
        .set("number", "0000")
        .set("description", label)
        .set("active", true)
        .set("file", format!("\\{}", loader.path.replace('/', "\\")))
        .set(
            "partition",
            Obj::new()
                .set("number", u64::from(part.number))
                .set("table", if disk.gpt { "gpt" } else { "dos" })
                .set("device", device)
                .set("start_lba", part.start)
                .set("sectors", part.sectors),
        );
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
        work.marks
            .value("/boot/efi/entries/0/file".into(), Whence::User, "--set");
    }
    fallback(work, esp, &dirs, dir);
    Ok((efi, shim.is_some()))
}

fn no_entry(work: &mut Work<'_>) {
    let words = Words {
        what: "no entry is made for the firmware: only EFI/BOOT/BOOTX64.EFI is there".into(),
        why: "EFI/ has no directory of the system's own with a loader".into(),
        risk: "firmware that doesn't try the fallback path doesn't find the system".into(),
        ..Words::default()
    };
    let paths = vec!["/boot/efi".into()];
    work.marks
        .guess("efi_fallback", paths, (Whence::Derived, ESP_SOURCE), words);
}

/// The answers that take another of DIRS than OWN.
fn other_entries(dirs: &[String], own: &str) -> Vec<String> {
    let others = dirs.iter().filter(|d| *d != own && efi_dir(d));
    others.map(|d| format!("boot.entry={d}")).collect()
}

fn list(dirs: &[String]) -> String {
    let all: Vec<String> = dirs.iter().map(|d| show(d.as_bytes())).collect();
    all.join(", ")
}

/// The directory called as the system's `ID`, for an offer.
fn own_id(facts: &Facts, dirs: &[String]) -> Option<String> {
    let id = facts.os_release.here()?.get("ID")?;
    dirs.iter().find(|d| same(d, id)).cloned()
}

/// Whose `EFI/BOOT/BOOTX64.EFI` is, where another system could own it.
fn fallback(work: &mut Work<'_>, esp: &Esp, dirs: &[String], own: &str) {
    let Some(f) = file(esp, "EFI/BOOT/BOOTX64.EFI") else {
        return;
    };
    let windows = |f: &EspFile| f.path.to_ascii_lowercase().starts_with("efi/microsoft/");
    if dirs.len() < 2 && !esp.files.iter().any(windows) {
        return;
    }
    let top = |f: &EspFile| f.path.split('/').nth(1).map(str::to_ascii_lowercase);
    let owners: BTreeSet<_> = esp
        .files
        .iter()
        .filter(|o| f.sha256.is_some() && o.sha256 == f.sha256)
        .filter_map(top)
        .filter(|d| d != "boot")
        .collect();
    if !owners.is_empty() {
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
        assert!(notes(&v).contains(&"running_kernel"));
        assert_eq!(v.str_at(&["os", "kernel_release"]), Some("6.1.0-58-amd64"));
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
        assert_eq!(open(&made(&f, &[])), ["efi_entry", "ext_features"]);
        f.esps[0]
            .files
            .push(plain("EFI/Microsoft/Boot/bootmgfw.efi"));
        assert_eq!(
            open(&made(&f, &[])),
            ["efi_entry", "efi_fallback_owner", "ext_features"]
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

    #[test]
    fn selinux_without_labels_is_an_open_point() {
        let mut f = rlvm();
        if let Found::Here(c) = &mut f.config {
            c.xattrs = false;
        }
        assert_eq!(open(&made(&f, &[])), ["no_labels", "xfs_features"]);
        f.selinux = shell(&[("SELINUX", "permissive")]);
        assert_eq!(open(&made(&f, &[])), ["xfs_features"]);
    }

    #[test]
    fn the_notes_of_the_real_machines() {
        let all = |f: Facts| made(&f, &[]);
        let deb = all(deb());
        assert_eq!(notes(&deb), ["debconf_device", "disk_left_out", "no_label"]);
        let ubuefi = all(ubuefi());
        assert_eq!(
            notes(&ubuefi),
            [
                "disk_left_out",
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
        f.config = Found::Bad(super::super::Bad::NotUnderstood(Odd {
            what: "mondorestore.cfg".into(),
            line: 4,
            text: "?".into(),
        }));
        refused(&f, &[], "not_understood", "line 4");
    }
}
