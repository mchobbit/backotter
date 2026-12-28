//! What the backup says, each source parsed by itself.  Nothing is compared
//! and nothing refused here.

use super::conf::{self, Cmdline, Config, Mke2fs, Shell};
use super::fdisk::{self, Disk};
use super::gather::{Backup, has_children};
use super::grubcfg::{self, GrubFacts};
use super::lvm::{self, LvmCommands, VgText};
use super::mountlist::{self, MountRow};
use super::names::{GRUBENV, RELEASES, esp, vendor};
use super::tables::{self, DfRow, FstabLine, InodeRow, Mbr, Mounted, Swap};
use super::{Bad, Found, Names, NotUnderstood, Note, Small, system};
use crate::media::{IS_DIR, IS_LINK};
use crate::sha256;
use std::collections::BTreeMap;

#[derive(Debug, Clone, Default)]
pub struct Facts {
    pub serial: Option<String>,
    pub made: Option<String>,
    /// `mondo.backup.records_sha256`.
    pub records_sha256: String,

    // Mondo's records.
    pub config: Found<Config>,
    pub mountlist: Found<Vec<MountRow>>,
    pub lvm_commands: Found<LvmCommands>,
    pub raidtab: Found<Vec<String>>,
    pub mbr: Found<Mbr>,

    // Mondo's log.
    pub fdisk: Found<Vec<Disk>>,
    pub mounts: Found<Vec<Mounted>>,
    pub cmdline: Found<Cmdline>,
    pub swaps: Found<Vec<Swap>>,
    pub mdstat: Found<Vec<String>>,
    pub partitions: Found<Vec<(String, u64)>>,
    pub df: Found<Vec<DfRow>>,
    pub df_inodes: Found<Vec<InodeRow>>,
    /// The paths that the backup was made of.
    pub include: Option<String>,
    /// The list of files that it was made from in their place.
    pub own_list: Option<String>,
    pub exclude: Option<String>,
    /// All paths that Mondo left out.
    pub left_out: Option<String>,
    /// Devices Mindi left out of the mountlist, and why.
    pub excluded: Vec<(String, String)>,

    // The system's files.
    pub fstab: Found<Vec<FstabLine>>,
    /// Mondo's own copy of it.
    pub fstab_copy: Found<Vec<FstabLine>>,
    pub crypttab: Found<Vec<String>>,
    pub mdadm: Found<Vec<String>>,
    /// The first of `/etc/os-release` and `/usr/lib/os-release` that is a
    /// file.
    pub os_release: Found<Shell>,
    /// Why it is the second of them, where the first isn't a link to it.
    pub os_copy: Option<String>,
    /// Where neither says what system it is, and the user has: then `os_release`
    /// has that answer.  Never from the backup.
    pub os_set: Option<system::Set>,
    /// What is in the other files that say it, by path: `/etc/debian_version` and
    /// its like.
    pub releases: BTreeMap<String, String>,
    pub hostname: Found<String>,
    pub default_grub: Found<Shell>,
    /// The files of `/etc/default/grub.d`, by their names there.
    pub grub_drop_ins: BTreeMap<String, Found<Shell>>,
    /// `/etc/kernel/cmdline`.
    pub kernel_cmdline: Found<Cmdline>,
    pub selinux: Found<Shell>,
    /// `/etc/initramfs-tools/conf.d/resume`.
    pub resume: Found<Shell>,
    pub mke2fs: Found<Mke2fs>,
    /// By the group's name.
    pub lvm_backups: BTreeMap<String, Found<VgText>>,
    /// The physical volumes in LVM's `system.devices`.
    pub lvm_devices: Found<Vec<LvmDevice>>,
    /// `/boot/grub/grub.cfg` and `/boot/grub2/grub.cfg`, by path.
    pub grub_cfg: BTreeMap<String, Found<GrubFacts>>,
    /// What GRUB's grubenv has as `env_block`: where in a btrfs GRUB notes more.
    pub env_block: Found<String>,
    /// By the file's name in `/boot/loader/entries`.
    pub loader_entries: BTreeMap<String, Found<GrubFacts>>,
    pub esps: Vec<Esp>,
    pub names: Names,
    /// Second copies that are there and can't be read, and why.
    pub unread: Vec<(String, String)>,
    /// What can be read, but no parser can use it.
    pub unused: Vec<Unused>,

    pub notes: Vec<Note>,
}

/// A file with a line that isn't understood.  Its words still count as signs of
/// encryption, RAID and the like: only that line is odd, not all the others.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Unused {
    /// `/etc/default/grub`, `the log's kernel command line`.
    pub what: String,
    /// Its lines, without the comments and what is no text.
    pub text: String,
    /// The words of a command line and the modules of GRUB's in it.
    pub words: GrubFacts,
}

/// A line of `system.devices`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LvmDevice {
    /// What LVM knows it by: `sys_wwid`, `crypt_uuid`.  `devname` is its
    /// name, which another disk won't have.
    pub kind: String,
    pub device: String,
}

