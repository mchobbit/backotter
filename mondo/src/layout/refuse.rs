//! What the first version takes, and every "not in this version".

use super::conf::Cmdline;
use super::facts::Facts;
use super::fdisk::Disk;
use super::mountlist::{MountRow, RowSize};
use super::names::{BACKUP_SERVER, DEBIAN_LOADER, MAIL_GATEWAY, MARKS};
use super::{Found, boot, grade, signs, system};
use crate::entry::show;
use crate::report::Refusal;
use std::borrow::Cow;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Family {
    /// `/boot/grub`, usually initramfs-tools.
    Debian,
    /// `/boot/grub2`, dracut.
    RedHat,
}

/// `ID`, the first part of `VERSION_ID` (`*`: any), the family, the name.
pub(super) type System = (&'static str, &'static str, Family, &'static str);

/// What is taken.  Fewer than holt's own: many of its systems need what only a live one can
/// tell.  The tests hold each row to holt's table.
pub(super) const SYSTEMS: [System; 19] = [
    ("debian", "12", Family::Debian, "Debian 12"),
    ("debian", "13", Family::Debian, "Debian 13"),
    ("debian", "14", Family::Debian, "Debian 14"),
    ("ubuntu", "24", Family::Debian, "Ubuntu 24.04"),
    ("ubuntu", "26", Family::Debian, "Ubuntu 26.04"),
    ("linuxmint", "22", Family::Debian, "Linux Mint 22"),
    ("zorin", "18", Family::Debian, "Zorin OS 18"),
    ("neon", "24", Family::Debian, "KDE neon"),
    ("elementary", "8", Family::Debian, "elementary OS 8"),
    ("tuxedo", "24", Family::Debian, "TUXEDO OS 24.04"),
    ("devuan", "6", Family::Debian, "Devuan 6"),
    ("kali", "*", Family::Debian, "Kali Linux"),
    ("rocky", "10", Family::RedHat, "Rocky Linux 10"),
    ("almalinux", "10", Family::RedHat, "AlmaLinux 10"),
    ("centos", "10", Family::RedHat, "CentOS Stream 10"),
    ("fedora", "44", Family::RedHat, "Fedora 44"),
    ("fedora", "45", Family::RedHat, "Fedora 45"),
    ("nobara", "44", Family::RedHat, "Nobara 44"),
    ("ultramarine", "45", Family::RedHat, "Ultramarine 45"),
];

/// The family of the system with os-release's `ID`, `VERSION_ID` and
/// `VERSION_CODENAME`, if it is one of `SYSTEMS`.
pub fn family(id: &str, version: Option<&str>, codename: Option<&str>) -> Option<Family> {
    supported(id, version, codename).map(|system| system.2)
}

/// ID and major version of the system, as `SYSTEMS` and the matrix have it.
/// `check` has made sure that it is there.
pub(super) fn known_as(facts: &Facts) -> (&'static str, &'static str) {
    let system = facts.os_release.here().and_then(|os| {
        let value = |key: &str| os.get(key).map(String::as_str);
        supported(value("ID")?, value("VERSION_ID"), value("VERSION_CODENAME"))
    });
    system.map_or(("", ""), |&(id, major, ..)| (id, major))
}

/// The row of `SYSTEMS` for what os-release says.
fn supported(id: &str, version: Option<&str>, codename: Option<&str>) -> Option<&'static System> {
    let version = version.unwrap_or("");
    // While Debian 14 is in testing it has no VERSION_ID.
    let testing = id == "debian" && version.is_empty() && codename == Some("forky");
    let release = if testing { "14" } else { major(version) };
    SYSTEMS
        .iter()
        .find(|(own_id, own_major, ..)| *own_id == id && [release, "*"].contains(own_major))
}

pub(super) fn major(version: &str) -> &str {
    version.split('.').next().unwrap_or("")
}

/// Why the system ID, MAJOR, which isn't one of `SYSTEMS`, isn't taken, by
/// the matrix.
pub(super) fn why_not(id: &str, major: &str) -> &'static str {
    // autorewritten
    if OTHERS.contains(&id) {
        return NOT_LINUX;
    }
    // Lilidog's editions in either spelling, as bko-holt takes them (osrel.rs's is_lilidog).
    let either =
        |i: &str| ["Lilidog", "Beardog", "waydog"].contains(&i) && i.eq_ignore_ascii_case(id);
    let mut rows: Vec<_> = grade::matrix()
        .filter(|r| r.id == id || either(r.id))
        .collect();
    if rows.is_empty() {
        return NOT_HOLT;
    }
    rows.retain(|r| [major, "*"].contains(&r.major));
    if rows.is_empty() {
        // What Mondo can do with another release says nothing about this one: it may
        // be of another kind.
        "bko-holt can't restore this release of it"
    } else if rows.iter().all(|r| r.mondo == "no") {
        NO_MONDO
    } else {
        "bko-holt can restore it, but not from a Mondo backup yet"
    }
}

/// Those of bko-holt's systems that aren't Linux.
pub(super) const OTHERS: [&str; 13] = [
    "freebsd",
    "hardenedbsd",
    "ghostbsd",
    "midnightbsd",
    "netbsd",
    "alpinebsd",
    "openbsd",
    "dragonfly",
    "haiku",
    "omnios",
    "openindiana",
    "redox",
    "sculpt",
];

const NOT_LINUX: &str = "bko-holt can restore it from a BackOtter backup, but Mondo Rescue is for \
                         Linux alone, so this backup can't be complete";

const NOT_HOLT: &str = "bko-holt can't restore it";

const NO_MONDO: &str = "bko-holt can restore it from a BackOtter backup, but Mondo Rescue can't \
                        back up systems of this kind, so this backup can't be complete";

/// What follows a refusal: the files are still there.  `unpack` demands a
/// mount at its target.
const WAY_ON: &str = "The files in the backup can still be restored: mount an empty file system, \
                      and give its mount point to `bko-mondo unpack --target DIR`";

/// WHY, and what can still be done.  A refusal that names an answer to give has its
/// way on already, but for the one that asks for the system: the user may not know it.
pub(super) fn with_way_on(why: Refusal) -> Refusal {
    if why.text.contains("--set ") && !asks_for_system(&why) {
        return why;
    }
    Refusal::new(why.code, format!("{}.  {WAY_ON}", why.text))
}

/// Whether WHY is that nothing says what system it is.
fn asks_for_system(why: &Refusal) -> bool {
    why.text.contains("--set os=")
}

/// The directories a system can't do without.  Each may be a file system of
/// its own, and then that one must come back.
pub(super) const SYSTEM_DIRS: [&str; 7] =
    ["/", "/boot", "/boot/efi", "/efi", "/usr", "/var", "/etc"];

/// Whether fstab's type for a device agrees with what is on it.
pub fn type_agrees(fstab: &str, content: &str) -> bool {
    fstab.split(',').any(|kind| match kind {
        "auto" => true,
        "msdos" | "dos" => content == "vfat",
        // Its driver mounts all three.
        "ext4" => ["ext2", "ext3", "ext4"].contains(&content),
        _ => kind == content,
    })
}

/// The file systems that can be made, by their names in the mountlist.
const FORMATS: [&str; 9] = [
    "ext2", "ext3", "ext4", "xfs", "btrfs", "f2fs", "nilfs2", "vfat", "swap",
];

/// Whether FORMAT, as the mountlist has it, is one that can be made.
pub(super) fn can_make(format: &str) -> bool {
    FORMATS.contains(&format)
}

/// Why WHAT, with the file system FORMAT, can't come back.
pub(super) fn bad_format(what: &str, format: &str) -> Refusal {
    // autorewritten
    if format == "zfs" {
        let text = format!("{what} is on ZFS, which `bko-mondo layout` can't make yet");
        return Refusal::new("zfs", text);
    }
    let format = show(format.as_bytes());
    let [others @ .., last] = FORMATS;
    let others = others.join(", ");
    let text =
        format!("{what} has the file system {format}, which isn't one of {others} and {last}");
    Refusal::new("fs_unsupported", text)
}

/// Everything that can be refused before a disk is looked at.
///
/// # Errors
///
/// The first of the design's "Refusals" that holds.
pub fn check(facts: &Facts) -> Result<Family, Refusal> {
    match system(facts) {
        Err(why) if !asks_for_system(&why) => Err(why),
        // The question which system it is comes last: what is missing, or odd, says more,
        // and with such a backup the answer would be for nothing.
        family => all_else(facts).and(family),
    }
}

/// The same for all but the system's name.
fn all_else(facts: &Facts) -> Result<(), Refusal> {
    // autorewritten
    x86_64(facts)?;
    whole(facts)?;
    let rows = mountlist(facts)?;
    no_image(rows)?;
    system_files_readable(facts)?;
    signs::check(facts)?;
    // Only now: such a row mostly comes from RAID, and that says more.
    if let Some(row) = super::mountlist::odd(rows) {
        return Err(no_size(facts, row).unwrap_or_else(|| row.not_understood().into()));
    }
    signs::formats(facts)
}

/// Refuses a backup without the loader of x86-64's programs, by either of its paths.
fn x86_64(facts: &Facts) -> Result<(), Refusal> {
    // autorewritten
    let loaders = ["usr/lib64/ld-linux-x86-64.so.2", DEBIAN_LOADER];
    if loaders.iter().any(|l| facts.names.kept.contains_key(*l)) {
        return Ok(());
    }
    // A backup of some directories can lack it too, or have only the link to it: then
    // what is missing says more.  But GRUB's directory alone doesn't count, for a
    // machine of another kind can do without GRUB.
    if missing(facts)?.iter().any(|what| *what != GRUB_DIR) {
        whole(facts)?;
    }
    Err(Refusal::new(
        "arch",
        "the system isn't x86-64: the backup has no ld-linux-x86-64.so.2",
    ))
}

