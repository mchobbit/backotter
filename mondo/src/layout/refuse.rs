//! What the first version takes, and every "not in this version".

use super::conf::{Cmdline, Shell};
use super::facts::Facts;
use super::grubcfg::GrubFacts;
use super::mountlist::{MountRow, RowSize};
use super::{Bad, Found, boot, fs, grade, volumes};
use crate::entry::show;
use crate::report::Refusal;
use std::borrow::Cow;
use std::collections::BTreeSet;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Family {
    /// `/boot/grub`, usually initramfs-tools.
    Debian,
    /// `/boot/grub2`, dracut.
    RedHat,
}

/// `ID`, the first part of `VERSION_ID` (`*`: any), the family, the name.
/// Fewer than holt's own: many of its systems need what only a live one can
/// tell.  The tests hold each row to holt's table.
const SYSTEMS: [(&str, &str, Family, &str); 19] = [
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

/// Whether Mondo can make no backup of the system ID, MAJOR: `None` where
/// bko-holt doesn't restore it either.
fn hopeless(id: &str, major: &str) -> Option<bool> {
    let of_it = |r: &grade::Row| r.id == id && (r.major == major || r.major == "*");
    let mut rows = grade::matrix().filter(of_it).peekable();
    rows.peek()?;
    Some(rows.all(|r| r.mondo == "no"))
}

const NO_MONDO: &str = "bko-holt can restore it from a BackOtter backup, but Mondo Rescue can't \
                        back up systems of this kind, so this backup can't be complete";

/// What follows a refusal: the files are still there.
pub(super) const WAY_ON: &str =
    "The files in the backup can be restored by `bko-mondo unpack` into an empty directory";

/// The directories a system can't do without.  Each may be a file system of
/// its own, and then that one must come back.
pub(super) const SYSTEM_DIRS: [&str; 7] =
    ["/", "/boot", "/boot/efi", "/efi", "/usr", "/var", "/etc"];

/// The family of the system with os-release's `ID`, `VERSION_ID` and
/// `VERSION_CODENAME`, if it is one of `SYSTEMS`.
pub fn family(id: &str, version: Option<&str>, codename: Option<&str>) -> Option<Family> {
    row(id, version, codename).map(|r| r.2)
}

fn row(
    id: &str,
    version: Option<&str>,
    codename: Option<&str>,
) -> Option<&'static (&'static str, &'static str, Family, &'static str)> {
    let version = match version.unwrap_or("") {
        // In testing it has no VERSION_ID yet.
        "" if id == "debian" && codename == Some("forky") => "14",
        v => major(v),
    };
    let mut all = SYSTEMS.iter();
    all.find(|(i, v, ..)| *i == id && (*v == version || *v == "*"))
}

fn major(version: &str) -> &str {
    version.split('.').next().unwrap_or("")
}

/// ID and major version of the system, as `SYSTEMS` and the matrix have it.
/// `check` has made sure that it is there.
pub(super) fn known_as(facts: &Facts) -> (&'static str, &'static str) {
    let os = facts.os_release.here();
    let get = |k: &str| os.and_then(|os| os.get(k)).map(String::as_str);
    let get = |k| get(k).filter(|v| !v.is_empty());
    let row = row(
        get("ID").unwrap_or(""),
        get("VERSION_ID"),
        get("VERSION_CODENAME"),
    );
    row.map_or(("", ""), |r| (r.0, r.1))
}

/// Whether fstab's type for a device agrees with what is on it.
pub fn type_agrees(fstab: &str, content: &str) -> bool {
    fstab.split(',').any(|t| match t {
        "auto" => true,
        "msdos" | "dos" => content == "vfat",
        // Its driver mounts all three.
        "ext4" => matches!(content, "ext2" | "ext3" | "ext4"),
        t => t == content,
    })
}

/// Whether FORMAT, as the mountlist has it, is one that can be made.
pub(super) fn can_make(format: &str) -> bool {
    matches!(format, "ext2" | "ext3" | "ext4" | "xfs" | "vfat" | "swap")
}