/// A directory with files in its `EFI/`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Esp {
    /// `/boot/efi`, `/efi` or `/boot`.
    pub mount: String,
    pub files: Vec<EspFile>,
    /// `BOOTX64.CSV` of each directory in `EFI/`: file and label.
    pub csv: BTreeMap<String, Found<Vec<(String, String)>>>,
    /// Its `grub.cfg`.
    pub stubs: BTreeMap<String, Found<GrubFacts>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EspFile {
    /// From the ESP's top, `EFI/ubuntu/shimx64.efi`, spelled as it is.
    pub path: String,
    /// Of the loaders alone, if they could be read.
    pub size: Option<u64>,
    pub sha256: Option<String>,
}

const GRUB: &str = "/etc/default/grub";
const GRUB_D: &str = "etc/default/grub.d/";

impl Facts {
    /// The settings of GRUB's scripts and where each is from: first those of
    /// `/etc/default/grub`, then those that are over it, in the order in which they
    /// are read.
    pub(super) fn grub_settings(&self) -> impl DoubleEndedIterator<Item = (String, &Shell)> {
        let main = self.default_grub.here();
        let main = main.map(|s| (GRUB.to_string(), s));
        let over = self.grub_drop_ins.iter();
        let over = over.filter_map(|(n, s)| Some((format!("/{GRUB_D}{n}"), s.here()?)));
        main.into_iter().chain(over)
    }

    /// The last of these files that can't be used, where it could have a KEY of
    /// its own over the one that is known.
    pub(super) fn grub_unread(&self, key: &str) -> Option<String> {
        let over = self.grub_drop_ins.iter().rev();
        let over = over.map(|(n, s)| (format!("/{GRUB_D}{n}"), s));
        let main = std::iter::once((GRUB.to_string(), &self.default_grub));
        let (file, bad) = over.chain(main).find_map(|(file, s)| match s {
            Found::Here(s) => s.contains_key(key).then_some((file, false)),
            Found::Bad(_) => {
                let text = self.unused.iter().find(|u| u.what == file);
                let has = text.is_none_or(|u| u.text.contains(key));
                has.then_some((file, true))
            }
            Found::Absent => None,
        })?;
        bad.then_some(file)
    }

    /// What is in force of one of them, and the file that says so.
    pub(super) fn grub_setting(&self, key: &str) -> Option<(String, &str)> {
        let mut last = self.grub_settings().rev();
        last.find_map(|(file, s)| Some((file, s.get(key)?.as_str())))
    }

    /// Whether any part of Mondo's log can be used.
    pub(super) fn has_log(&self) -> bool {
        self.fdisk.here().is_some()
            || self.mounts.here().is_some()
            || self.cmdline.here().is_some()
            || self.swaps.here().is_some()
            || self.partitions.here().is_some()
            || self.df.here().is_some()
    }
}

/// Every parser over its part of BACKUP.
pub fn read(backup: &Backup) -> Facts {
    // autorewritten
    let b = Source(backup);
    let log = &backup.log;
    let mut notes = backup.notes.clone();
    let (os_release, os_copy) = b.os_release();
    let mut facts = Facts {
        serial: backup.serial.clone(),
        made: backup.made.clone(),
        records_sha256: b.records_sha256(),

        config: b.record("tmp/mondorestore.cfg", "mondorestore.cfg", conf::mondo),
        mountlist: b.record("tmp/mountlist.txt", "mountlist.txt", mountlist::parse),
        lvm_commands: b.record("tmp/i-want-my-lvm", "i-want-my-lvm", lvm::commands),
        raidtab: b.file_or_record("etc/raidtab", tables::raidtab),
        mbr: b.record("BOOTLOADER.MBR", "BOOTLOADER.MBR", tables::mbr),

        fdisk: parsed(&log.fdisk, fdisk::parse),
        mounts: parsed(&log.mounts, tables::mounts),
        cmdline: parsed(&log.cmdline, |text| {
            conf::cmdline("the log's cmdline section", text)
        }),
        swaps: parsed(&log.swaps, tables::swaps),
        mdstat: parsed(&log.mdstat, tables::mdstat),
        partitions: parsed(&log.partitions, tables::partitions),
        df: parsed(&log.df, tables::df),
        df_inodes: parsed(&log.df_inodes, tables::df_inodes),
        include: log.include.clone(),
        own_list: log.own_list.clone(),
        exclude: log.exclude.clone(),
        left_out: log.left_out.clone(),
        excluded: log.excluded.iter().cloned().collect(),

        fstab: b.fstab(&mut notes),
        fstab_copy: b.record("etc/fstab", "Mondo's copy of /etc/fstab", tables::fstab),
        crypttab: b.file("etc/crypttab", tables::crypttab),
        mdadm: b.first(["etc/mdadm/mdadm.conf", "etc/mdadm.conf"], |_, text| {
            tables::mdadm(text)
        }),
        os_release,
        os_copy,
        os_set: None,
        releases: b.releases(),
        hostname: b.hostname(),
        default_grub: b.shell("etc/default/grub"),
        grub_drop_ins: b.below(GRUB_D, |name, text| {
            conf::drop_in(&format!("/{GRUB_D}{name}"), text)
        }),
        kernel_cmdline: b.file("etc/kernel/cmdline", |text| {
            conf::cmdline("/etc/kernel/cmdline", text)
        }),
        selinux: b.shell("etc/selinux/config"),
        resume: b.shell("etc/initramfs-tools/conf.d/resume"),
        mke2fs: b.file_or_record("etc/mke2fs.conf", conf::mke2fs),
        lvm_backups: b.below("etc/lvm/backup/", lvm::backup),
        lvm_devices: b.file("etc/lvm/devices/system.devices", lvm_devices),
        grub_cfg: b.grub_cfg(),
        env_block: b.env_block(),
        loader_entries: b.below("boot/loader/entries/", |name, text| {
            grubcfg::scan(&format!("/boot/loader/entries/{name}"), text)
        }),
        esps: b.esps(),
        names: backup.names.clone(),
        unread: b.unread(),
        unused: Vec::new(),
        notes,
    };
    // Which these are, only the parsers can tell.
    facts.unused = b.unused(&facts);
    facts
}

