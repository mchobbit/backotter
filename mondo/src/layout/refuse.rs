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
    let mut rows: Vec<_> = grade::matrix().filter(|r| r.id == id).collect();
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
    use super::super::testing::{
        bad, below, deb, disk, free, here, keep, line, mount, no_log, no_table, rlvm, row, shell,
        ubuefi, vda,
    };
    use super::super::{Bad, NotUnderstood, Small, facts, logfile};
    use super::*;

    #[test]
    fn every_system_is_one_holt_restores() {
        let holt = include_str!("../../../holt/src/osrel.rs");
        for (id, version, _, name) in SYSTEMS {
            let row = format!("    (\"{id}\", \"{version}\", \"");
            assert!(holt.contains(&row), "{name}");
        }
    }

    fn named(id: &str, version: &str) -> Refusal {
        let mut f = deb();
        f.os_release = shell(&[
            ("ID", id),
            ("VERSION_ID", version),
            ("PRETTY_NAME", "Some OS"),
        ]);
        check(&f).unwrap_err()
    }

    #[test]
    fn what_mondo_cannot_back_up_is_refused_as_that() {
        let want = "the system is Some OS; bko-holt can restore it from a BackOtter backup, but \
                    Mondo Rescue can't back up systems of this kind, so this backup can't be \
                    complete";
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
            let why = named(id, version);
            assert_eq!(
                (why.code, why.text.as_str()),
                ("os_unsupported", want),
                "{id}"
            );
        }
        for id in OTHERS {
            let why = named(id, "15");
            assert_eq!(why.code, "os_unsupported", "{id}");
            let want = "the system is Some OS; bko-holt can restore it from a BackOtter backup, \
                        but Mondo Rescue is for Linux alone, so this backup can't be complete";
            assert_eq!(why.text, want, "{id}");
        }
        // Not this release: it may be of another kind.
        for (id, version) in [("deepin", "23"), ("debian", "11"), ("fedora", "43")] {
            let old = named(id, version).text;
            let why = "; bko-holt can't restore this release of it.  Supported are Debian 12, ";
            assert!(old.contains(why), "{old}");
        }
        // Those that Mondo could have backed up are for later.
        for (id, version) in [
            ("arch", ""),
            ("void", ""),
            ("slackware", "15.0"),
            ("opensuse-tumbleweed", ""),
            ("linuxmint", "27"),
        ] {
            let text = named(id, version).text;
            let why = "; bko-holt can restore it, but not from a Mondo backup yet.  Supported are ";
            assert!(text.contains(why), "{text}");
        }
        assert!(
            named("plan9", "4")
                .text
                .contains("bko-holt can't restore it")
        );
        // Kinoite says it is Fedora 44, or 45.
        for version in ["44", "45"] {
            let mut f = rlvm();
            f.os_release = shell(&[
                ("ID", "fedora"),
                ("VERSION_ID", version),
                ("PRETTY_NAME", "Some OS"),
            ]);
            assert_eq!(check(&f), Ok(Family::RedHat));
            f.names.kept.insert("ostree".into(), Some(1));
            assert_eq!(check(&f).unwrap_err().text, want);
        }
        // bko-holt knows no such edition of the others.
        let mut f = rlvm();
        assert_eq!(check(&f), Ok(Family::RedHat));
        f.names.kept.insert("ostree/repo".into(), Some(1));
        let text = check(&f).unwrap_err().text;
        assert!(text.contains("image-based (it has /ostree)"), "{text}");
    }

    /// The disks of a Proxmox: nothing of them is in fstab.
    #[test]
    fn a_partial_backup_is_looked_through_for_another_reason_first() {
        let on = |f: &mut Facts, fs: &str| {
            for m in here(&mut f.mounts).iter_mut().filter(|m| m.target == "/") {
                (m.source, m.fstype) = ("rpool/ROOT/pve-1".into(), fs.into());
            }
        };
        let code = |f: &Facts| check(f).unwrap_err().code;
        let mut f = ubuefi();
        f.esps.clear();
        assert_eq!(code(&f), "partial_backup");
        on(&mut f, "zfs");
        assert_eq!(code(&f), "zfs");
        // This one can be made, but nothing names it.
        on(&mut f, "btrfs");
        assert_eq!(code(&f), "partial_backup");
        let mut f = ubuefi();
        f.esps.clear();
        f.mdstat = Found::Here(vec!["md0".into()]);
        assert_eq!(code(&f), "md");
        f.crypttab = Found::Here(vec!["root".into()]);
        assert_eq!(code(&f), "luks");
        // Also where nothing says what system it is.
        f.os_release = Found::Absent;
        assert_eq!(code(&f), "luks");
    }

    #[test]
    fn a_bad_list_of_arrays_is_no_reason_where_the_kernel_has_one() {
        let odd = || {
            Found::Bad(Bad::NotUnderstood(NotUnderstood {
                what: "mdadm.conf".into(),
                line: 7,
                text: "x\u{1}".into(),
            }))
        };
        for found in [odd(), bad("set 3")] {
            for change in [
                |f: &mut Facts, l| f.mdadm = l,
                |f: &mut Facts, l| f.raidtab = l,
            ] {
                let mut f = deb();
                change(&mut f, found.clone());
                assert_eq!(check(&f), Ok(Family::Debian));
                f.mdstat = Found::Here(vec!["md0".into()]);
                assert_eq!(check(&f).unwrap_err().code, "md");
                f.mdstat = Found::Absent;
                let why = check(&f).unwrap_err().code;
                assert!(["unreadable", "not_understood"].contains(&why), "{why}");
            }
        }
    }

    #[test]
    fn a_system_is_told_by_its_id_and_major_version() {
        let f = |id, v: &str, c| family(id, (!v.is_empty()).then_some(v), c);
        assert_eq!(f("debian", "12", None), Some(Family::Debian));
        assert_eq!(f("debian", "12.7", None), Some(Family::Debian));
        assert_eq!(f("rocky", "10.3", None), Some(Family::RedHat));
        assert_eq!(f("kali", "2026.4", None), Some(Family::Debian));
        assert_eq!(f("debian", "", Some("forky")), Some(Family::Debian));
        for (id, v, c) in [
            ("debian", "11", None),
            ("debian", "", None),
            ("debian", "", Some("sid")),
            ("rocky", "", Some("forky")),
            ("rocky", "9.4", None),
            ("ubuntu", "124", None),
            ("Debian", "12", None),
        ] {
            assert_eq!(f(id, v, c), None, "{id} {v}");
        }
    }

    #[test]
    fn a_type_in_fstab_agrees_with_a_device_or_does_not() {
        for (fstab, content) in [
            ("ext4", "ext4"),
            ("ext4", "ext2"),
            ("ext4", "ext3"),
            ("auto", "xfs"),
            ("msdos", "vfat"),
            ("dos", "vfat"),
            ("vfat,ext4", "ext4"),
            ("swap", "swap"),
        ] {
            assert!(type_agrees(fstab, content), "{fstab} {content}");
        }
        for (fstab, content) in [
            ("ext3", "ext4"),
            ("xfs", "ext4"),
            ("vfat", "swap"),
            ("", "xfs"),
        ] {
            assert!(!type_agrees(fstab, content), "{fstab} {content}");
        }
    }

    #[test]
    fn the_real_machines_are_taken() {
        assert_eq!(check(&deb()), Ok(Family::Debian));
        assert_eq!(check(&ubuefi()), Ok(Family::Debian));
        assert_eq!(check(&rlvm()), Ok(Family::RedHat));
    }

    /// They all have Debian's name in os-release.
    #[test]
    fn what_only_calls_itself_debian_is_told_by_its_files() {
        let with = |names: &str| {
            let mut f = deb();
            keep(&mut f, names);
            f
        };
        for (name, other) in MARKS {
            let why = check(&with(name)).unwrap_err();
            assert_eq!(why.code, "os_unsupported", "{name}");
            let start =
                format!("the system is {other}, though it calls itself Debian GNU/Linux 12");
            assert!(why.text.starts_with(&start), "{}", why.text);
            // These two bko-holt doesn't restore from any backup.
            let holt = why.text.contains("bko-holt can restore it");
            assert_eq!(
                holt,
                ![BACKUP_SERVER, MAIL_GATEWAY].contains(&other),
                "{name}"
            );
        }
        // Proxmox VE with a Backup Server on it.
        let both = with("usr/bin/pveversion usr/sbin/proxmox-backup-manager");
        assert!(
            check(&both)
                .unwrap_err()
                .text
                .contains("is Proxmox VE, though")
        );
        // A Debian that only sends its backups to one, and one that had it.
        let client = "usr/bin/proxmox-backup-client \
                      var/lib/dpkg/info/proxmox-backup-client.md5sums \
                      var/lib/dpkg/info/proxmox-backup-client.list \
                      var/lib/dpkg/info/proxmox-backup-server.list";
        assert_eq!(check(&with(client)), Ok(Family::Debian));
    }

    /// Each with what it changes in a real machine's facts.
    type Case = (&'static str, fn() -> Facts, fn(&mut Facts), &'static str);

    /// F with the mountlist TEXT.
    fn rows(f: &mut Facts, text: &[u8]) {
        f.mountlist = Found::Here(crate::layout::mountlist::parse(text).unwrap());
    }

    #[test]
    #[allow(clippy::too_many_lines)]
    fn what_this_version_cannot_restore_is_refused_by_its_own_code() {
        let cases: Vec<Case> = vec![
            (
                "os_unknown",
                deb,
                |f| f.os_release = Found::Absent,
                "no os-release",
            ),
            ("os_unknown", deb, |f| f.os_release = bad("set 3"), "set 3"),
            (
                "os_unknown",
                deb,
                |f| f.os_release = shell(&[("NAME", "x")]),
                "no ID",
            ),
            (
                "not_understood",
                deb,
                |f| {
                    f.os_release = Found::Bad(Bad::NotUnderstood(NotUnderstood {
                        what: "/etc/os-release".into(),
                        line: 2,
                        text: "?".into(),
                    }));
                },
                "line 2",
            ),
            (
                "os_unsupported",
                deb,
                |f| f.os_release = shell(&[("ID", "debian"), ("VERSION_ID", "11")]),
                "can't restore this release",
            ),
            (
                "os_unsupported",
                deb,
                |f| f.os_release = shell(&[("ID", "arch")]),
                "not from a Mondo backup yet",
            ),
            (
                "os_unsupported",
                rlvm,
                |f| {
                    f.names.kept.insert("ostree".into(), Some(1));
                },
                "image-based",
            ),
            (
                "arch",
                deb,
                |f| f.names.kept.retain(|n, _| !n.contains("ld-linux")),
                "x86-64",
            ),
            (
                "partial_backup",
                deb,
                |f| {
                    f.names.kept.retain(|n, _| !n.starts_with("boot/"));
                    f.names.below.remove("var");
                    f.include = Some("|/etc|/usr".into());
                },
                "a kernel in /boot with its modules, GRUB's directory in /boot, what is in /var are missing (it was \
                 made with -I /etc /usr and -E /mnt/work)",
            ),
            (
                "partial_backup",
                deb,
                |f| {
                    f.names.kept.remove("etc/fstab");
                    (f.include, f.own_list) = (Some("/root/l".into()), Some("/root/l".into()));
                    f.exclude = None;
                },
                "/etc/fstab is missing (it was made with -J /root/l)",
            ),
            // Partial says more than what one of the missing files stood for.
            (
                "partial_backup",
                deb,
                |f| {
                    f.names.kept.retain(|n, _| !n.starts_with("boot/"));
                    f.os_release = Found::Bad(Bad::Unreadable {
                        what: "/etc/os-release".into(),
                        why: "a link".into(),
                    });
                },
                "a kernel in /boot",
            ),
            (
                "partial_backup",
                rlvm,
                |f| {
                    f.names.kept.retain(|n, _| !n.contains("ld-linux"));
                    f.names.below.remove("var");
                },
                "what is in /var",
            ),
            (
                "arch",
                rlvm,
                |f| {
                    let grub = |n: &String| n.starts_with("boot/grub");
                    f.names
                        .kept
                        .retain(|n, _| !n.contains("ld-linux") && !grub(n));
                },
                "x86-64",
            ),
            (
                "partial_backup",
                ubuefi,
                |f| f.esps.clear(),
                "the boot loader on the EFI system partition",
            ),
            (
                "partial_backup",
                deb,
                |f| {
                    f.names.kept.remove("etc/fstab");
                },
                "/etc/fstab",
            ),
            (
                "partition_image",
                deb,
                |f| row(f, "/dev/vda5 image ntfs 1000"),
                "/dev/vda5",
            ),
            (
                "luks",
                deb,
                |f| f.crypttab = Found::Here(vec!["sda3_crypt".into()]),
                "sda3_crypt",
            ),
            ("unreadable", deb, |f| f.crypttab = bad("set 3"), "set 3"),
            (
                "luks",
                deb,
                |f| line(f, "/dev/mapper/secret /srv ext4 defaults"),
                "/dev/mapper/secret",
            ),
            (
                "luks",
                rlvm,
                |f| word(f, "rd.luks.uuid", "luks-1"),
                "rd.luks.uuid",
            ),
            ("luks", deb, |f| module(f, "cryptodisk"), "cryptodisk"),
            (
                "luks",
                deb,
                |f| row(f, "/dev/vda5 /x crypto_LUKS 10"),
                "crypto_LUKS",
            ),
            ("zfs", deb, |f| word(f, "root", "ZFS=rpool/ROOT"), "ZFS"),
            (
                "fs_unsupported",
                rlvm,
                |f| here(&mut f.fstab)[1].options = "defaults,logdev=/dev/vdb1".into(),
                "/boot has its log or its data on another device (logdev=/dev/vdb1)",
            ),
            (
                "fs_unsupported",
                deb,
                |f| here(&mut f.mounts)[0].options = "rw,journal_path=/dev/sdb1".into(),
                "/ has its log or its data on another device (journal_path=/dev/sdb1)",
            ),
            (
                "zfs",
                deb,
                |f| {
                    f.names.kept.insert("etc/zfs/zpool.cache".into(), None);
                },
                "zpool.cache",
            ),
            (
                "md",
                deb,
                |f| f.mdstat = Found::Here(vec!["md0".into()]),
                "md0",
            ),
            (
                "md",
                deb,
                |f| f.mdadm = Found::Here(vec!["/dev/md/x".into()]),
                "md/x",
            ),
            (
                "md",
                deb,
                |f| f.raidtab = Found::Here(vec!["raiddev /dev/md1".into()]),
                "md1",
            ),
            ("md", deb, |f| row(f, "/dev/vda5 raid raid 10"), "/dev/vda5"),
            (
                "unreadable",
                deb,
                |f| {
                    f.mdadm = bad("set 3");
                    f.mdstat = Found::Absent;
                },
                "set 3",
            ),
            // The mountlists of Mondo's own tests.
            (
                "md",
                deb,
                |f| {
                    rows(
                        f,
                        include_bytes!("../../tests/fixtures/mondo-test/mountlist-md.txt"),
                    );
                },
                "/dev/md1",
            ),
            (
                "multipath",
                deb,
                |f| {
                    rows(
                        f,
                        include_bytes!("../../tests/fixtures/mondo-test/mountlist-mpath.txt"),
                    );
                },
                "mpath1p1",
            ),
            // The rows that can't be used, as Mindi writes them.
            (
                "md",
                deb,
                |f| rows(f, b"/dev/md0 lvm lvm -1 x\n"),
                "/dev/md0",
            ),
            (
                "not_understood",
                deb,
                |f| {
                    rows(
                        f,
                        b"/dev/vda1 / ext4 9 x\n/dev/vda3 /srv xfs xfs 9\nx    \n",
                    );
                },
                "mountlist.txt, line 2 isn't understood: /dev/vda3 /srv xfs xfs 9",
            ),
            (
                "not_understood",
                deb,
                |f| rows(f, b"/dev/vda1 / ext4 -1 x\n"),
                "mountlist.txt, line 1 isn't understood: /dev/vda1 / ext4 -1 x",
            ),
            // No size, and fdisk was there: the disk wasn't.
            (
                "not_understood",
                deb,
                |f| rows(f, b"/dev/vda3 / ext4 9 x\n/dev/sdb1 /srv ext4 -1 x\n"),
                "mountlist.txt, line 2 has no size for /dev/sdb1, only -1.  Probably the disk \
                 wasn't there during the backup: the log's list of disks doesn't have it, and \
                 with `nofail` in /etc/fstab a system starts without a disk.  bko-mondo doesn't \
                 make a size up.  If the old machine still runs: connect the disk, or take its \
                 line out of /etc/fstab, and make a new backup",
            ),
            // Which of the two it was, only the log tells.
            (
                "not_understood",
                || no_log(deb()),
                |f| rows(f, b"/dev/vda3 / ext4 -1 x\n"),
                "mountlist.txt, line 1 has no size for /dev/vda3, only -1.  Either fdisk wasn't \
                 installed on the old machine, which Mindi asks for the sizes, or the disk wasn't \
                 there during the backup, as can be with `nofail` in /etc/fstab.  ",
            ),
            (
                "multipath",
                deb,
                |f| line(f, "/dev/mapper/mpatha1 /srv ext4 defaults"),
                "mpatha1",
            ),
            (
                "dmraid",
                deb,
                |f| line(f, "/dev/mapper/isw_abc1 /srv ext4 defaults"),
                "isw_abc1",
            ),
            (
                "unreadable",
                deb,
                |f| f.mountlist = Found::Here(vec![]),
                "no mountlist.txt",
            ),
            (
                "fs_unsupported",
                deb,
                |f| {
                    row(f, "/dev/vda5 /srv jfs 10");
                    f.names.below.insert("srv".into(), 3);
                },
                "/srv has the file system jfs",
            ),
        ];
        for (code, base, change, text) in cases {
            let mut f = base();
            change(&mut f);
            let why = check(&f).unwrap_err();
            assert_eq!(why.code, code, "{}", why.text);
            assert!(why.text.contains(text), "{}", why.text);
        }
    }

    fn word(f: &mut Facts, key: &str, value: &str) {
        if let Found::Here(c) = &mut f.cmdline {
            c.push((key.into(), Some(value.into())));
        }
    }

    fn module(f: &mut Facts, name: &str) {
        for g in f.grub_cfg.values_mut() {
            if let Found::Here(g) = g {
                g.modules.insert(name.into());
            }
        }
    }

    #[test]
    fn what_only_looks_like_encryption_or_another_file_system_is_no_reason() {
        let mut f = rlvm();
        word(&mut f, "rd.luks", "0");
        // A data partition of another system that nothing was saved of.
        row(&mut f, "/dev/vda9 /mnt/win ntfs 1000");
        line(&mut f, "/dev/vda9 /mnt/win ntfs defaults");
        assert_eq!(check(&f), Ok(Family::RedHat));
        // Its log is its own.
        line(&mut f, "/dev/vda9 /mnt/x xfs logdev=/dev/sdb1");
        assert_eq!(check(&f), Ok(Family::RedHat));
    }

    /// Mapped devices that aren't the system's: the backup is a plain one.
    #[test]
    fn a_mapped_device_beside_the_system_is_no_reason() {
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
                here(&mut f.default_grub).insert(CRYPTODISK.into(), "y".into());
                f.crypttab = Found::Here(Vec::new());
            }),
            ("the same without the log", |f| {
                here(&mut f.default_grub).insert(CRYPTODISK.into(), "y".into());
                f.crypttab = Found::Here(Vec::new());
                *f = no_log(std::mem::take(f));
            }),
            ("the same without crypttab", |f| {
                here(&mut f.default_grub).insert(CRYPTODISK.into(), "y".into());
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
                let mut f = base();
                change(&mut f);
                assert!(check(&f).is_ok(), "{name}: {:?}", check(&f));
            }
        }
        // The type, but not in use; and with files in the backup.
        let mut f = deb();
        vda(&mut f)
            .parts
            .extend(disk("/dev/vda", 0, TableKind::Dos, "", &["4 33552384 2000 e8"]).parts);
        assert_eq!(check(&f).unwrap_err().code, "luks");
        let mut f = deb();
        mount(&mut f, "/dev/mapper/backup /mnt/iso ext4 rw");
        below(&mut f, "mnt/iso", 3);
        assert_eq!(check(&f).unwrap_err().code, "luks");
    }

    const CRYPTODISK: &str = "GRUB_ENABLE_CRYPTODISK";

    /// It is a sign where nothing is left that would say what is encrypted.
    #[test]
    fn what_grub_may_open_counts_where_no_list_is_left() {
        let grub = |mut f: Facts, value: &str| {
            here(&mut f.default_grub).insert(CRYPTODISK.into(), value.into());
            f
        };
        let f = grub(no_log(deb()), "y");
        let why = check(&f).unwrap_err();
        assert_eq!(why.code, "luks");
        let want = "a disk is most likely encrypted (GRUB_ENABLE_CRYPTODISK=y in \
                    /etc/default/grub, and the backup has neither /etc/crypttab nor the log's \
                    lists of mounts and disks";
        assert!(why.text.starts_with(want), "{}", why.text);
        assert!(check(&grub(no_log(deb()), "n")).is_ok());
        // A file that is read after it.  Which has the last word nobody knows: it can
        // be in an `if` (signs.rs has the tests).
        let over = |value: &str| {
            let mut f = no_log(deb());
            f.grub_drop_ins = [("x.cfg".into(), shell(&[(CRYPTODISK, value)]))].into();
            f
        };
        let why = check(&over("y")).unwrap_err();
        assert_eq!(why.code, "luks");
        let from = "GRUB_ENABLE_CRYPTODISK=y in /etc/default/grub.d/x.cfg";
        assert!(why.text.contains(from), "{}", why.text);
        assert_eq!(check(&grub(over("n"), "y")).unwrap_err().code, "luks");
        assert!(check(&grub(over("n"), "n")).is_ok());
        // One of the lists alone isn't enough.
        let mut f = grub(deb(), "y");
        f.mounts = Found::Absent;
        assert_eq!(check(&f).unwrap_err().code, "luks");
        let mut f = grub(deb(), "y");
        (f.fdisk, f.partitions) = (Found::Absent, Found::Absent);
        assert_eq!(check(&f).unwrap_err().code, "luks");
        // What GRUB does open is a sign as ever.
        let mut f = grub(deb(), "y");
        module(&mut f, "luks2");
        assert_eq!(check(&f).unwrap_err().code, "luks");
    }

    /// Each is a sign by itself, with all the other sources sound.
    #[test]
    fn one_sign_of_encryption_is_enough() {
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
                let mut f = base();
                assert!(check(&f).is_ok());
                change(&mut f);
                let why = check(&f).map_or_else(|e| e, |_| panic!("{text}: not refused"));
                assert_eq!(why.code, "luks", "{}", why.text);
                assert!(why.text.starts_with(text), "{}", why.text);
            }
        }
    }

    /// Without `user_friendly_names` multipath calls a disk by its WWID.
    #[test]
    fn a_multipath_disk_can_have_any_of_three_names() {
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
            let mut f = deb();
            line(&mut f, &format!("/dev/mapper/{name} /srv ext4 defaults"));
            let why = check(&f).unwrap_err();
            let code = if is { "multipath" } else { "luks" };
            assert_eq!(why.code, code, "{name}: {}", why.text);
        }
        for (id, code) in [
            ("mpath-3600a098038304437415d4b6a59676d43", "multipath"),
            ("part1-mpath-3600a098038304437415d4b6a59676d43", "multipath"),
            ("DMRAID-isw_abc_Volume0", "dmraid"),
        ] {
            let mut f = deb();
            let link = format!("/dev/disk/by-id/dm-uuid-{id}");
            line(&mut f, &format!("{link} /srv ext4 defaults"));
            let why = check(&f).unwrap_err();
            assert_eq!(why.code, code, "{}", why.text);
        }
    }

    /// The files that open a disk by themselves.
    #[test]
    fn a_key_in_the_backup_is_a_sign() {
        for name in [
            "etc/cryptsetup-keys.d/root.key",
            "crypto_keyfile.bin",
            "boot/crypto_keyfile.bin",
            "etc/initramfs-tools/conf.d/cryptroot",
        ] {
            let mut f = deb();
            keep(&mut f, name);
            let why = check(&f).unwrap_err();
            assert_eq!(why.code, "luks", "{name}");
            let want = format!("the backup has /{name}");
            assert!(why.text.contains(&want), "{}", why.text);
        }
        // The package brings the directory.
        let mut f = deb();
        keep(
            &mut f,
            "etc/cryptsetup-keys.d etc/cryptsetup-initramfs/conf-hook",
        );
        assert_eq!(check(&f), Ok(Family::Debian));
    }

    /// Mondo 3.2.2's records of elementary8 without the package fdisk: its mountlist,
    /// and the end of the log's fdisk section, which has nothing in it.
    #[test]
    fn a_backup_without_fdisk_says_what_was_missing() {
        let mut b = fixture::load("elementary8");
        let rows = "/dev/vda2 lvm lvm -1 cskqsN-27ec-VLRe-3liv-pIYg-zplW-UXzkky\n\
                    /dev/data/root / ext4 lvm 2df5d9c1-0fdf-4058-a974-3eb0b3e48e1f\n\
                    /dev/vda1 /boot/efi vfat 284088 C82D-DD11\n\
                    /dev/data/swap swap swap lvm 5e560e42-23e4-4a9e-aa58-a046f997c8fb\n";
        let rows = Small::Bytes(rows.into());
        b.records.insert("tmp/mountlist.txt".into(), rows);
        let log = "Full fdisk info\n---------------\n----------------\nmv: cannot stat\n";
        b.log.fdisk = logfile::read(&mut log.as_bytes()).unwrap().fdisk;
        let why = with_way_on(check(&facts::read(&b)).unwrap_err());
        assert_eq!(why.code, "not_understood");
        let want = "mountlist.txt, line 1 has no size for /dev/vda2, only -1.  Probably fdisk \
                    wasn't installed on the old machine: Mindi asks it for the sizes, and the log \
                    has nothing from it.  bko-mondo doesn't make a size up.  If the old machine \
                    still runs: install fdisk there, and make a new backup.  The files in the \
                    backup can still be restored: mount an empty file system, and give its mount \
                    point to `bko-mondo unpack --target DIR`";
        assert_eq!(why.text, want);
    }
}