/// Why WHAT, with the file system FORMAT, can't come back.
pub(super) fn bad_format(what: &str, format: &str) -> Refusal {
    let later = |code, name: &str| {
        Refusal::new(
            code,
            format!("{what} is on {name}, which `bko-mondo layout` can't make yet"),
        )
    };
    match format {
        "zfs" => later("zfs", "ZFS"),
        "btrfs" => later("btrfs", "btrfs"),
        _ => Refusal::new(
            "fs_unsupported",
            format!(
                "{what} has the file system {}, which isn't one of ext2, ext3, ext4, xfs, vfat \
                 and swap",
                show(format.as_bytes())
            ),
        ),
    }
}

/// Everything that can be refused before a disk is looked at.
///
/// # Errors
///
/// The first of the design's "Refusals" that holds.
pub fn check(facts: &Facts) -> Result<Family, Refusal> {
    let family = system(facts).or_else(|e| {
        // A backup of some directories can lack os-release too, or have
        // only the link to it: what is missing says more.
        if e.code == "os_unknown" {
            whole(facts)?;
        }
        Err(e)
    })?;
    let x86 = [
        "usr/lib64/ld-linux-x86-64.so.2",
        "usr/lib/x86_64-linux-gnu/ld-linux-x86-64.so.2",
    ];
    if !x86.iter().any(|l| facts.names.kept.contains_key(*l)) {
        // As above.  But a machine of another kind can do without GRUB.
        if missing(facts)?.iter().any(|m| *m != GRUB_DIR) {
            whole(facts)?;
        }
        return Err(Refusal::new(
            "arch",
            "the system isn't x86-64: the backup has no ld-linux-x86-64.so.2",
        ));
    }
    whole(facts)?;
    let rows = mountlist(facts)?;
    if let Some(r) = rows.iter().find(|r| r.mount == "image") {
        return Err(Refusal::new(
            "partition_image",
            format!(
                "{} was saved as a partition image (`-x`), which can't be restored",
                show(r.device.as_bytes())
            ),
        ));
    }
    // Each is as if it weren't there where the kernel itself says which
    // arrays there were.  `make::unread` tells of it.
    if facts.mdstat.here().is_none() {
        facts.raidtab.needed()?;
        facts.mdadm.needed()?;
    }
    facts.fstab.needed()?;
    // No other record says for certain that nothing was encrypted.
    facts.crypttab.needed()?;
    signs(facts)?;
    Seen::of(facts, rows).formats()?;
    Ok(family)
}