/// Refuses a backup with a partition image: Mondo's `-x` saves a partition as it is,
/// whatever is on it.
fn no_image(rows: &[MountRow]) -> Result<(), Refusal> {
    let Some(image) = rows.iter().find(|r| r.mount == "image") else {
        return Ok(());
    };
    let device = show(image.device.as_bytes());
    Err(Refusal::new(
        "partition_image",
        format!("{device} was saved as a partition image (`-x`), which can't be restored"),
    ))
}

/// Refuses a bad file, if a layout can't be made without what it says.
fn system_files_readable(facts: &Facts) -> Result<(), Refusal> {
    // autorewritten
    // Where the kernel itself says which arrays there were, a bad list of them is as
    // if it weren't there.  `make::unread` tells of it.
    if facts.mdstat.here().is_none() {
        facts.raidtab.needed()?;
        facts.mdadm.needed()?;
    }
    facts.fstab.needed()?;
    // No other record says for certain that nothing was encrypted.
    facts.crypttab.needed()?;
    Ok(())
}

/// Why Mindi has written -1 as the size in ROW, as far as the log tells, and what
/// helps.  It asks fdisk, and then `df`, which only knows what is mounted: nothing of
/// LVM's.  `None`: it isn't that, or fdisk had the size.
fn no_size(facts: &Facts, row: &MountRow) -> Option<Refusal> {
    // autorewritten
    if row.size != RowSize::Unknown {
        return None;
    }
    let listed =
        |d: &Disk| d.device == row.device || d.parts.iter().any(|p| p.device == row.device);
    let (why, cure) = match facts.fdisk.here() {
        None => (
            "Either fdisk wasn't installed on the old machine, which Mindi asks for the sizes, or \
             the disk wasn't there during the backup, as can be with `nofail` in /etc/fstab",
            "install fdisk there, and connect the disk or take its line out of /etc/fstab",
        ),
        Some(disks) if disks.is_empty() => (
            "Probably fdisk wasn't installed on the old machine: Mindi asks it for the sizes, and \
             the log has nothing from it",
            "install fdisk there",
        ),
        Some(disks) if disks.iter().any(listed) => return None,
        Some(_) => (
            "Probably the disk wasn't there during the backup: the log's list of disks doesn't \
             have it, and with `nofail` in /etc/fstab a system starts without a disk",
            "connect the disk, or take its line out of /etc/fstab",
        ),
    };
    let text = format!(
        "{}, line {} has no size for {}, only -1.  {why}.  bko-mondo doesn't make a size up.  If \
         the old machine still runs: {cure}, and make a new backup",
        super::mountlist::WHAT,
        row.line,
        show(row.device.as_bytes()),
    );
    Some(Refusal::new("not_understood", text))
}

/// The mountlist, without which there is nothing to go by.
pub(super) fn mountlist(facts: &Facts) -> Result<&[MountRow], Refusal> {
    match facts.mountlist.needed()? {
        Some(rows) if !rows.is_empty() => Ok(rows),
        _ => Err(Refusal::new(
            "unreadable",
            "the backup's records have no mountlist.txt with anything in it",
        )),
    }
}

/// The system's family, if it is one that is taken.
fn system(facts: &Facts) -> Result<Family, Refusal> {
    // autorewritten
    if let Some(asks) = system::unknown(facts) {
        return Err(unnamed(facts, asks));
    }
    let get = |key: &str| facts.os_release.here()?.get(key).map(String::as_str);
    let id = get("ID").unwrap_or_default();
    let version = get("VERSION_ID");
    let release = major(version.unwrap_or_default());
    let name = get("PRETTY_NAME").filter(|n| !n.is_empty()).unwrap_or(id);
    let name = show(name.as_bytes());

    let Some(family) = family(id, version, get("VERSION_CODENAME")) else {
        return Err(unsupported(&name, why_not(id, release)));
    };
    if let Some((other, why)) = marked(facts) {
        // Where the user has named the system, it doesn't call itself anything.
        let described = if facts.os_set.is_some() {
            other.into()
        } else {
            format!("{other}, though it calls itself {name}")
        };
        return Err(unsupported(&described, why));
    }
    if image_based(facts) {
        // Fedora's name, but other disks.  bko-holt has it at these two (its FEDORA_ATOMIC).
        let atomic = matches!((id, release), ("fedora", "44" | "45"));
        return Err(unsupported(&name, if atomic { NO_MONDO } else { OSTREE }));
    }
    Ok(family)
}

/// The refusal where no os-release says what system it is: ASKS, the question to the
/// user, unless no answer to it would be true.
fn unnamed(facts: &Facts, asks: Refusal) -> Refusal {
    if let Some((other, why)) = marked(facts) {
        unsupported(other, why)
    } else if image_based(facts) {
        let text = format!("it can't be told what system this is, but {OSTREE}");
        Refusal::new("os_unsupported", text)
    } else {
        asks
    }
}

const OSTREE: &str = "its edition is image-based (it has /ostree), and that can't be restored from \
                      a Mondo backup";

/// The refusal of the system NAME, for WHY, and what is supported.  That is no help
/// where the reason is Mondo's: then the backup itself can't be complete.
fn unsupported(name: &str, why: &str) -> Refusal {
    let mut text = format!("the system is {name}; {why}");
    if ![NO_MONDO, NOT_LINUX].contains(&why) {
        text += ".  Supported are ";
        text += &SYSTEMS.map(|s| s.3).join(", ");
    }
    Refusal::new("os_unsupported", text)
}

/// The system that a file of its own tells of, and why it isn't taken: in os-release
/// it has another's name.
fn marked(facts: &Facts) -> Option<(&'static str, &'static str)> {
    let (_, name) = MARKS
        .iter()
        .find(|(file, _)| facts.names.kept.contains_key(*file))?;
    let not_holt = [BACKUP_SERVER, MAIL_GATEWAY].contains(name);
    Some((name, if not_holt { NOT_HOLT } else { NO_MONDO }))
}

fn image_based(facts: &Facts) -> bool {
    let mut names = facts.names.kept.keys();
    names.any(|n| n == "ostree" || n.starts_with("ostree/"))
}

const GRUB_DIR: &str = "GRUB's directory in /boot";

/// What a whole system has and the backup hasn't.  Mondo writes a full,
/// ordinary mountlist into a backup of `/etc` alone, so only the names tell.
fn missing(facts: &Facts) -> Result<Vec<&'static str>, Refusal> {
    // autorewritten
    let fstab = facts.names.kept.contains_key("etc/fstab");
    let kernel = !boot::kernels(facts).is_empty();
    let esp_loader = !starts_by_uefi(facts)? || has_efi_loader(facts);
    let filled = |dir| files_at(facts, dir) > 0;
    let parts = [
        (fstab, "/etc/fstab"),
        (kernel, "a kernel in /boot with its modules"),
        (has_loader(facts), GRUB_DIR),
        (filled("/usr"), "what is in /usr"),
        (filled("/etc"), "what is in /etc"),
        (filled("/var"), "what is in /var"),
        (esp_loader, "the boot loader on the EFI system partition"),
    ];
    let missing = parts.into_iter().filter(|(there, _)| !there);
    Ok(missing.map(|(_, what)| what).collect())
}

/// Whether `/boot` has a loader.  One other than GRUB 2 will do here: it has a refusal
/// of its own, `loader`.
fn has_loader(facts: &Facts) -> bool {
    let kept = &facts.names.kept;
    kept.keys()
        .any(|n| n.starts_with("boot/grub/") || n == "boot/grub2/grub.cfg" || n == "boot/syslinux")
}

fn starts_by_uefi(facts: &Facts) -> Result<bool, Refusal> {
    let config = facts.config.needed()?;
    Ok(config.is_some_and(|c| is_uefi(c.boot_type.as_deref())))
}

fn has_efi_loader(facts: &Facts) -> bool {
    facts
        .esps
        .iter()
        .flat_map(|esp| &esp.files)
        .any(|f| f.path.to_ascii_lowercase().ends_with(".efi"))
}

/// Refuses a backup that lacks a part of the system.
fn whole(facts: &Facts) -> Result<(), Refusal> {
    // autorewritten
    let missing = missing(facts)?;
    if missing.is_empty() {
        return Ok(());
    }
    // On ZFS there may be no ESP in fstab, say: then that is the reason.
    signs::check(facts)?;
    let are = if missing.len() == 1 { "is" } else { "are" };
    let missing = missing.join(", ");
    let made = made_with(facts);
    Err(Refusal::new(
        "partial_backup",
        format!("the backup doesn't hold the whole system: {missing} {are} missing{made}"),
    ))
}

/// The options that made it a backup of a part, as an aside: ` (it was made with -I /etc
/// and -E /srv)`.  Empty if there was none.
fn made_with(facts: &Facts) -> String {
    // autorewritten
    // With a list of files the log calls its name an include path too.
    let source = match &facts.own_list {
        Some(list) => ("-J", Some(list)),
        None => ("-I", facts.include.as_ref()),
    };
    let mut options = Vec::new();
    for (option, value) in [source, ("-E", facts.exclude.as_ref())] {
        // Mondo's own form is `|/etc|/srv`.  `/` is everything, so it chose nothing.
        let paths: Vec<_> = value
            .into_iter()
            .flat_map(|v| v.split('|'))
            .filter(|p| !["", "/"].contains(p))
            .collect();
        if !paths.is_empty() {
            options.push(format!("{option} {}", show(paths.join(" ").as_bytes())));
        }
    }
    if options.is_empty() {
        return String::new();
    }
    format!(" (it was made with {})", options.join(" and "))
}

/// Whether `boot-type` in mondorestore.cfg is UEFI's.  3.2.2 can write `EFI` too.
pub(super) fn is_uefi(boot_type: Option<&str>) -> bool {
    matches!(boot_type, Some("UEFI" | "EFI"))
}