impl Source<'_> {
    /// The file at PATH, or Mondo's copy where there is none.  A bad file is no reason
    /// to take the copy.
    fn file_or_record<T>(&self, path: &str, f: impl Fn(&[u8]) -> Parsed<T>) -> Found<T> {
        match self.file(path, &f) {
            Found::Absent => self.record(path, &format!("/{path}"), f),
            found => found,
        }
    }
}

struct Source<'a>(&'a Backup);

impl Source<'_> {
    /// Mondo's record NAME.  WHAT it is called if it can't be read.
    fn record<T>(&self, name: &str, what: &str, f: impl FnOnce(&[u8]) -> Parsed<T>) -> Found<T> {
        small(self.0.records.get(name), what, f)
    }

    fn file<T>(&self, path: &str, f: impl FnOnce(&[u8]) -> Parsed<T>) -> Found<T> {
        small(self.0.files.get(path), &format!("/{path}"), f)
    }

    fn shell(&self, path: &str) -> Found<Shell> {
        self.file(path, |text| conf::shell(&format!("/{path}"), text))
    }

    /// What is at PATH, a link or a damaged file too.
    fn there(&self, path: &str) -> Option<&Small> {
        self.0.files.get(path).filter(|f| **f != Small::Absent)
    }

    /// The first of PATHS that is a file.  A symbolic link leads to the
    /// other; one that can't be read does not.
    fn first<T>(&self, paths: [&str; 2], f: impl Fn(&str, &[u8]) -> Parsed<T>) -> Found<T> {
        // autorewritten
        let mut none = Found::Absent;
        for path in paths {
            let what = format!("/{path}");
            match self.there(path) {
                None => {}
                // Not the same as nothing there.
                Some(file) if is_link(file) => {
                    let why = format!("{IS_LINK}, and what it leads to isn't in the backup");
                    none = Found::Bad(Bad::Unreadable { what, why });
                }
                Some(_) => return self.file(path, |text| f(&what, text)),
            }
        }
        none
    }

    /// Every file read below DIR, by its name there.
    fn below<T>(
        &self,
        dir: &str,
        f: impl Fn(&str, &[u8]) -> Parsed<T>,
    ) -> BTreeMap<String, Found<T>> {
        // autorewritten
        let named = |path: &String| {
            let name = path.strip_prefix(dir)?;
            Some((name.to_owned(), self.file(path, |text| f(name, text))))
        };
        self.0.files.keys().filter_map(named).collect()
    }
}

fn is_link(file: &Small) -> bool {
    matches!(file, Small::Unreadable(why) if why == IS_LINK)
}

type Parsed<T> = Result<T, NotUnderstood>;

fn from<T>(parsed: Parsed<T>) -> Found<T> {
    match parsed {
        Ok(value) => Found::Here(value),
        Err(e) => Found::Bad(Bad::NotUnderstood(e)),
    }
}

fn small<T>(file: Option<&Small>, what: &str, f: impl FnOnce(&[u8]) -> Parsed<T>) -> Found<T> {
    match file {
        None | Some(Small::Absent) => Found::Absent,
        Some(Small::Bytes(text)) => from(f(text)),
        Some(Small::Unreadable(why)) => Found::Bad(Bad::Unreadable {
            what: what.into(),
            why: why.clone(),
        }),
    }
}

/// What F makes of a SECTION of Mondo's log.
pub(super) fn parsed<T>(section: &Found<Vec<u8>>, f: impl FnOnce(&[u8]) -> Parsed<T>) -> Found<T> {
    match section {
        Found::Here(text) => from(f(text)),
        Found::Absent => Found::Absent,
        Found::Bad(bad) => Found::Bad(bad.clone()),
    }
}