/// Encryption, ZFS, btrfs and RAID, by every source that can be read.
fn signs(facts: &Facts) -> Result<(), Refusal> {
    let seen = Seen::of(facts, facts.mountlist.here().map_or(&[], |r| r));
    seen.luks(facts.crypttab.here().map_or(&[], |c| c))?;
    seen.file_systems()?;
    let arrays = [&facts.raidtab, &facts.mdadm, &facts.mdstat];
    let mut arrays = arrays.into_iter().filter_map(Found::here);
    seen.md(arrays.find_map(|a| a.first()))?;
    seen.mapped()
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

fn system(facts: &Facts) -> Result<Family, Refusal> {
    let unknown = |why: &str| {
        Refusal::new(
            "os_unknown",
            format!(
                "the backup has no os-release that can be read, so it can't be told what system \
                 this is{why}"
            ),
        )
    };
    let os = match &facts.os_release {
        Found::Here(os) => os,
        Found::Absent => return Err(unknown("")),
        Found::Bad(Bad::Unreadable { why, .. }) => return Err(unknown(&format!(": {why}"))),
        Found::Bad(b) => return Err(b.clone().into()),
    };
    let get = |k: &str| os.get(k).map(String::as_str).filter(|v| !v.is_empty());
    let id = get("ID").ok_or_else(|| unknown(": it has no ID"))?;
    let version = get("VERSION_ID");
    let name = show(get("PRETTY_NAME").unwrap_or(id).as_bytes());
    let taken = SYSTEMS.map(|s| s.3).join(", ");
    let no = |why: &str| {
        Refusal::new(
            "os_unsupported",
            format!("the system is {name}; {why}.  Supported are {taken}"),
        )
    };
    let hopeless_one = || {
        let text = format!("the system is {name}; {NO_MONDO}");
        Refusal::new("os_unsupported", text)
    };
    let Some(family) = family(id, version, get("VERSION_CODENAME")) else {
        if hopeless(id, major(version.unwrap_or(""))) == Some(true) {
            return Err(hopeless_one());
        }
        let ours = SYSTEMS.iter().any(|s| s.0 == id);
        return Err(no(if !ours && grade::matrix().any(|r| r.id == id) {
            "bko-holt can restore some releases of it, but not from a Mondo backup yet"
        } else {
            "bko-holt can't restore it"
        }));
    };
    let ostree = |n: &String| n == "ostree" || n.starts_with("ostree/");
    if facts.names.kept.keys().any(ostree) {
        // Fedora's name, but Kinoite's or Silverblue's disks.
        return Err(hopeless_one());
    }
    Ok(family)
}

const GRUB_DIR: &str = "GRUB's directory in /boot";

/// What a whole system has and the backup hasn't.  Mondo writes a full,
/// ordinary mountlist into a backup of `/etc` alone, so only the names tell.
fn missing(facts: &Facts) -> Result<Vec<&'static str>, Refusal> {
    let names = &facts.names;
    let below = |d: &str| names.below.get(d).is_some_and(|n| *n > 0);
    let grub = |n: &String| n == "boot/grub/grub.cfg" || n == "boot/grub2/grub.cfg";
    let other = |n: &String| n.starts_with("boot/grub/") || n == "boot/syslinux";
    let mut missing: Vec<&str> = Vec::new();
    if !names.kept.contains_key("etc/fstab") {
        missing.push("/etc/fstab");
    }
    if boot::kernels(facts).is_empty() {
        missing.push("a kernel in /boot with its modules");
    }
    // Another loader than GRUB 2 is `loader`'s to say.
    if !names.kept.keys().any(|n| grub(n) || other(n)) {
        missing.push(GRUB_DIR);
    }
    for (dir, name) in [
        ("usr", "what is in /usr"),
        ("etc", "what is in /etc"),
        ("var", "what is in /var"),
    ] {
        if !below(dir) {
            missing.push(name);
        }
    }
    let config = facts.config.needed()?;
    let uefi = config.is_some_and(|c| is_uefi(c.boot_type.as_deref()));
    let loader = |p: &str| p.to_ascii_lowercase().ends_with(".efi");
    if uefi
        && !facts
            .esps
            .iter()
            .any(|e| e.files.iter().any(|f| loader(&f.path)))
    {
        missing.push("the boot loader on the EFI system partition");
    }
    Ok(missing)
}

fn whole(facts: &Facts) -> Result<(), Refusal> {
    let missing = missing(facts)?;
    if missing.is_empty() {
        return Ok(());
    }
    // On ZFS there may be no ESP in fstab, say: then that is the reason.
    signs(facts)?;
    let mut made = Vec::new();
    for (option, value) in [("-I", &facts.include), ("-E", &facts.exclude)] {
        // Mondo's own form is `|/etc|/srv`.
        let paths = value.iter().flat_map(|v| v.split('|'));
        let paths: Vec<_> = paths.filter(|p| !p.is_empty()).collect();
        if !paths.is_empty() {
            made.push(format!("{option} {}", show(paths.join(" ").as_bytes())));
        }
    }
    let made = if made.is_empty() {
        String::new()
    } else {
        format!(" (it was made with {})", made.join(" and "))
    };
    let are = if missing.len() == 1 { "is" } else { "are" };
    Err(Refusal::new(
        "partial_backup",
        format!(
            "the backup doesn't hold the whole system: {} {are} missing{made}",
            missing.join(", ")
        ),
    ))
}