/// The settings of GRUB with words of the kernel's command line.
pub(super) const GRUB_LINES: [&str; 2] = ["GRUB_CMDLINE_LINUX", "GRUB_CMDLINE_LINUX_DEFAULT"];

/// Every command line the backup has, and where from.
pub(super) fn command_lines(facts: &Facts) -> Vec<(String, Cow<'_, Cmdline>)> {
    // autorewritten
    let mut all = Vec::new();
    for (from, line) in [
        ("the kernel command line", &facts.cmdline),
        ("/etc/kernel/cmdline", &facts.kernel_cmdline),
    ] {
        if let Found::Here(line) = line {
            all.push((from.into(), Cow::Borrowed(line)));
        }
    }
    for (path, grub) in &facts.grub_cfg {
        if let Found::Here(grub) = grub {
            let from = format!("/{}", slashless(path));
            all.push((from, Cow::Borrowed(&grub.cmdline)));
        }
    }
    for (name, entry) in &facts.loader_entries {
        if let Found::Here(entry) = entry {
            let from = format!("/boot/loader/entries/{name}");
            all.push((from, Cow::Borrowed(&entry.cmdline)));
        }
    }
    for (file, settings) in facts.grub_settings() {
        for key in GRUB_LINES {
            if let Some(value) = settings.get(key) {
                all.push((format!("{key} in {file}"), Cow::Owned(words(value))));
            }
        }
    }
    all.retain(|(_, line)| !line.is_empty());
    all
}

/// The words of a value in `/etc/default/grub`.
pub(super) fn words(value: &str) -> Cmdline {
    // Quotes are taken off a value only, not off a whole word.
    let word = |w: &str| match w.split_once('=') {
        Some((key, value)) => (key.into(), Some(value.trim_matches('"').into())),
        None => (w.into(), None),
    };
    value.split_whitespace().map(word).collect()
}

/// PATH as the backup's names are written: `boot/efi`.
pub(super) fn slashless(path: &str) -> &str {
    path.trim_start_matches('/')
}

/// How many files the backup has below MOUNT.
pub(super) fn files_at(facts: &Facts, mount: &str) -> u64 {
    let below = &facts.names.below;
    below.get(slashless(mount)).copied().unwrap_or(0)
}

/// Whether the system can't do without what is at MOUNT.
pub(super) fn system_dir(mount: &str) -> bool {
    SYSTEM_DIRS.contains(&mount)
}

/// Whether what is at MOUNT must come back.
pub(super) fn needed(facts: &Facts, mount: &str) -> bool {
    system_dir(mount) || (mount.starts_with('/') && files_at(facts, mount) > 0)
}

#[cfg(test)]
mod tests {
    use super::super::fdisk::{PartKind, TableKind};
    use super::super::gather::fixture;
    use super::super::grubcfg::GrubFacts;
    use super::super::testing::{
        bad, below, cmdline, deb, disk, free, here, keep, line, mount, no_log, no_table, plain,
        rlvm, row, shell, ubuefi, vda,
    };
    use super::super::{Bad, NotUnderstood, Small, facts, logfile, mountlist};
    use super::*;

    /// All that is taken, as a refusal has it.
    const SUPPORTED: &str = ".  Supported are Debian 12, Debian 13, Debian 14, Ubuntu 24.04, \
                             Ubuntu 26.04, Linux Mint 22, Zorin OS 18, KDE neon, elementary OS 8, \
                             TUXEDO OS 24.04, Devuan 6, Kali Linux, Rocky Linux 10, AlmaLinux 10, \
                             CentOS Stream 10, Fedora 44, Fedora 45, Nobara 44, Ultramarine 45";
    const LATER: &str = "bko-holt can restore it, but not from a Mondo backup yet";
    const NOT_THIS_RELEASE: &str = "bko-holt can't restore this release of it";

    /// The facts of BASE, one of the real machines, after CHANGE.
    fn with(base: fn() -> Facts, change: impl FnOnce(&mut Facts)) -> Facts {
        let mut f = base();
        change(&mut f);
        f
    }

    #[track_caller]
    fn refusal(f: &Facts) -> Refusal {
        check(f).expect_err("it is taken")
    }

    /// BASE is refused with CODE after CHANGE, and TEXT is in what is said of it.
    #[track_caller]
    fn refuses(base: fn() -> Facts, code: &str, text: &str, change: impl FnOnce(&mut Facts)) {
        let why = refusal(&with(base, change));
        assert_eq!(why.code, code, "{}", why.text);
        assert!(why.text.contains(text), "{}", why.text);
    }

    /// F's system gets another name in os-release: Some OS.
    fn rename(f: &mut Facts, id: &str, version: &str) {
        f.os_release = shell(&[
            ("ID", id),
            ("VERSION_ID", version),
            ("PRETTY_NAME", "Some OS"),
        ]);
    }

    /// A line of WHAT that isn't understood.
    fn odd<T>(what: &str, line: u32) -> Found<T> {
        Found::Bad(Bad::NotUnderstood(NotUnderstood {
            what: what.into(),
            line,
            text: "x\u{1}".into(),
        }))
    }

    /// The rows of TEXT, a mountlist.txt, after those that F has.
    fn add_rows(f: &mut Facts, text: &[u8]) {
        here(&mut f.mountlist).extend(mountlist::parse(text).unwrap());
    }

    /// The same without those that F has.
    fn rows(f: &mut Facts, text: &[u8]) {
        f.mountlist = Found::Absent;
        add_rows(f, text);
    }

    fn word(f: &mut Facts, key: &str, value: &str) {
        here(&mut f.cmdline).push((key.into(), Some(value.into())));
    }

    /// F's grub.cfg loads the module NAME.
    fn module(f: &mut Facts, name: &str) {
        for grub in f.grub_cfg.values_mut() {
            here(grub).modules.insert(name.into());
        }
    }

    const CRYPTODISK: &str = "GRUB_ENABLE_CRYPTODISK";

    /// F's GRUB may open encrypted disks, or not: `y` or `n`.
    fn cryptodisk(f: &mut Facts, value: &str) {
        here(&mut f.default_grub).insert(CRYPTODISK.into(), value.into());
    }

    /// The backup has no name that starts with PREFIX.
    fn drop_names(f: &mut Facts, prefix: &str) {
        f.names.kept.retain(|n, _| !n.starts_with(prefix));
    }

    /// The backup lacks the loader of programs, which only x86-64 has.
    fn not_x86(f: &mut Facts) {
        f.names.kept.retain(|n, _| !n.contains("ld-linux-x86-64"));
    }

    // The systems.

    #[test]
    fn every_system_is_one_holt_restores() {
        let holt = include_str!("../../../holt/src/osrel.rs");
        for (id, version, _, name) in SYSTEMS {
            let row = format!("    (\"{id}\", \"{version}\", \"");
            assert!(holt.contains(&row), "{name}");
        }
        for id in OTHERS {
            assert!(holt.contains(&format!("    (\"{id}\", \"")), "{id}");
        }
    }

    #[test]
    fn a_system_is_told_by_its_id_and_major_version() {
        // autorewritten
        let red_hats = [
            "rocky",
            "almalinux",
            "centos",
            "fedora",
            "nobara",
            "ultramarine",
        ];
        for (id, version, own, name) in SYSTEMS {
            let is = if red_hats.contains(&id) {
                Family::RedHat
            } else {
                Family::Debian
            };
            assert_eq!(own, is, "{name}");
            for version in [version.to_string(), format!("{version}.7.1")] {
                assert_eq!(family(id, Some(&version), None), Some(is), "{name}");
            }
        }
        // It has no releases, only dates.
        for version in [None, Some(""), Some("2026.4")] {
            assert_eq!(family("kali", version, None), Some(Family::Debian));
        }
        // In testing it has no VERSION_ID yet.
        for version in [None, Some("")] {
            assert_eq!(
                family("debian", version, Some("forky")),
                Some(Family::Debian)
            );
        }
        for (id, version, codename) in [
            ("debian", Some("11"), None),
            // What is there counts.
            ("debian", Some("11"), Some("forky")),
            ("debian", None, None),
            ("debian", None, Some("sid")),
            // It has a VERSION_ID, if an odd one.
            ("debian", Some(".5"), Some("forky")),
            ("rocky", None, Some("forky")),
            ("rocky", Some("9.4"), None),
            ("rocky", Some("*"), None),
            ("ubuntu", Some("124"), None),
            ("ubuntu", Some("2"), None),
            ("Debian", Some("12"), None),
            ("", None, None),
        ] {
            assert_eq!(family(id, version, codename), None, "{id} {version:?}");
        }
    }

    #[test]
    fn the_major_version_ends_at_the_first_dot() {
        for (version, is) in [("24.04.5", "24"), ("12", "12"), ("", ""), (".5", "")] {
            assert_eq!(major(version), is, "{version}");
        }
    }

    #[test]
    fn a_system_is_known_as_the_tables_have_it() {
        // autorewritten
        assert_eq!(known_as(&deb()), ("debian", "12"));
        assert_eq!(known_as(&ubuefi()), ("ubuntu", "24"));
        assert_eq!(known_as(&rlvm()), ("rocky", "10"));
        let known = |os| {
            let f = with(deb, |f| f.os_release = os);
            known_as(&f)
        };
        assert_eq!(
            known(shell(&[("ID", "kali"), ("VERSION_ID", "2026.4")])),
            ("kali", "*")
        );
        for version in [&[][..], &[("VERSION_ID", "")]] {
            let testing = [&[("ID", "debian"), ("VERSION_CODENAME", "forky")], version].concat();
            assert_eq!(known(shell(&testing)), ("debian", "14"));
        }
        // `check` takes that one too.
        let f = with(deb, |f| {
            f.os_release = shell(&[("ID", "debian"), ("VERSION_CODENAME", "forky")]);
        });
        assert_eq!(check(&f), Ok(Family::Debian));
        for none in [
            Found::Absent,
            bad("set 3"),
            shell(&[("VERSION_ID", "12")]),
            shell(&[("ID", "debian"), ("VERSION_ID", "11")]),
            shell(&[
                ("ID", "debian"),
                ("VERSION_ID", ".5"),
                ("VERSION_CODENAME", "forky"),
            ]),
        ] {
            assert_eq!(known(none), ("", ""));
        }
    }