impl Source<'_> {
    /// Mondo's own records first of all: a layout is of no other backup.
    /// Each has its length before it, as 8 bytes, the highest first; one
    /// that isn't there has length 0.
    fn records_sha256(&self) -> String {
        // autorewritten
        let mut all = Vec::new();
        for name in ["tmp/mondorestore.cfg", "tmp/mountlist.txt"] {
            let bytes = match self.0.records.get(name) {
                Some(Small::Bytes(bytes)) => bytes.as_slice(),
                _ => &[],
            };
            all.extend((bytes.len() as u64).to_be_bytes());
            all.extend(bytes);
        }
        sha256::hex(&all)
    }

    /// The one in the file sets, for that is the one that comes back.  Mondo's copy
    /// is only used where that can't be read, and never without a note.
    fn fstab(&self, notes: &mut Vec<Note>) -> Found<Vec<FstabLine>> {
        // autorewritten
        let found = self.file("etc/fstab", tables::fstab);
        match (found, self.0.records.get("etc/fstab")) {
            (Found::Bad(Bad::Unreadable { why, .. }), Some(Small::Bytes(copy))) => {
                notes.push(Note {
                    code: "fstab_copy",
                    text: format!(
                        "/etc/fstab can't be read from the file sets ({why}): the copy in \
                         Mondo's records was used"
                    ),
                });
                from(tables::fstab(copy))
            }
            (found, _) => found,
        }
    }

    /// Where `/etc/os-release` can't be read, or isn't there, the other must
    /// do, and why that is so.  A link to the other is the usual thing.
    fn os_release(&self) -> (Found<Shell>, Option<String>) {
        // autorewritten
        let (etc, usr) = ("etc/os-release", "usr/lib/os-release");
        let found = self.first([etc, usr], conf::shell);
        match &found {
            Found::Here(_) if self.there(etc).is_none() => {
                (found, Some("it isn't in the backup".into()))
            }
            Found::Bad(Bad::Unreadable { why, .. }) => match self.shell(usr) {
                other @ Found::Here(_) => (other, Some(why.clone())),
                _ => (found, None),
            },
            _ => (found, None),
        }
    }

    /// Only `system` asks for them.
    fn releases(&self) -> BTreeMap<String, String> {
        let mut texts = BTreeMap::new();
        for path in RELEASES {
            if let Some(Small::Bytes(text)) = self.0.files.get(path) {
                texts.insert(format!("/{path}"), conf::legible(text));
            }
        }
        texts
    }

    /// A file without a name in it is as good as none.
    fn hostname(&self) -> Found<String> {
        match self.file("etc/hostname", hostname) {
            Found::Here(name) if name.is_empty() => Found::Absent,
            found => found,
        }
    }
}

/// The first line with something in it; `""` if there is none.
fn hostname(text: &[u8]) -> Parsed<String> {
    // autorewritten
    const WHAT: &str = "/etc/hostname";
    let Some(row) = tables::rows(WHAT, text).next() else {
        return Ok(String::new());
    };
    let (n, name) = row?;
    let ok = |b: u8| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_');
    if name.len() > 255 || !name.bytes().all(ok) {
        return Err(tables::bad(WHAT, n, name));
    }
    Ok(name.into())
}

/// `IDTYPE=devname IDNAME=/dev/vda3 DEVNAME=/dev/vda3 PVID=...`.
fn lvm_devices(text: &[u8]) -> Parsed<Vec<LvmDevice>> {
    // autorewritten
    let mut all = Vec::new();
    for row in tables::rows("/etc/lvm/devices/system.devices", text) {
        let (_, line) = row?;
        // `VERSION=` and the like stand on lines of their own.
        if !line.contains("IDTYPE=") {
            continue;
        }
        let value = |key: &str| {
            let mut words = line.split_ascii_whitespace();
            let value = words.find_map(|word| word.strip_prefix(key));
            value.unwrap_or_default().to_owned()
        };
        all.push(LvmDevice {
            kind: value("IDTYPE="),
            device: value("DEVNAME="),
        });
    }
    Ok(all)
}