/// 3.2.2 can write `EFI` too.
pub(super) fn is_uefi(boot_type: Option<&str>) -> bool {
    matches!(boot_type, Some("UEFI" | "EFI"))
}

/// Every command line the backup has, and where from.
pub(super) fn command_lines<'a>(facts: &'a Facts) -> Vec<(String, Cow<'a, Cmdline>)> {
    let mut all = Vec::new();
    let mut add = |what: String, c: Option<Cow<'a, Cmdline>>| {
        all.extend(c.filter(|c| !c.is_empty()).map(|c| (what, c)));
    };
    let of = |c| Found::here(c).map(Cow::Borrowed);
    add("the kernel command line".into(), of(&facts.cmdline));
    add("/etc/kernel/cmdline".into(), of(&facts.kernel_cmdline));
    for (path, g) in &facts.grub_cfg {
        add(
            format!("/{}", slashless(path)),
            g.here().map(|g| Cow::Borrowed(&g.cmdline)),
        );
    }
    for (name, g) in &facts.loader_entries {
        let what = format!("/boot/loader/entries/{name}");
        add(what, g.here().map(|g| Cow::Borrowed(&g.cmdline)));
    }
    let grub = facts.default_grub.here();
    let of = |key: &str| grub.and_then(|g: &Shell| g.get(key)).map(|v| words(v));
    for key in ["GRUB_CMDLINE_LINUX", "GRUB_CMDLINE_LINUX_DEFAULT"] {
        add(
            format!("{key} in /etc/default/grub"),
            of(key).map(Cow::Owned),
        );
    }
    all
}

pub(super) fn slashless(path: &str) -> &str {
    path.trim_start_matches('/')
}

/// The words of a value in `/etc/default/grub`.
fn words(value: &str) -> Cmdline {
    let word = |w: &str| match w.split_once('=') {
        Some((k, v)) => (k.to_string(), Some(v.trim_matches('"').to_string())),
        None => (w.to_string(), None),
    };
    value.split_whitespace().map(word).collect()
}

/// A device and what fstab, the mountlist or `mount` says is on it.
struct Use {
    /// `/dev/vda3`, or fstab's spec.
    device: String,
    mount: String,
    format: String,
    /// It is the system's, or the backup has files of it: it can't be left
    /// out.
    needed: bool,
    /// By fstab or the mountlist, not only by `mount`.
    recorded: bool,
}

struct Seen<'a> {
    facts: &'a Facts,
    uses: Vec<Use>,
}

impl<'a> Seen<'a> {
    fn of(facts: &'a Facts, rows: &[MountRow]) -> Self {
        let mut uses: Vec<Use> = Vec::new();
        let mut add = |recorded, device: &str, mount: &str, format: &str| {
            uses.push(Use {
                device: device.into(),
                mount: mount.into(),
                format: format.into(),
                needed: needed(facts, mount),
                recorded,
            });
        };
        for r in rows {
            add(true, &r.device, &r.mount, &r.format);
        }
        for l in facts.fstab.here().into_iter().flatten() {
            add(true, &l.spec, &l.file, &l.fstype);
        }
        for m in facts.mounts.here().into_iter().flatten() {
            add(false, &m.source, &m.target, &m.fstype);
        }
        Self { facts, uses }
    }

    fn modules(&self) -> impl Iterator<Item = &String> {
        let files = self.facts.grub_cfg.values().filter_map(Found::here);
        files.flat_map(|g: &GrubFacts| &g.modules)
    }

    fn module(&self, names: &[&str]) -> Option<&String> {
        self.modules().find(|m| names.contains(&m.as_str()))
    }