    /// The system ID, VERSION isn't taken, for REASON.  TAKEN, the list of what is,
    /// comes after it, or nothing.
    #[track_caller]
    fn not_taken(id: &str, version: &str, reason: &str, taken: &str) {
        assert_eq!(why_not(id, major(version)), reason, "{id} {version}");
        let want = format!("the system is Some OS; {reason}{taken}");
        let why = refusal(&with(deb, |f| rename(f, id, version)));
        assert_eq!(why, Refusal::new("os_unsupported", want), "{id} {version}");
    }

    /// The list of what is taken is no help where Mondo itself is the reason.
    #[test]
    fn a_system_that_mondo_cannot_back_up_is_not_taken() {
        // autorewritten
        assert_eq!(
            NOT_LINUX,
            "bko-holt can restore it from a BackOtter backup, but Mondo Rescue is for Linux \
             alone, so this backup can't be complete"
        );
        for id in OTHERS {
            not_taken(id, "15", NOT_LINUX, "");
        }
        assert_eq!(
            NO_MONDO,
            "bko-holt can restore it from a BackOtter backup, but Mondo Rescue can't back up \
             systems of this kind, so this backup can't be complete"
        );
        for (id, version) in [
            ("vanilla", "3.0"),
            ("bazzite", "44"),
            ("bazzite", "45"),
            ("aurora", "45"),
            ("steamos", "3.8"),
            ("kde-linux", "20261201"),
            ("org.gnome.os", "51"),
            ("ubuntu-core", "24"),
            ("opensuse-microos", "20261201"),
            ("aeon", "20261201"),
            ("qubes", "4.3"),
            ("tinyhat", "1"),
            ("puppy", "2606"),
            ("easyos", "7.5"),
            ("zimaos", "1.8"),
            ("deepin", "25"),
            ("nitrux", "7.0.0"),
            ("openkylin", "3.0"),
            ("nixos", "26.05"),
            ("guix", ""),
        ] {
            not_taken(id, version, NO_MONDO, "");
        }
    }

    #[test]
    fn a_system_that_mondo_could_have_backed_up_is_for_later() {
        // autorewritten
        for (id, version) in [
            ("arch", ""),
            ("void", ""),
            ("slackware", "15.0"),
            ("opensuse-tumbleweed", ""),
            ("linuxmint", "27"),
            ("Lilidog", "13"),
            ("lilidog", "13"),
            ("beardog", "13"),
            ("Waydog", "13"),
        ] {
            not_taken(id, version, LATER, SUPPORTED);
        }
        // Fedora 44 has a row for Kinoite too, which Mondo can't back up: one kind that it
        // can is enough.
        assert_eq!(why_not("fedora", "44"), LATER);
    }

    #[test]
    fn a_system_that_holt_cannot_restore_is_not_taken() {
        // autorewritten
        assert_eq!(NOT_HOLT, "bko-holt can't restore it");
        not_taken("plan9", "4", NOT_HOLT, SUPPORTED);
        // Not this release: it may be of another kind.
        for (id, version) in [
            ("deepin", "23"),
            ("debian", "11"),
            ("fedora", "43"),
            ("arch", "3"),
        ] {
            not_taken(id, version, NOT_THIS_RELEASE, SUPPORTED);
        }
    }

    /// The files are still there, whatever the refusal: but one that has an answer to
    /// give says so itself.
    #[test]
    fn a_refusal_says_what_can_still_be_done() {
        // autorewritten
        let way_on = ".  The files in the backup can still be restored: mount an empty file \
                      system, and give its mount point to `bko-mondo unpack --target DIR`";
        for (text, asks, more) in [
            ("it is odd", false, way_on),
            ("give --set root=/dev/vda3", false, ""),
            // The user may not know it.
            ("give --set os=ID:VERSION", true, way_on),
            ("--set root=/dev/vda3, --set os=ID:VERSION", true, way_on),
            ("--settle", false, way_on),
        ] {
            let why = Refusal::new("a_code", text);
            assert_eq!(asks_for_system(&why), asks, "{text}");
            let want = Refusal::new("a_code", format!("{text}{more}"));
            assert_eq!(with_way_on(why), want);
        }
    }

    // File systems.

    #[test]
    fn a_type_in_fstab_agrees_with_a_device_or_does_not() {
        // autorewritten
        for (fstab, content, agrees) in [
            ("ext4", "ext4", true),
            // Its driver mounts all three.
            ("ext4", "ext2", true),
            ("ext4", "ext3", true),
            ("ext3", "ext4", false),
            ("ext2", "ext4", false),
            ("auto", "xfs", true),
            ("msdos", "vfat", true),
            ("dos", "vfat", true),
            ("msdos", "msdos", false),
            ("dos", "ext4", false),
            ("vfat,ext4", "ext4", true),
            ("vfat,ext4", "vfat", true),
            ("vfat,ext4", "xfs", false),
            ("swap", "swap", true),
            ("xfs", "ext4", false),
            ("ext4", "xfs", false),
            ("vfat", "swap", false),
            ("", "xfs", false),
        ] {
            assert_eq!(type_agrees(fstab, content), agrees, "{fstab} {content}");
        }
    }

    #[test]
    fn a_file_system_that_cannot_be_made_is_refused_with_those_that_can() {
        // autorewritten
        for format in [
            "ext2", "ext3", "ext4", "xfs", "btrfs", "f2fs", "nilfs2", "vfat", "swap",
        ] {
            assert!(can_make(format), "{format}");
        }
        for format in ["zfs", "jfs", "ntfs", "ext", "", "ext4 "] {
            assert!(!can_make(format), "{format}");
        }
        assert_eq!(
            bad_format("/srv", "zfs"),
            Refusal::new(
                "zfs",
                "/srv is on ZFS, which `bko-mondo layout` can't make yet"
            )
        );
        assert_eq!(
            bad_format("/srv", "j\nfs"),
            Refusal::new(
                "fs_unsupported",
                "/srv has the file system j\\012fs, which isn't one of ext2, ext3, ext4, xfs, \
                 btrfs, f2fs, nilfs2, vfat and swap"
            )
        );
    }

    // The check.

    #[test]
    fn the_real_machines_are_taken() {
        assert_eq!(check(&deb()), Ok(Family::Debian));
        assert_eq!(check(&ubuefi()), Ok(Family::Debian));
        assert_eq!(check(&rlvm()), Ok(Family::RedHat));
    }