impl Source<'_> {
    /// A `grub.cfg`.
    fn menu(&self, path: &str) -> Found<GrubFacts> {
        self.file(path, |text| grubcfg::scan(&format!("/{path}"), text))
    }

    fn grub_cfg(&self) -> BTreeMap<String, Found<GrubFacts>> {
        ["boot/grub/grub.cfg", "boot/grub2/grub.cfg"]
            .into_iter()
            .filter(|path| self.0.files.contains_key(*path))
            .map(|path| (format!("/{path}"), self.menu(path)))
            .collect()
    }

    /// A link leads to the ESP, which no such block is on.
    fn env_block(&self) -> Found<String> {
        // autorewritten
        let own = |path: &&str| self.0.files.get(*path).is_some_and(|f| !is_link(f));
        let Some(path) = GRUBENV.into_iter().find(own) else {
            return Found::Absent;
        };
        let found = self.file(path, |text| {
            let mut lines = text.split(|b| *b == b'\n');
            let block = lines.find_map(|line| line.strip_prefix(b"env_block="));
            Ok(block.map(conf::legible).unwrap_or_default())
        });
        match found {
            Found::Here(block) if block.is_empty() => Found::Absent,
            found => found,
        }
    }

    fn esps(&self) -> Vec<Esp> {
        // autorewritten
        let names = &self.0.names;
        let mut esps: BTreeMap<&str, Esp> = BTreeMap::new();
        for name in names.kept.keys() {
            let Some((mount, path)) = esp(name) else {
                continue;
            };
            if has_children(names, name) || self.0.dirs.contains(name) {
                continue;
            }
            let esp = esps.entry(mount).or_insert_with(|| Esp {
                mount: format!("/{mount}"),
                ..Esp::default()
            });
            let (size, sha256) = self.0.loaders.get(name).cloned().unzip();
            esp.files.push(EspFile {
                path: path.into(),
                size,
                sha256,
            });
            // FAT doesn't tell `GRUB.CFG` from `grub.cfg`.
            match vendor(path) {
                Some((dir, file)) if file.eq_ignore_ascii_case("bootx64.csv") => {
                    let csv = self.file(name, conf::boot_csv);
                    esp.csv.insert(dir.into(), csv);
                }
                Some((dir, file)) if file.eq_ignore_ascii_case("grub.cfg") => {
                    esp.stubs.insert(dir.into(), self.menu(name));
                }
                _ => {}
            }
        }
        // In the order they are looked for.
        ["boot/efi", "efi", "boot"]
            .iter()
            .filter_map(|mount| esps.remove(mount))
            .collect()
    }

    /// The second copy of what was taken from another file is only missed if
    /// somebody says so.
    fn unread(&self) -> Vec<(String, String)> {
        // autorewritten
        let Backup { files, records, .. } = self.0;
        let mut all = Vec::new();
        let mut add = |what: String, copy: Option<&Small>| match copy {
            // A link or a directory is no copy that got lost.
            Some(Small::Unreadable(why)) if why != IS_LINK && why != IS_DIR => {
                all.push((what, why.clone()));
            }
            _ => {}
        };
        for path in ["etc/mke2fs.conf", "etc/raidtab"] {
            if self.there(path).is_some() {
                add(format!("Mondo's copy of /{path}"), records.get(path));
            }
        }
        for (first, second) in [
            ("etc/mdadm/mdadm.conf", "etc/mdadm.conf"),
            ("etc/os-release", "usr/lib/os-release"),
            (GRUBENV[0], GRUBENV[1]),
        ] {
            // Where the first is a link the second was asked for, and its fault is known.
            if self.there(first).is_some_and(|f| !is_link(f)) {
                add(format!("/{second}"), files.get(second));
            }
        }
        for path in RELEASES {
            add(format!("/{path}"), files.get(path));
        }
        all
    }

    /// Of the files and the part of the log that can have a word of encryption.
    fn unused(&self, facts: &Facts) -> Vec<Unused> {
        // autorewritten
        let mut all = Vec::new();
        if let (true, Found::Here(text)) = (odd(&facts.cmdline), &self.0.log.cmdline) {
            let what = "the log's kernel command line";
            all.push(Unused::new(what.into(), text, Kind::Words));
        }
        for (path, file) in &self.0.files {
            if let (Small::Bytes(text), Some(kind)) = (file, odd_kind(facts, path)) {
                all.push(Unused::new(format!("/{path}"), text, kind));
            }
        }
        all
    }
}

/// How the words of a file that can't be used are found.
#[derive(Clone, Copy)]
enum Kind {
    /// GRUB's settings.
    Settings,
    /// The kernel's command line, or any file of `NAME=value`.
    Words,
    /// GRUB's own files and loader entries.
    Grub,
}

impl Unused {
    fn new(what: String, text: &[u8], kind: Kind) -> Self {
        // autorewritten
        let whole = conf::legible(text);
        let text = conf::uncommented(&whole);
        let of = |cmdline| GrubFacts {
            cmdline,
            ..GrubFacts::default()
        };
        let words = match kind {
            Kind::Settings => of(conf::grub_words(&text)),
            Kind::Words => of(conf::bare_words(&text)),
            // With its comments: they mark what `os-prober` found.
            Kind::Grub => grubcfg::scan(&what, whole.as_bytes()).unwrap_or_default(),
        };
        Self { what, text, words }
    }
}

fn odd<T>(found: &Found<T>) -> bool {
    matches!(found, Found::Bad(Bad::NotUnderstood(_)))
}