    fn word(&self, is: impl Fn(&str, Option<&str>) -> bool) -> Option<(String, String)> {
        command_lines(self.facts).into_iter().find_map(|(what, c)| {
            let w = c.iter().find(|(k, v)| is(k, v.as_deref()))?;
            Some((what, w.0.clone()))
        })
    }

    fn luks(&self, crypttab: &[String]) -> Result<(), Refusal> {
        let no = |what: &str, how: &str| {
            Err(Refusal::new(
                "luks",
                format!(
                    "{} is encrypted ({}).  The backup doesn't hold what is needed to make that \
                     again",
                    show(what.as_bytes()),
                    show(how.as_bytes())
                ),
            ))
        };
        if let Some(c) = crypttab.first() {
            return no(c, "it is in /etc/crypttab");
        }
        // `rd.luks=0` turns it off.
        let off = |v: Option<&str>| matches!(v, Some("0" | "no"));
        let luks = |k: &str, v: Option<&str>| {
            let is = k.starts_with("rd.luks") || k.starts_with("luks");
            (is && !off(v)) || matches!(k, "cryptdevice" | "cryptopts")
        };
        if let Some((what, word)) = self.word(luks) {
            return no("a disk", &format!("{word} in {what}"));
        }
        if let Some(u) = self.uses.iter().find(|u| u.format.starts_with("crypto_")) {
            return no(&u.device, &u.format);
        }
        let lvs = volumes::known(self.facts);
        let lvs: BTreeSet<String> = lvs
            .iter()
            .map(|(vg, lv)| volumes::dm_name(vg, lv))
            .collect();
        for u in self.uses.iter().filter(|u| u.recorded || u.needed) {
            let odd = |name: &str| !lvs.contains(name) && !multipath(name) && !dmraid(name);
            let name = u.device.strip_prefix("/dev/mapper/");
            if name.is_some_and(odd) {
                return no(&u.device, "it is no LVM volume");
            }
        }
        if let Some(m) = self.module(&["luks", "luks2", "cryptodisk"]) {
            return no("a disk", &format!("grub.cfg loads GRUB's module {m}"));
        }
        Ok(())
    }

    fn file_systems(&self) -> Result<(), Refusal> {
        let on = |what: &str, fs: &str| Err(bad_format(what, fs));
        let zfs_root = |k: &str, v: Option<&str>| {
            k == "root" && v.is_some_and(|v| v.to_ascii_lowercase().starts_with("zfs"))
        };
        if self.word(zfs_root).is_some() {
            return on("/", "zfs");
        }
        if self.facts.names.kept.contains_key("etc/zfs/zpool.cache") {
            return on("a pool (/etc/zfs/zpool.cache is there)", "zfs");
        }
        for fs in ["zfs", "btrfs"] {
            let u = self.uses.iter().find(|u| u.needed && u.format == fs);
            if let Some(u) = u {
                return on(&show(u.mount.as_bytes()), fs);
            }
            if let Some(m) = self.module(&[fs]) {
                return on(&format!("/boot (grub.cfg loads {m})"), fs);
            }
        }
        Ok(())
    }

    fn md(&self, array: Option<&String>) -> Result<(), Refusal> {
        let no = |what: &str| {
            Err(Refusal::new(
                "md",
                format!(
                    "{} is on Linux software RAID (md), which `bko-mondo layout` can't make yet",
                    show(what.as_bytes())
                ),
            ))
        };
        if let Some(a) = array {
            return no(a);
        }
        let lvs = volumes::known(self.facts);
        let named = |d: &str| d.starts_with("/dev/md") && !volume(&lvs, d);
        let md = |u: &&Use| u.format == "raid" || named(&u.device);
        if let Some(u) = self.uses.iter().find(md) {
            return no(&u.device);
        }
        let rows = self.facts.mountlist.here().into_iter().flatten();
        if let Some(r) = rows.into_iter().find(|r| r.size == RowSize::Raid) {
            return no(&r.device);
        }
        if let Some(m) = self.module(&["mdraid09", "mdraid1x"]) {
            return no(&format!("/boot (grub.cfg loads {m})"));
        }
        Ok(())
    }