    /// Of two reasons the one that says more is given.  Here they are in that order:
    /// each one's code and how its text starts, and what it changes in a machine that has
    /// nothing wrong.
    #[test]
    fn the_reason_that_says_more_comes_first() {
        // autorewritten
        type Fault = (&'static str, fn(&mut Facts));
        const PARTIAL: &str =
            "partial_backup: the backup doesn't hold the whole system: /etc/fstab is missing";
        const LUKS: &str = "luks: a disk is encrypted (the backup has /crypto_keyfile.bin";
        let faults: [Fault; 13] = [
            ("os_unsupported: the system is Some OS; ", |f| {
                rename(f, "arch", "");
            }),
            (PARTIAL, |f| drop_names(f, "etc/fstab")),
            ("arch: the system isn't x86-64: ", not_x86),
            (
                "unreadable: a file is in the backup but can't be read: set 1",
                |f| {
                    f.mountlist = bad("set 1");
                },
            ),
            (
                "partition_image: /dev/vda5 was saved as a partition image",
                |f| {
                    row(f, "/dev/vda5 image ntfs 1000");
                },
            ),
            (
                "unreadable: a file is in the backup but can't be read: set 2",
                |f| {
                    (f.mdstat, f.raidtab) = (Found::Absent, bad("set 2"));
                },
            ),
            (
                "unreadable: a file is in the backup but can't be read: set 3",
                |f| {
                    (f.mdstat, f.mdadm) = (Found::Absent, bad("set 3"));
                },
            ),
            (
                "unreadable: a file is in the backup but can't be read: set 4",
                |f| {
                    f.fstab = bad("set 4");
                },
            ),
            (
                "unreadable: a file is in the backup but can't be read: set 5",
                |f| {
                    f.crypttab = bad("set 5");
                },
            ),
            (LUKS, |f| keep(f, "crypto_keyfile.bin")),
            (
                "not_understood: mountlist.txt, line 1 isn't understood",
                |f| {
                    add_rows(f, b"/dev/vda1 /x xfs xfs 9\n");
                },
            ),
            ("fs_unsupported: /srv has the file system jfs", |f| {
                row(f, "/dev/vda6 /srv jfs 10");
                below(f, "srv", 3);
            }),
            // The answer would be for nothing if there were another reason.
            (
                "os_unknown: the backup has no os-release that can be read",
                |f| {
                    f.os_release = Found::Absent;
                },
            ),
        ];
        let told = |f: &Facts| {
            let why = refusal(f);
            format!("{}: {}", why.code, why.text)
        };
        for (i, (first, fault)) in faults.iter().enumerate() {
            let why = told(&with(deb, fault));
            assert!(why.starts_with(first), "{why}");
            for (second, other) in &faults[i + 1..] {
                // In reverse, for the first to have the last word on what both change.
                let f = with(deb, |f| {
                    other(f);
                    fault(f);
                });
                // Encryption can be why something is missing.
                let sign = (*first, *second) == (PARTIAL, LUKS);
                let want = if sign { second } else { first };
                let why = told(&f);
                assert!(why.starts_with(want), "{first} and {second}: {why}");
            }
        }
    }

    #[test]
    fn a_backup_for_another_machine_than_x86_64_is_refused() {
        // autorewritten
        let arch = Refusal::new(
            "arch",
            "the system isn't x86-64: the backup has no ld-linux-x86-64.so.2",
        );
        assert_eq!(refusal(&with(deb, not_x86)), arch);
        // Such a machine can do without GRUB.
        let no_grub = |f: &mut Facts| {
            not_x86(f);
            drop_names(f, "boot/grub");
        };
        assert_eq!(refusal(&with(rlvm, no_grub)), arch);
        // But not without /var.
        refuses(rlvm, "partial_backup", "what is in /var is missing", |f| {
            not_x86(f);
            f.names.below.remove("var");
        });
        refuses(
            rlvm,
            "partial_backup",
            "GRUB's directory in /boot, what is in /var are missing",
            |f| {
                no_grub(f);
                f.names.below.remove("var");
            },
        );
    }

    #[test]
    fn the_loader_at_either_of_its_paths_is_enough() {
        // autorewritten
        for loader in [
            "usr/lib64/ld-linux-x86-64.so.2",
            "usr/lib/x86_64-linux-gnu/ld-linux-x86-64.so.2",
        ] {
            let f = with(deb, |f| {
                not_x86(f);
                keep(f, loader);
            });
            assert_eq!(check(&f), Ok(Family::Debian), "{loader}");
        }
    }

    #[test]
    fn a_partition_image_cannot_be_restored() {
        let f = with(deb, |f| {
            row(f, "/dev/vda5 image ntfs 1000");
            here(&mut f.mountlist)[3].device = "/dev/v\nda5".into();
        });
        let want = "/dev/v\\012da5 was saved as a partition image (`-x`), which can't be restored";
        assert_eq!(refusal(&f), Refusal::new("partition_image", want));
    }

    #[test]
    fn a_bad_list_of_arrays_is_no_reason_where_the_kernel_has_one() {
        // autorewritten
        type Change = fn(&mut Facts, Found<Vec<String>>);
        let changes: [Change; 2] = [|f, list| f.mdadm = list, |f, list| f.raidtab = list];
        for change in changes {
            for (list, code) in [
                (odd("mdadm.conf", 7), "not_understood"),
                (bad("set 3"), "unreadable"),
            ] {
                let mut f = with(deb, |f| change(f, list));
                assert_eq!(check(&f), Ok(Family::Debian));
                f.mdstat = Found::Here(vec!["md0".into()]);
                assert_eq!(refusal(&f).code, "md");
                for none in [Found::Absent, bad("the log")] {
                    f.mdstat = none;
                    assert_eq!(refusal(&f).code, code);
                }
            }
        }
    }

    #[test]
    fn there_is_no_layout_without_a_mountlist() {
        // autorewritten
        let none = Refusal::new(
            "unreadable",
            "the backup's records have no mountlist.txt with anything in it",
        );
        for list in [Found::Absent, Found::Here(Vec::new())] {
            let f = with(deb, |f| f.mountlist = list);
            assert_eq!(mountlist(&f), Err(none.clone()));
            assert_eq!(refusal(&f), none);
        }
        let f = with(deb, |f| f.mountlist = odd("mountlist.txt", 2));
        assert_eq!(mountlist(&f).unwrap_err().code, "not_understood");
        let f = deb();
        assert_eq!(mountlist(&f).unwrap(), f.mountlist.here().unwrap());
    }

    /// The rows that can't be used, as Mindi writes them.
    #[test]
    fn a_row_that_is_not_understood_is_quoted() {
        // autorewritten
        for (text, want) in [
            (
                &b"/dev/vda1 / ext4 9 x\n/dev/vda3 /srv xfs xfs 9\nx    \n"[..],
                "mountlist.txt, line 2 isn't understood: /dev/vda3 /srv xfs xfs 9",
            ),
            // The log has these two, so fdisk had their sizes.
            (
                b"/dev/vda1 / ext4 -1 x\n",
                "mountlist.txt, line 1 isn't understood: /dev/vda1 / ext4 -1 x",
            ),
            (
                b"/dev/vdb / ext4 -1 x\n",
                "mountlist.txt, line 1 isn't understood: /dev/vdb / ext4 -1 x",
            ),
        ] {
            let f = with(deb, |f| rows(f, text));
            assert_eq!(refusal(&f), Refusal::new("not_understood", want));
        }
        // It has a size, whatever the log's list of disks is.
        let f = with(
            || no_log(deb()),
            |f| rows(f, b"/dev/vda3 /srv xfs xfs 9\nx    \n"),
        );
        assert_eq!(
            refusal(&f).text,
            "mountlist.txt, line 1 isn't understood: /dev/vda3 /srv xfs xfs 9"
        );
    }

    /// Whether it was fdisk or the disk that was missing, only the log tells.
    #[test]
    fn a_row_without_a_size_says_what_was_missing() {
        // autorewritten
        let no_size = |f: &Facts, start: &str, help: &str| {
            let want = format!(
                "{start}.  bko-mondo doesn't make a size up.  If the old machine still runs: \
                 {help}, and make a new backup"
            );
            assert_eq!(refusal(f), Refusal::new("not_understood", want));
        };
        no_size(
            &with(deb, |f| {
                rows(f, b"/dev/vda3 / ext4 9 x\n/dev/sdb1 /srv ext4 -1 x\n");
            }),
            "mountlist.txt, line 2 has no size for /dev/sdb1, only -1.  Probably the disk wasn't \
             there during the backup: the log's list of disks doesn't have it, and with `nofail` \
             in /etc/fstab a system starts without a disk",
            "connect the disk, or take its line out of /etc/fstab",
        );
        no_size(
            &with(|| no_log(deb()), |f| rows(f, b"/dev/vda3 / ext4 -1 x\n")),
            "mountlist.txt, line 1 has no size for /dev/vda3, only -1.  Either fdisk wasn't \
             installed on the old machine, which Mindi asks for the sizes, or the disk wasn't \
             there during the backup, as can be with `nofail` in /etc/fstab",
            "install fdisk there, and connect the disk or take its line out of /etc/fstab",
        );
        no_size(
            &with(deb, |f| {
                f.fdisk = Found::Here(Vec::new());
                rows(f, b"/dev/vda3 / ext4 -1 x\n");
                here(&mut f.mountlist)[0].device = "/dev/v\nda3".into();
            }),
            "mountlist.txt, line 1 has no size for /dev/v\\012da3, only -1.  Probably fdisk wasn't \
             installed on the old machine: Mindi asks it for the sizes, and the log has nothing \
             from it",
            "install fdisk there",
        );
    }

    /// Mondo 3.2.2's records of elementary8 without the package fdisk: its mountlist,
    /// and the end of the log's fdisk section, which has nothing in it.
    #[test]
    fn a_backup_without_fdisk_says_what_was_missing() {
        // autorewritten
        let mut b = fixture::load("elementary8");
        let rows = "/dev/vda2 lvm lvm -1 cskqsN-27ec-VLRe-3liv-pIYg-zplW-UXzkky\n\
                    /dev/data/root / ext4 lvm 2df5d9c1-0fdf-4058-a974-3eb0b3e48e1f\n\
                    /dev/vda1 /boot/efi vfat 284088 C82D-DD11\n\
                    /dev/data/swap swap swap lvm 5e560e42-23e4-4a9e-aa58-a046f997c8fb\n";
        let rows = Small::Bytes(rows.into());
        b.records.insert("tmp/mountlist.txt".into(), rows);
        let log = "Full fdisk info\n---------------\n----------------\nmv: cannot stat\n";
        b.log.fdisk = logfile::read(&mut log.as_bytes()).unwrap().fdisk;
        let why = with_way_on(refusal(&facts::read(&b)));
        assert_eq!(why.code, "not_understood");
        let want = "mountlist.txt, line 1 has no size for /dev/vda2, only -1.  Probably fdisk \
                    wasn't installed on the old machine: Mindi asks it for the sizes, and the log \
                    has nothing from it.  bko-mondo doesn't make a size up.  If the old machine \
                    still runs: install fdisk there, and make a new backup.  The files in the \
                    backup can still be restored: mount an empty file system, and give its mount \
                    point to `bko-mondo unpack --target DIR`";
        assert_eq!(why.text, want);
    }

    // The system's own refusals.

    #[test]
    fn a_system_that_nothing_names_is_asked_for() {
        // autorewritten
        refuses(deb, "os_unknown", "no os-release", |f| {
            f.os_release = Found::Absent;
        });
        refuses(deb, "os_unknown", "set 3", |f| f.os_release = bad("set 3"));
        refuses(deb, "os_unknown", "no ID", |f| {
            f.os_release = shell(&[("NAME", "x")]);
        });
        refuses(deb, "not_understood", "line 2", |f| {
            f.os_release = odd("/etc/os-release", 2);
        });
        let f = with(deb, |f| f.os_release = Found::Absent);
        assert!(asks_for_system(&system(&f).unwrap_err()));
        // What is missing says more, also where os-release is one of the missing files.
        refuses(deb, "partial_backup", "a kernel in /boot", |f| {
            f.os_release = bad("a link");
            drop_names(f, "boot/");
        });
    }

    #[test]
    fn a_system_is_called_by_its_own_name() {
        // autorewritten
        let named = |all: &[(&str, &str)], start: &str| {
            let f = with(deb, |f| f.os_release = shell(all));
            let text = system(&f).unwrap_err().text;
            assert!(text.starts_with(start), "{text}");
        };
        named(
            &[("ID", "plan9"), ("PRETTY_NAME", "Plan\n9")],
            "the system is Plan\\0129; ",
        );
        named(
            &[("ID", "plan9"), ("PRETTY_NAME", "")],
            "the system is plan9; ",
        );
        named(&[("ID", "plan9")], "the system is plan9; ");
    }

    /// They all have Debian's name in os-release.
    #[test]
    fn what_only_calls_itself_debian_is_told_by_its_files() {
        // autorewritten
        for (file, other) in MARKS {
            // These two bko-holt doesn't restore from any backup.
            let reason = if [BACKUP_SERVER, MAIL_GATEWAY].contains(&other) {
                format!("{NOT_HOLT}{SUPPORTED}")
            } else {
                NO_MONDO.into()
            };
            let mut f = with(deb, |f| keep(f, file));
            let calls = ", though it calls itself Debian GNU/Linux 12 (bookworm)";
            let want = format!("the system is {other}{calls}; {reason}");
            assert_eq!(refusal(&f), Refusal::new("os_unsupported", want));
            // The user's answer isn't what it calls itself.
            f.os_set = Some(system::Set {
                answer: "debian:12".into(),
                keys: Vec::new(),
                why: String::new(),
            });
            let want = Refusal::new("os_unsupported", format!("the system is {other}; {reason}"));
            assert_eq!(refusal(&f), want);
            // And no answer would be true.
            (f.os_set, f.os_release) = (None, Found::Absent);
            assert_eq!(refusal(&f), want);
        }
        // Proxmox VE with a Backup Server on it.
        refuses(deb, "os_unsupported", "is Proxmox VE, though", |f| {
            keep(f, "usr/bin/pveversion usr/sbin/proxmox-backup-manager");
        });
        // A Debian that only sends its backups to one, and one that had it.
        let client = "usr/bin/proxmox-backup-client \
                      var/lib/dpkg/info/proxmox-backup-client.md5sums \
                      var/lib/dpkg/info/proxmox-backup-client.list \
                      var/lib/dpkg/info/proxmox-backup-server.list";
        assert_eq!(check(&with(deb, |f| keep(f, client))), Ok(Family::Debian));
    }

    #[test]
    fn an_image_based_edition_is_told_by_its_ostree() {
        // autorewritten
        let ostree = "its edition is image-based (it has /ostree), and that can't be restored \
                      from a Mondo backup";
        let supported = format!("{ostree}{SUPPORTED}");
        for (id, version, reason) in [
            // Kinoite says it is Fedora 44, or 45.
            ("fedora", "44", NO_MONDO),
            ("fedora", "45", NO_MONDO),
            // bko-holt knows no such edition of the others.
            ("nobara", "44", &supported),
            ("ultramarine", "45", &supported),
            ("rocky", "10.3", &supported),
        ] {
            for file in ["ostree", "ostree/repo"] {
                let mut f = with(rlvm, |f| rename(f, id, version));
                assert_eq!(check(&f), Ok(Family::RedHat));
                keep(&mut f, file);
                let want = format!("the system is Some OS; {reason}");
                assert_eq!(refusal(&f), Refusal::new("os_unsupported", want));
            }
        }
        // No answer to the question which system it is would be true.
        let f = with(rlvm, |f| {
            f.os_release = Found::Absent;
            keep(f, "ostree");
        });
        let want = format!("it can't be told what system this is, but {ostree}");
        assert_eq!(refusal(&f), Refusal::new("os_unsupported", want));
        // Only a program with such a name, or a file of its.
        let f = with(rlvm, |f| keep(f, "ostree-1 usr/bin/ostree etc/ostree/x"));
        assert_eq!(check(&f), Ok(Family::RedHat));
    }

    // The whole system.

    #[test]
    fn what_is_missing_is_named() {
        // autorewritten
        type Change = (&'static str, fn(&mut Facts));
        assert_eq!(GRUB_DIR, "GRUB's directory in /boot");
        for base in [deb, ubuefi, rlvm] {
            assert_eq!(missing(&base()), Ok(Vec::new()));
            assert_eq!(whole(&base()), Ok(()));
        }
        let changes: [Change; 7] = [
            ("/etc/fstab", |f| drop_names(f, "etc/fstab")),
            ("a kernel in /boot with its modules", |f| {
                drop_names(f, "boot/vmlinuz");
            }),
            (GRUB_DIR, |f| drop_names(f, "boot/grub")),
            ("what is in /usr", |f| {
                f.names.below.remove("usr");
            }),
            ("what is in /etc", |f| below(f, "etc", 0)),
            ("what is in /var", |f| {
                f.names.below.remove("var");
            }),
            ("the boot loader on the EFI system partition", |f| {
                f.esps.clear();
            }),
        ];
        for (what, change) in changes {
            assert_eq!(missing(&with(ubuefi, change)), Ok(vec![what]));
            refuses(ubuefi, "partial_backup", what, change);
        }
        let none = with(ubuefi, |f| {
            for (_, change) in changes {
                change(f);
            }
        });
        assert_eq!(missing(&none), Ok(changes.map(|(what, _)| what).into()));
        // One file is enough of a directory.
        assert_eq!(missing(&with(deb, |f| below(f, "var", 1))), Ok(Vec::new()));
    }

    /// Another loader than GRUB 2 has a refusal of its own.
    #[test]
    fn any_loader_in_boot_will_do_at_first() {
        // autorewritten
        for (names, is) in [
            ("boot/grub/grub.cfg", true),
            ("boot/grub2/grub.cfg", true),
            ("boot/grub/menu.lst", true),
            ("boot/syslinux", true),
            ("boot/grub boot/grub2 boot/grub2/fonts", false),
            ("boot/syslinux.old usr/boot/grub/grub.cfg", false),
        ] {
            let f = with(deb, |f| {
                drop_names(f, "boot/grub");
                keep(f, names);
            });
            let want = if is { vec![] } else { vec![GRUB_DIR] };
            assert_eq!(missing(&f), Ok(want), "{names}");
        }
    }

    #[test]
    fn a_loader_on_the_esp_is_needed_for_uefi_alone() {
        // autorewritten
        // 3.2.2 can write `EFI` too.
        for (boot_type, uefi) in [
            (Some("UEFI"), true),
            (Some("EFI"), true),
            (Some("BIOS"), false),
            (Some("uefi"), false),
            (Some(""), false),
            (None, false),
        ] {
            assert_eq!(is_uefi(boot_type), uefi, "{boot_type:?}");
            let mut f = with(ubuefi, |f| {
                here(&mut f.config).boot_type = boot_type.map(Into::into);
            });
            assert_eq!(missing(&f), Ok(Vec::new()));
            // Any name in FAT can be in capitals.
            for (file, loads) in [
                ("EFI/BOOT/BOOTX64.EFI", true),
                ("EFI/debian/grubx64.efi", true),
                ("EFI/ubuntu/grub.cfg", false),
                ("EFI/ubuntu/shimefi", false),
            ] {
                f.esps[0].files = vec![plain("EFI/ubuntu/BOOTX64.CSV"), plain(file)];
                let lacks = missing(&f).unwrap().len();
                assert_eq!(lacks, usize::from(uefi && !loads), "{boot_type:?} {file}");
            }
        }
        // It can be on any of several.
        let f = with(ubuefi, |f| {
            let second = f.esps[0].clone();
            f.esps[0].files.clear();
            f.esps.push(second);
        });
        assert_eq!(missing(&f), Ok(Vec::new()));
        let f = with(ubuefi, |f| (f.config, f.esps) = (Found::Absent, vec![]));
        assert_eq!(missing(&f), Ok(Vec::new()));
        // It can't be told.
        let f = with(ubuefi, |f| f.config = bad("set 3"));
        assert_eq!(missing(&f).unwrap_err().code, "unreadable");
        assert_eq!(whole(&f).unwrap_err().code, "unreadable");
    }

    #[test]
    fn a_partial_backup_says_how_it_was_made() {
        // autorewritten
        // The include paths, the list of files, the exclude paths; an empty one wasn't given.
        for (include, own_list, exclude, made) in [
            ("", "", "", ""),
            // `/` is no part.
            ("/", "", "", ""),
            ("|/|", "", "|", ""),
            ("|/etc|/usr", "", "", "-I /etc /usr"),
            ("/", "", "|/mnt/work", "-E /mnt/work"),
            ("/etc|/usr", "", "/srv|/x", "-I /etc /usr and -E /srv /x"),
            // The log calls the list's name an include path too.
            ("/root/l", "/root/l", "", "-J /root/l"),
            ("/etc", "/root/l", "/srv", "-J /root/l and -E /srv"),
            ("/a\nb", "", "", "-I /a\\012b"),
        ] {
            let given = |v: &str| Some(v.to_string()).filter(|v| !v.is_empty());
            let f = with(deb, |f| {
                f.include = given(include);
                f.own_list = given(own_list);
                f.exclude = given(exclude);
                drop_names(f, "etc/fstab");
            });
            let mut want = "the backup doesn't hold the whole system: /etc/fstab is missing".into();
            if !made.is_empty() {
                want = format!("{want} (it was made with {made})");
            }
            assert_eq!(whole(&f), Err(Refusal::new("partial_backup", want)));
        }
        let f = with(deb, |f| {
            drop_names(f, "boot/");
            f.names.below.remove("var");
        });
        let want = "the backup doesn't hold the whole system: a kernel in /boot with its modules, \
                    GRUB's directory in /boot, what is in /var are missing (it was made with -E \
                    /mnt/work)";
        assert_eq!(refusal(&f), Refusal::new("partial_backup", want));
    }

    /// The disks of a Proxmox: nothing of them is in fstab.
    #[test]
    fn a_partial_backup_is_looked_through_for_another_reason_first() {
        // autorewritten
        let on = |f: &mut Facts, fs: &str| {
            for m in here(&mut f.mounts).iter_mut().filter(|m| m.target == "/") {
                (m.source, m.fstype) = ("rpool/ROOT/pve-1".into(), fs.into());
            }
        };
        let no_esp = || with(ubuefi, |f| f.esps.clear());
        let mut f = no_esp();
        assert_eq!(refusal(&f).code, "partial_backup");
        on(&mut f, "zfs");
        assert_eq!(refusal(&f).code, "zfs");
        // This one can be made, but nothing names it.
        on(&mut f, "btrfs");
        assert_eq!(refusal(&f).code, "partial_backup");
        let mut f = no_esp();
        f.mdstat = Found::Here(vec!["md0".into()]);
        assert_eq!(refusal(&f).code, "md");
        f.crypttab = Found::Here(vec!["root".into()]);
        assert_eq!(refusal(&f).code, "luks");
        // Also where nothing says what system it is.
        f.os_release = Found::Absent;
        assert_eq!(refusal(&f).code, "luks");
    }

    // Command lines and files.

    #[test]
    fn every_command_line_is_found_and_where_it_is_from() {
        // autorewritten
        let grub = |line: &str| {
            Found::Here(GrubFacts {
                cmdline: cmdline(line),
                ..GrubFacts::default()
            })
        };
        let f = Facts {
            cmdline: Found::Here(cmdline("root=/dev/vda1 a")),
            kernel_cmdline: Found::Here(cmdline("b")),
            grub_cfg: [
                ("/boot/grub/grub.cfg".into(), grub("c")),
                ("boot/grub2/grub.cfg".into(), grub("d")),
                ("empty".into(), grub("")),
            ]
            .into(),
            loader_entries: [
                ("1.conf".into(), grub("e")),
                ("2.conf".into(), bad("set 3")),
                ("3.conf".into(), grub("f")),
            ]
            .into(),
            default_grub: shell(&[
                ("GRUB_CMDLINE_LINUX_DEFAULT", "h"),
                ("GRUB_CMDLINE_LINUX", "g=\"1\""),
                ("GRUB_DISTRIBUTOR", "x"),
            ]),
            grub_drop_ins: [
                ("a.cfg".into(), shell(&[("GRUB_CMDLINE_LINUX", " ")])),
                ("b.cfg".into(), shell(&[("GRUB_CMDLINE_LINUX", "i")])),
            ]
            .into(),
            ..Facts::default()
        };
        let all = command_lines(&f).into_iter();
        let all: Vec<_> = all.map(|(from, line)| (from, line.into_owned())).collect();
        let want = [
            ("the kernel command line", "root=/dev/vda1 a"),
            ("/etc/kernel/cmdline", "b"),
            ("/boot/grub/grub.cfg", "c"),
            ("/boot/grub2/grub.cfg", "d"),
            ("/boot/loader/entries/1.conf", "e"),
            ("/boot/loader/entries/3.conf", "f"),
            ("GRUB_CMDLINE_LINUX in /etc/default/grub", "g=1"),
            ("GRUB_CMDLINE_LINUX_DEFAULT in /etc/default/grub", "h"),
            ("GRUB_CMDLINE_LINUX in /etc/default/grub.d/b.cfg", "i"),
        ];
        assert_eq!(all, want.map(|(from, line)| (from.into(), cmdline(line))));
        assert_eq!(command_lines(&Facts::default()), []);
    }

    #[test]
    fn a_setting_of_grub_is_cut_into_words() {
        // autorewritten
        let some = |v: &str| Some(v.to_string());
        assert_eq!(
            words(" quiet  root=UUID=1\tx=\"a\" y= \"z\" "),
            [
                ("quiet".into(), None),
                ("root".into(), some("UUID=1")),
                ("x".into(), some("a")),
                ("y".into(), some("")),
                ("\"z\"".into(), None),
            ]
        );
        assert_eq!(words(" "), []);
    }

    #[test]
    fn what_the_system_or_the_backup_has_must_come_back() {
        // autorewritten
        let paths = [
            ("/boot/efi", "boot/efi"),
            ("//a/", "a/"),
            ("a", "a"),
            ("/", ""),
        ];
        for (path, is) in paths {
            assert_eq!(slashless(path), is);
        }
        let f = with(deb, |f| {
            below(f, "srv", 1);
            below(f, "mnt/empty", 0);
            below(f, "swap", 5);
        });
        let files = [("/", 40), ("/boot", 320), ("/srv", 1), ("/x", 0)];
        for (mount, files) in files {
            assert_eq!(files_at(&f, mount), files, "{mount}");
        }
        for mount in ["/", "/boot", "/boot/efi", "/efi", "/usr", "/var", "/etc"] {
            assert!(system_dir(mount), "{mount}");
            assert!(needed(&Facts::default(), mount), "{mount}");
        }
        for (mount, is) in [
            ("/srv", true),
            ("/mnt/empty", false),
            ("/x", false),
            // No mount point, though there is a directory of that name.
            ("swap", false),
        ] {
            assert!(!system_dir(mount), "{mount}");
            assert_eq!(needed(&f, mount), is, "{mount}");
        }
    }

    // What `signs` finds, as `check` has it.

    #[test]
    fn raid_and_what_is_like_it_is_refused() {
        // autorewritten
        refuses(deb, "md", "md0", |f| {
            f.mdstat = Found::Here(vec!["md0".into()]);
        });
        refuses(deb, "md", "md/x", |f| {
            f.mdadm = Found::Here(vec!["/dev/md/x".into()]);
        });
        refuses(deb, "md", "md1", |f| {
            f.raidtab = Found::Here(vec!["raiddev /dev/md1".into()]);
        });
        refuses(deb, "md", "/dev/vda5", |f| row(f, "/dev/vda5 raid raid 10"));
        // As Mindi writes it: RAID says more than that the row can't be used.
        refuses(deb, "md", "/dev/md0", |f| {
            rows(f, b"/dev/md0 lvm lvm -1 x\n");
        });
        // The mountlists of Mondo's own tests.
        refuses(deb, "md", "/dev/md1", |f| {
            let text = include_bytes!("../../tests/fixtures/mondo-test/mountlist-md.txt");
            rows(f, text);
        });
        refuses(deb, "multipath", "mpath1p1", |f| {
            let text = include_bytes!("../../tests/fixtures/mondo-test/mountlist-mpath.txt");
            rows(f, text);
        });
        refuses(deb, "multipath", "mpatha1", |f| {
            line(f, "/dev/mapper/mpatha1 /srv ext4 defaults");
        });
        refuses(deb, "dmraid", "isw_abc1", |f| {
            line(f, "/dev/mapper/isw_abc1 /srv ext4 defaults");
        });
    }

    #[test]
    fn encryption_is_refused() {
        // autorewritten
        refuses(deb, "luks", "sda3_crypt", |f| {
            f.crypttab = Found::Here(vec!["sda3_crypt".into()]);
        });
        refuses(deb, "luks", "/dev/mapper/secret", |f| {
            line(f, "/dev/mapper/secret /srv ext4 defaults");
        });
        refuses(rlvm, "luks", "rd.luks.uuid", |f| {
            word(f, "rd.luks.uuid", "luks-1");
        });
        refuses(deb, "luks", "cryptodisk", |f| module(f, "cryptodisk"));
        refuses(deb, "luks", "crypto_LUKS", |f| {
            row(f, "/dev/vda5 /x crypto_LUKS 10");
        });
    }

    #[test]
    fn a_file_system_that_cannot_be_made_is_refused() {
        // autorewritten
        refuses(deb, "zfs", "ZFS", |f| word(f, "root", "ZFS=rpool/ROOT"));
        refuses(deb, "zfs", "zpool.cache", |f| {
            f.names.kept.insert("etc/zfs/zpool.cache".into(), None);
        });
        refuses(deb, "fs_unsupported", "/srv has the file system jfs", |f| {
            row(f, "/dev/vda5 /srv jfs 10");
            below(f, "srv", 3);
        });
        refuses(
            rlvm,
            "fs_unsupported",
            "/boot has its log or its data on another device (logdev=/dev/vdb1)",
            |f| here(&mut f.fstab)[1].options = "defaults,logdev=/dev/vdb1".into(),
        );
        refuses(
            deb,
            "fs_unsupported",
            "/ has its log or its data on another device (journal_path=/dev/sdb1)",
            |f| here(&mut f.mounts)[0].options = "rw,journal_path=/dev/sdb1".into(),
        );
    }

    #[test]
    fn what_only_looks_like_encryption_or_another_file_system_is_no_reason() {
        // autorewritten
        let mut f = with(rlvm, |f| {
            word(f, "rd.luks", "0");
            // A data partition of another system that nothing was saved of.
            row(f, "/dev/vda9 /mnt/win ntfs 1000");
            line(f, "/dev/vda9 /mnt/win ntfs defaults");
        });
        assert_eq!(check(&f), Ok(Family::RedHat));
        // Its log is its own.
        line(&mut f, "/dev/vda9 /mnt/x xfs logdev=/dev/sdb1");
        assert_eq!(check(&f), Ok(Family::RedHat));
    }

    /// Mapped devices that aren't the system's: the backup is a plain one.
    #[test]
    fn a_mapped_device_beside_the_system_is_no_reason() {
        // autorewritten
        type Change = (&'static str, fn(&mut Facts));
        let changes: [Change; 14] = [
            // GNOME opens an encrypted stick below /run/media.
            ("a stick", |f| {
                mount(f, "/dev/mapper/luks-0a /run/media/ann/usb ext4 rw");
                here(&mut f.fdisk).push(no_table("/dev/mapper/luks-0a", 1 << 30));
            }),
            ("the disk for the ISOs", |f| {
                mount(f, "/dev/mapper/backup /mnt/iso ext4 rw");
                free(f, "/dev/mapper/backup", "/mnt/iso", 900, 10, 890);
            }),
            // fdisk lists them all.
            ("a file's partition", |f| {
                here(&mut f.fdisk).push(no_table("/dev/mapper/loop0p1", 1 << 20));
            }),
            ("Docker's", |f| {
                let name = "/dev/mapper/docker-252:3-1234-pool";
                here(&mut f.fdisk).push(no_table(name, 1 << 30));
            }),
            ("os-prober's", |f| {
                let name = "/dev/mapper/osprober-linux-vda3";
                here(&mut f.fdisk).push(no_table(name, 1 << 30));
            }),
            // The installer wrote it, and the group was removed since.
            ("a swap that is gone", |f| {
                f.resume = shell(&[("RESUME", "/dev/mapper/vg0-swap_1")]);
            }),
            ("a crypttab with comments only", |f| {
                f.crypttab = Found::Here(Vec::new());
            }),
            ("LUKS turned off", |f| {
                here(&mut f.cmdline).push(("rd.luks".into(), Some("no".into())));
            }),
            // Made for LUKS once, and in use as it is.
            ("an old type", |f| {
                vda(f).parts[2].kind = PartKind::Mbr(0xe8);
            }),
            // elementary OS and Mageia write it on every machine.
            ("a GRUB that may open disks", |f| {
                cryptodisk(f, "y");
                f.crypttab = Found::Here(Vec::new());
            }),
            ("the same without the log", |f| {
                cryptodisk(f, "y");
                f.crypttab = Found::Here(Vec::new());
                *f = no_log(std::mem::take(f));
            }),
            ("the same without crypttab", |f| {
                cryptodisk(f, "y");
                f.fdisk = Found::Absent;
            }),
            // The kernel has a thin pool's and a snapshot's own devices too.
            // fdisk leaves those out, and names every other.
            ("LVM's private devices", |f| {
                for n in 2..8 {
                    here(&mut f.partitions).push((format!("dm-{n}"), 4096));
                }
            }),
            ("a volume's link", |f| {
                let link = "/dev/disk/by-id/dm-uuid-LVM-Wfc2aK2Gx5e2kHigAz2J0lwgljcrypt0";
                line(f, &format!("{link} /mnt/x xfs noauto"));
            }),
        ];
        for (name, change) in changes {
            for base in [deb, rlvm] {
                let is = check(&with(base, change));
                assert!(is.is_ok(), "{name}: {is:?}");
            }
        }
        // The type, but not in use; and with files in the backup.
        refuses(deb, "luks", "/dev/vda4", |f| {
            let old = disk("/dev/vda", 0, TableKind::Dos, "", &["4 33552384 2000 e8"]);
            vda(f).parts.extend(old.parts);
        });
        refuses(deb, "luks", "/dev/mapper/backup", |f| {
            mount(f, "/dev/mapper/backup /mnt/iso ext4 rw");
            below(f, "mnt/iso", 3);
        });
    }

    /// It is a sign where nothing is left that would say what is encrypted.
    #[test]
    fn what_grub_may_open_counts_where_no_list_is_left() {
        // autorewritten
        let bare = || no_log(deb());
        let want = "a disk is most likely encrypted (GRUB_ENABLE_CRYPTODISK=y in \
                    /etc/default/grub, and the backup has neither /etc/crypttab nor the log's \
                    lists of mounts and disks";
        refuses(bare, "luks", want, |f| cryptodisk(f, "y"));
        assert!(check(&with(bare, |f| cryptodisk(f, "n"))).is_ok());
        // A file that is read after it.  Which has the last word nobody knows: it can
        // be in an `if` (signs.rs has the tests).
        let drop_in = |f: &mut Facts, value: &str| {
            f.grub_drop_ins = [("x.cfg".into(), shell(&[(CRYPTODISK, value)]))].into();
        };
        let from = "GRUB_ENABLE_CRYPTODISK=y in /etc/default/grub.d/x.cfg";
        refuses(bare, "luks", from, |f| drop_in(f, "y"));
        for (value, is_ok) in [("y", false), ("n", true)] {
            let f = with(bare, |f| {
                cryptodisk(f, value);
                drop_in(f, "n");
            });
            assert_eq!(check(&f).is_ok(), is_ok, "{value}");
        }
        // One of the lists alone isn't enough.
        refuses(deb, "luks", CRYPTODISK, |f| {
            cryptodisk(f, "y");
            f.mounts = Found::Absent;
        });
        refuses(deb, "luks", CRYPTODISK, |f| {
            cryptodisk(f, "y");
            (f.fdisk, f.partitions) = (Found::Absent, Found::Absent);
        });
        // What GRUB does open is a sign as ever.
        refuses(deb, "luks", "luks2", |f| {
            cryptodisk(f, "y");
            module(f, "luks2");
        });
    }

    /// Each is a sign by itself, with all the other sources sound.
    #[test]
    fn one_sign_of_encryption_is_enough() {
        // autorewritten
        type Change = (&'static str, fn(&mut Facts));
        let changes: [Change; 9] = [
            (
                "/dev/vda3 is encrypted (it is a crypt_uuid in /etc/lvm/devices/system.devices)",
                |f| {
                    f.lvm_devices = Found::Here(vec![facts::LvmDevice {
                        kind: "crypt_uuid".into(),
                        device: "/dev/vda3".into(),
                    }]);
                },
            ),
            (
                "/dev/mapper/secret in /etc/initramfs-tools/conf.d/resume is most likely",
                |f| f.resume = shell(&[("RESUME", "/dev/mapper/secret")]),
            ),
            (
                "/dev/mapper/secret as resume= in the kernel command line is most likely",
                |f| word(f, "resume", "/dev/mapper/secret"),
            ),
            ("/dev/mapper/secret in Mondo's log is most likely", |f| {
                f.excluded = vec![("/dev/mapper/secret".into(), "no such device".into())];
            }),
            // Without fdisk's list nobody says what dm-2 is.
            (
                "/dev/dm-2 is most likely encrypted (the log has more mapped devices than there \
                 are LVM volumes)",
                |f| {
                    f.fdisk = Found::Absent;
                    let known = f.lvm_backups.len() as u64 * 2;
                    for n in known..3 {
                        here(&mut f.partitions).push((format!("dm-{n}"), 4096));
                    }
                },
            ),
            (
                "/dev/disk/by-id/dm-name-secret at /srv is most likely encrypted (it is a mapped",
                |f| line(f, "/dev/disk/by-id/dm-name-secret /srv ext4 defaults"),
            ),
            (
                "/dev/disk/by-id/dm-name-sda3_crypt at /srv is encrypted (by its name)",
                |f| line(f, "/dev/disk/by-id/dm-name-sda3_crypt /srv ext4 defaults"),
            ),
            (
                "/dev/disk/by-id/dm-uuid-CRYPT-LUKS2-0a1b-secret at /srv is encrypted (by its",
                |f| {
                    let link = "/dev/disk/by-id/dm-uuid-CRYPT-LUKS2-0a1b-secret";
                    line(f, &format!("{link} /srv ext4 defaults"));
                },
            ),
            (
                "/dev/disk/by-id/dm-uuid-other at /srv is most likely encrypted (it is a mapped",
                |f| line(f, "/dev/disk/by-id/dm-uuid-other /srv ext4 defaults"),
            ),
        ];
        for (text, change) in changes {
            for base in [deb, rlvm] {
                let why = refusal(&with(base, change));
                assert_eq!(why.code, "luks", "{}", why.text);
                assert!(why.text.starts_with(text), "{}", why.text);
            }
        }
    }

    /// Without `user_friendly_names` multipath calls a disk by its WWID.
    #[test]
    fn a_multipath_disk_can_have_any_of_three_names() {
        // autorewritten
        let naa = "3600a098038304437415d4b6a59676d43";
        let last = "3600a098038304437415d4b6a59676d4b";
        for (name, is) in [
            ("mpatha", true),
            ("mpathap2", true),
            (naa, true),
            (&format!("{naa}p1"), true),
            (&format!("{naa}-part1"), true),
            (&format!("{last}1"), true),
            ("35000c500a1b2c3d4", true),
            ("35000c500a1b2c3d4_part3", true),
            ("20017380006c00033", true),
            ("eui.0025385b71b0c8f2p2", true),
            ("nvme.1af4-6465-51454d55-00000001", true),
            // What only begins like one, or is no number.
            ("3600a0980383044", false),
            (&format!("{naa}-secret"), false),
            (&format!("{naa}4567"), false),
            ("3600a09803830443741zd4b6a59676d43", false),
            ("nvme0n1p3_secret", false),
            ("secret", false),
        ] {
            let code = if is { "multipath" } else { "luks" };
            refuses(deb, code, name, |f| {
                line(f, &format!("/dev/mapper/{name} /srv ext4 defaults"));
            });
        }
        for (id, code) in [
            ("mpath-3600a098038304437415d4b6a59676d43", "multipath"),
            ("part1-mpath-3600a098038304437415d4b6a59676d43", "multipath"),
            ("DMRAID-isw_abc_Volume0", "dmraid"),
        ] {
            refuses(deb, code, id, |f| {
                line(
                    f,
                    &format!("/dev/disk/by-id/dm-uuid-{id} /srv ext4 defaults"),
                );
            });
        }
    }

    /// The files that open a disk by themselves.
    #[test]
    fn a_key_in_the_backup_is_a_sign() {
        // autorewritten
        for name in [
            "etc/cryptsetup-keys.d/root.key",
            "crypto_keyfile.bin",
            "boot/crypto_keyfile.bin",
            "etc/initramfs-tools/conf.d/cryptroot",
        ] {
            let text = format!("the backup has /{name}");
            refuses(deb, "luks", &text, |f| keep(f, name));
        }
        // The package brings the directory.
        let f = with(deb, |f| {
            keep(f, "etc/cryptsetup-keys.d");
            keep(f, "etc/cryptsetup-initramfs/conf-hook");
        });
        assert_eq!(check(&f), Ok(Family::Debian));
    }
}