/// The kind of the file at PATH, if it is one of those and its parser can't use it.
fn odd_kind(facts: &Facts, path: &str) -> Option<Kind> {
    // autorewritten
    let mut parts = path.rsplit('/');
    let name = parts.next().unwrap_or_default();
    let dir = parts.next().unwrap_or_default();
    let what = format!("/{path}");

    let (is_odd, kind) = match path {
        "etc/kernel/cmdline" => (odd(&facts.kernel_cmdline), Kind::Words),
        "etc/initramfs-tools/conf.d/resume" => (odd(&facts.resume), Kind::Words),
        "etc/lvm/devices/system.devices" => (odd(&facts.lvm_devices), Kind::Words),
        _ if what == GRUB => (odd(&facts.default_grub), Kind::Settings),
        _ if path.starts_with(GRUB_D) => {
            let drop_in = facts.grub_drop_ins.get(name);
            (drop_in.is_some_and(odd), Kind::Settings)
        }
        _ => {
            let entry = || {
                path.starts_with("boot/loader/entries/")
                    && facts.loader_entries.get(name).is_some_and(odd)
            };
            let stub = || {
                let mut esps = facts.esps.iter().filter(|e| what.starts_with(&e.mount));
                name.eq_ignore_ascii_case("grub.cfg")
                    && esps.any(|e| e.stubs.get(dir).is_some_and(odd))
            };
            let menu = facts.grub_cfg.get(&what).is_some_and(odd);
            (menu || entry() || stub(), Kind::Grub)
        }
    };
    is_odd.then_some(kind)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::gather::fixture;

    fn here<T>(f: &Found<T>) -> &T {
        f.here().expect("it is there and good")
    }

    fn change(b: &mut Backup, path: &str, to: impl FnOnce(&str) -> String) {
        let files = b.files.get_mut(path).or_else(|| b.records.get_mut(path));
        let Some(Small::Bytes(b)) = files else {
            panic!("{path}");
        };
        *b = to(std::str::from_utf8(b).unwrap()).into_bytes();
    }

    /// A second copy that can't be read is told, even if the first will do.
    #[test]
    fn a_second_copy_that_cannot_be_read_is_known() {
        let mut b = fixture::load("deb");
        assert_eq!(read(&b).unread, []);
        let small = || Small::Unreadable("damaged".into());
        b.records.insert("etc/mke2fs.conf".into(), small());
        b.files.insert("etc/mdadm.conf".into(), small());
        let names: Vec<String> = read(&b).unread.into_iter().map(|u| u.0).collect();
        assert_eq!(
            names,
            ["Mondo's copy of /etc/mke2fs.conf", "/etc/mdadm.conf"]
        );
        // Often a link to the first.
        let link = Small::Unreadable(IS_LINK.into());
        b.files.insert("etc/mdadm.conf".into(), link.clone());
        assert_eq!(read(&b).unread.len(), 1);
        // Nor is another file that says what system it is missed in silence.
        b.files.insert("etc/redhat-release".into(), link);
        assert_eq!(read(&b).releases["/etc/debian_version"].trim(), "12.15");
        b.files.insert("etc/debian_version".into(), small());
        let names: Vec<String> = read(&b).unread.into_iter().map(|u| u.0).collect();
        let want = ["Mondo's copy of /etc/mke2fs.conf", "/etc/debian_version"];
        assert_eq!(
            (names, read(&b).releases.len()),
            (want.map(String::from).to_vec(), 0)
        );
    }

    /// What holds for all three, each from two places.
    #[test]
    fn the_real_backups_agree_with_themselves() {
        for name in fixture::ALL {
            let f = read(&fixture::load(name));
            assert_eq!(f.notes, [], "{name}");
            assert_eq!(f.records_sha256.len(), 64);
            let disks = here(&f.fdisk);
            let vda = disks.iter().find(|d| d.device == "/dev/vda").unwrap();
            let kib: BTreeMap<_, _> = here(&f.partitions).iter().cloned().collect();
            for p in &vda.parts {
                assert_eq!(kib[p.device.strip_prefix("/dev/").unwrap()], p.sectors / 2);
            }
            // The mountlist, fstab and `mount` name the same things.
            let fstab = here(&f.fstab);
            for r in here(&f.mountlist).iter().filter(|r| r.format != "lvm") {
                let id = r.id.as_deref().unwrap();
                let line = fstab.iter().find(|l| l.spec.ends_with(id)).unwrap();
                assert_eq!(line.fstype, r.format, "{name}");
                if r.mount == "swap" {
                    continue;
                }
                assert_eq!(line.file, r.mount, "{name}");
                let mounted = here(&f.mounts)
                    .iter()
                    .find(|m| m.target == r.mount)
                    .unwrap();
                assert_eq!((&mounted.source, &mounted.fstype), (&r.device, &r.format));
                assert!(here(&f.df).iter().any(|d| d.target == r.mount));
            }
            assert!(matches!(
                (&f.crypttab, &f.raidtab),
                (Found::Here(_) | Found::Absent, Found::Absent)
            ));
            assert_eq!(f.crypttab.here().map_or(0, Vec::len), 0);
            assert_eq!(f.mdadm.here().map_or(0, Vec::len), 0);
            assert_eq!(*here(&f.mdstat), [""; 0]);
            assert!(here(&f.mke2fs).types.contains_key("ext4"));
            assert!(f.names.below["usr"] > 30000);
        }
    }

    #[test]
    fn what_differs_between_the_real_backups() {
        let deb = read(&fixture::load("deb"));
        let uefi = read(&fixture::load("ubuefi"));
        let rlvm = read(&fixture::load("rlvm"));
        let boot = |f: &Facts| here(&f.config).boot_type.clone().unwrap();
        assert_eq!(
            [boot(&deb), boot(&uefi), boot(&rlvm)],
            ["BIOS", "UEFI", "BIOS"]
        );
        let os = |f: &Facts| here(&f.os_release)["ID"].clone();
        assert_eq!(
            [os(&deb), os(&uefi), os(&rlvm)],
            ["debian", "ubuntu", "rocky"]
        );
        let host = |f: &Facts| here(&f.hostname).clone();
        assert_eq!(
            [host(&deb), host(&uefi), host(&rlvm)],
            ["deb12", "ubuntu24-uefi", "rocky10-lvm"]
        );

        assert_eq!(here(&deb.mbr).signature, 0x6fbf_c5db);
        assert_eq!(uefi.mbr, Found::Absent);
        let swap = "652d9ab8-3955-4d1b-9641-56440532510d";
        assert_eq!(here(&deb.resume)["RESUME"], format!("UUID={swap}"));
        assert_eq!(
            (&uefi.resume, &rlvm.resume),
            (&Found::Absent, &Found::Absent)
        );
        assert_eq!(here(&uefi.swaps)[0].kind, "file");
        assert_eq!(here(&rlvm.selinux)["SELINUX"], "enforcing");
        assert_eq!(deb.selinux, Found::Absent);
        assert_eq!(deb.lvm_devices, Found::Absent);
        let pv = LvmDevice {
            kind: "devname".into(),
            device: "/dev/vda3".into(),
        };
        assert_eq!(*here(&rlvm.lvm_devices), [pv]);
        assert_eq!(
            rlvm.lvm_backups.keys().collect::<Vec<_>>(),
            ["rl_rocky10-lvm"]
        );
        here(&rlvm.lvm_backups["rl_rocky10-lvm"]);
        assert_eq!(rlvm.loader_entries.len(), 4);
        assert!(
            rlvm.loader_entries
                .values()
                .all(|e| !here(e).cmdline.is_empty())
        );
        assert_eq!(
            rlvm.grub_cfg.keys().collect::<Vec<_>>(),
            ["/boot/grub2/grub.cfg"]
        );
        assert_eq!(
            deb.grub_cfg.keys().collect::<Vec<_>>(),
            ["/boot/grub/grub.cfg"]
        );

        // Rocky has a directory for the ESP, and nothing but directories in it.
        assert_eq!((&deb.esps[..], &rlvm.esps[..]), (&[][..], &[][..]));
        let [esp] = &uefi.esps[..] else {
            panic!("{:?}", uefi.esps);
        };
        let paths: Vec<_> = esp.files.iter().map(|f| f.path.as_str()).collect();
        assert_eq!(esp.mount, "/boot/efi");
        assert_eq!(
            paths,
            [
                "EFI/BOOT/BOOTX64.EFI",
                "EFI/BOOT/fbx64.efi",
                "EFI/BOOT/mmx64.efi",
                "EFI/ubuntu/BOOTX64.CSV",
                "EFI/ubuntu/grub.cfg",
                "EFI/ubuntu/grubx64.efi",
                "EFI/ubuntu/mmx64.efi",
                "EFI/ubuntu/shimx64.efi",
            ]
        );
        assert_eq!(esp.files[0].size, Some(966_664));
        assert_eq!(esp.files[0].sha256, esp.files[7].sha256);
        assert!(esp.files[5].sha256.is_some() && esp.files[1].sha256.is_none());
        assert_eq!(
            here(&esp.csv["ubuntu"]),
            &[("shimx64.efi".into(), "Ubuntu".into())]
        );
        here(&esp.stubs["ubuntu"]);
    }

    #[test]
    fn a_source_that_is_bad_is_never_absent() {
        let bad = |f: &Facts| matches!(f.crypttab, Found::Bad(Bad::Unreadable { .. }));
        let mut b = fixture::load("rlvm");
        for path in b.files.keys().cloned().collect::<Vec<_>>() {
            b.files
                .insert(path, Small::Unreadable("set 3 is damaged".into()));
        }
        let f = read(&b);
        assert!(bad(&f));
        // The records have a copy of this one, and nobody is left to guess.
        assert_eq!(here(&f.fstab).len(), 3);
        assert_eq!(f.notes[0].code, "fstab_copy");
        assert!(f.notes[0].text.contains("set 3 is damaged"));
        let unread = |f: bool, what: &str| assert!(f, "{what}");
        unread(matches!(f.os_release, Found::Bad(_)), "os-release");
        unread(matches!(f.hostname, Found::Bad(_)), "hostname");
        unread(
            matches!(f.lvm_backups["rl_rocky10-lvm"], Found::Bad(_)),
            "lvm",
        );
        unread(matches!(f.lvm_devices, Found::Bad(_)), "system.devices");
        unread(
            matches!(f.grub_cfg["/boot/grub2/grub.cfg"], Found::Bad(_)),
            "grub.cfg",
        );

        b.records.insert("etc/fstab".into(), Small::Absent);
        assert!(matches!(read(&b).fstab, Found::Bad(Bad::Unreadable { .. })));
        for r in b.records.values_mut() {
            *r = Small::Unreadable("x".into());
        }
        let f = read(&b);
        assert!(matches!(
            (&f.config, &f.mountlist),
            (Found::Bad(_), Found::Bad(_))
        ));
        assert!(matches!(
            (&f.mbr, &f.raidtab),
            (Found::Bad(_), Found::Bad(_))
        ));
    }

    #[test]
    fn which_fstab_and_which_os_release() {
        let mut b = fixture::load("deb");
        change(&mut b, "etc/fstab", |t| format!("{t}/dev/vdc1 /new ext4\n"));
        assert_eq!(here(&read(&b).fstab).len(), 6);
        // One that isn't understood is no reason to take another.
        change(&mut b, "etc/fstab", |_| "x\n".into());
        let f = read(&b);
        assert!(matches!(f.fstab, Found::Bad(Bad::NotUnderstood(_))) && f.notes.is_empty());
        b.files.remove("etc/fstab");
        assert_eq!(read(&b).fstab, Found::Absent);

        let id = |b: &Backup| read(b).os_release;
        b.files
            .insert("etc/os-release".into(), Small::Bytes(b"ID=mine\n".to_vec()));
        assert_eq!(here(&id(&b))["ID"], "mine");
        b.files
            .insert("etc/os-release".into(), Small::Unreadable("damaged".into()));
        assert_eq!(here(&id(&b))["ID"], "debian");
        // Then nobody knows which it is: no note is enough for that.
        assert_eq!(read(&b).os_copy.as_deref(), Some("damaged"));
        assert_eq!(read(&b).notes, []);
        let own = b.files.insert("usr/lib/os-release".into(), Small::Absent);
        assert!(matches!(id(&b), Found::Bad(_)));
        b.files.insert("usr/lib/os-release".into(), own.unwrap());
        b.files.remove("etc/os-release");
        assert_eq!(here(&id(&b))["ID"], "debian");
        b.files.remove("usr/lib/os-release");
        assert_eq!(id(&b), Found::Absent);
        b.files
            .insert("etc/os-release".into(), Small::Unreadable(IS_LINK.into()));
        assert!(matches!(id(&b), Found::Bad(_)));
    }

    #[test]
    fn small_choices() {
        let mut b = fixture::load("deb");
        let sum = read(&b).records_sha256;
        change(&mut b, "tmp/mountlist.txt", |t| t.replace("ext4", "ext3"));
        assert_ne!(read(&b).records_sha256, sum);
        // Where one file ends counts.
        let two = |cfg: &str, rows: &str| {
            let mut b = Backup::default();
            for (n, t) in [("tmp/mondorestore.cfg", cfg), ("tmp/mountlist.txt", rows)] {
                b.records.insert(n.into(), Small::Bytes(t.into()));
            }
            read(&b).records_sha256
        };
        assert_ne!(two("ab", "c"), two("a", "bc"));
        assert_eq!(read(&Backup::default()).records_sha256, two("", ""));

        for (text, name) in [("# x\n\n a.b \nc\n", Some("a.b")), ("\n", None), ("", None)] {
            change(&mut b, "etc/hostname", |_| text.into());
            assert_eq!(read(&b).hostname.here().map(String::as_str), name);
        }
        change(&mut b, "etc/hostname", |_| "a b\n".into());
        assert!(matches!(read(&b).hostname, Found::Bad(_)));
        b.files.insert(
            "etc/raidtab".into(),
            Small::Bytes(b"raiddev /dev/md0\n".to_vec()),
        );
        assert_eq!(here(&read(&b).raidtab).len(), 1);

        let mut b = fixture::load("rlvm");
        let path = "etc/lvm/devices/system.devices";
        change(&mut b, path, |t| {
            t.replace("IDTYPE=devname", "IDTYPE=sys_wwid")
        });
        let d = here(&read(&b).lvm_devices).clone();
        assert_eq!(
            (&d[0].kind[..], &d[0].device[..]),
            ("sys_wwid", "/dev/vda3")
        );
    }

    #[test]
    fn an_esp_at_boot_and_one_without_files() {
        let mut b = Backup::default();
        for n in [
            "boot/EFI",
            "boot/EFI/Fedora",
            "boot/EFI/Fedora/Shimx64.EFI",
            "boot/EFI/empty",
            "boot/EFI/noext",
            "boot/efi",
            "boot/efi/x",
            "efi/EFI",
        ] {
            b.names.kept.insert(n.into(), Some(1));
        }
        b.dirs.insert("boot/EFI/empty".into());
        let f = read(&b);
        let [esp] = &f.esps[..] else {
            panic!("{:?}", f.esps);
        };
        let paths: Vec<_> = esp.files.iter().map(|f| f.path.as_str()).collect();
        assert_eq!(
            (&esp.mount[..], paths),
            ("/boot", vec!["EFI/Fedora/Shimx64.EFI", "EFI/noext"])
        );
    }

    /// Damage of every kind to every text there is: the parsers may refuse,
    /// and never panic.
    #[test]
    fn no_damage_makes_a_parser_panic() {
        for name in fixture::ALL {
            let good = fixture::load(name);
            let mut one = Backup::default();
            for (path, small) in &good.records {
                if let Small::Bytes(text) = small {
                    fixture::damaged(text, |t| {
                        one.records.insert(path.clone(), Small::Bytes(t));
                        let _ = read(&one);
                    });
                }
                one.records.clear();
            }
            one.names.kept.clone_from(&good.names.kept);
            for (path, small) in &good.files {
                if let Small::Bytes(text) = small {
                    fixture::damaged(text, |t| {
                        one.files.insert(path.clone(), Small::Bytes(t));
                        let _ = read(&one);
                    });
                }
                one.files.clear();
            }
            fixture::damaged(&fixture::log(name), |t| {
                one.log = crate::layout::logfile::read(&mut t.as_slice()).unwrap();
                let _ = read(&one);
            });
        }
    }
}