    fn mapped(&self) -> Result<(), Refusal> {
        let lvs = volumes::known(self.facts);
        for u in self.uses.iter().filter(|u| !volume(&lvs, &u.device)) {
            let Some(name) = u.device.strip_prefix("/dev/mapper/") else {
                continue;
            };
            let (code, what) = if multipath(name) {
                ("multipath", "multipath")
            } else if dmraid(name) {
                ("dmraid", "the RAID of a BIOS (dmraid)")
            } else {
                continue;
            };
            return Err(Refusal::new(
                code,
                format!(
                    "{} is on {what}, which `bko-mondo layout` can't make yet",
                    show(u.device.as_bytes())
                ),
            ));
        }
        Ok(())
    }

    fn formats(&self) -> Result<(), Refusal> {
        let rows = self.facts.mountlist.here().into_iter().flatten();
        for r in rows.filter(|r| r.mount.starts_with('/') && needed(self.facts, &r.mount)) {
            let format = fs::format_of(self.facts, r);
            if !can_make(format) {
                return Err(bad_format(&show(r.mount.as_bytes()), format));
            }
        }
        Ok(())
    }
}

/// Whether DEVICE is one of LVS: a group can be called `mdata` or `mpath1`.
fn volume(lvs: &BTreeSet<(String, String)>, device: &str) -> bool {
    volumes::lv_of(device).is_some_and(|lv| lvs.contains(&lv))
}

fn multipath(name: &str) -> bool {
    name.starts_with("mpath")
}

fn dmraid(name: &str) -> bool {
    const SETS: [&str; 12] = [
        "adaptec_", "asr_", "ddf1_", "hpt37x_", "hpt45x_", "isw_", "jmicron_", "lsi_", "nvidia_",
        "pdc_", "sil_", "via_",
    ];
    SETS.iter().any(|s| name.starts_with(s))
}

/// How many files the backup has below MOUNT.
pub(super) fn files_at(facts: &Facts, mount: &str) -> u64 {
    let key = slashless(mount);
    facts.names.below.get(key).copied().unwrap_or(0)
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
    use super::super::NotUnderstood;
    use super::super::testing::{bad, deb, here, line, rlvm, row, shell, ubuefi};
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
        // Not this release: it may be of another kind.
        let old = named("deepin", "23").text;
        assert!(old.contains("some releases of it"), "{old}");
        // Those that Mondo could have backed up are for later.
        for id in ["arch", "void", "slackware", "opensuse-tumbleweed"] {
            let text = named(id, "").text;
            assert!(text.contains("not from a Mondo backup yet"), "{text}");
        }
        assert!(
            named("plan9", "4")
                .text
                .contains("bko-holt can't restore it")
        );
        // Kinoite says it is Fedora 44.
        let mut f = rlvm();
        f.os_release = shell(&[
            ("ID", "fedora"),
            ("VERSION_ID", "44"),
            ("PRETTY_NAME", "Some OS"),
        ]);
        assert_eq!(check(&f), Ok(Family::RedHat));
        f.names.kept.insert("ostree".into(), Some(1));
        assert_eq!(check(&f).unwrap_err().text, want);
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
        on(&mut f, "btrfs");
        assert_eq!(code(&f), "btrfs");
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

    /// Each with what it changes in a real machine's facts.
    type Case = (&'static str, fn() -> Facts, fn(&mut Facts), &'static str);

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
                "can't restore it",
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
                "Mondo Rescue can't back up systems of this kind",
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
                 made with -I /etc /usr)",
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
                "zfs",
                deb,
                |f| {
                    f.names.kept.insert("etc/zfs/zpool.cache".into(), None);
                },
                "zpool.cache",
            ),
            (
                "btrfs",
                deb,
                |f| line(f, "UUID=1 /var btrfs subvol=v"),
                "/var",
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
    }
}
