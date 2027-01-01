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
        // autoreviewed: original kept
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

    const LINK_TO_NOTHING: &str = "it is a symbolic link, and what it leads to isn't in the backup";

    fn text(text: impl AsRef<[u8]>) -> Small {
        Small::Bytes(text.as_ref().to_vec())
    }

    fn damaged() -> Small {
        Small::Unreadable("damaged".into())
    }

    fn link() -> Small {
        Small::Unreadable(IS_LINK.into())
    }

    fn dir() -> Small {
        Small::Unreadable(IS_DIR.into())
    }

    /// A backup of nothing but FILES, which are in its file lists too.
    fn files<const N: usize>(files: [(&str, Small); N]) -> Backup {
        let mut b = Backup::default();
        for (path, file) in files {
            b.names.kept.insert(path.into(), Some(1));
            b.files.insert(path.into(), file);
        }
        b
    }

    fn change(b: &mut Backup, path: &str, to: impl FnOnce(&str) -> String) {
        let file = b.files.get_mut(path).or_else(|| b.records.get_mut(path));
        let Some(Small::Bytes(b)) = file else {
            panic!("{path}");
        };
        *b = to(std::str::from_utf8(b).unwrap()).into_bytes();
    }

    fn here<T>(found: &Found<T>) -> &T {
        found.here().expect("it is there and good")
    }

    /// What is wrong with it, as `WHAT: why` or `WHAT:line: text`.
    fn fault<T>(found: &Found<T>) -> String {
        match found {
            Found::Here(_) => "good".into(),
            Found::Absent => "absent".into(),
            Found::Bad(Bad::Unreadable { what, why }) => format!("{what}: {why}"),
            Found::Bad(Bad::NotUnderstood(e)) => format!("{}:{}: {}", e.what, e.line, e.text),
        }
    }

    fn keys<T>(map: &BTreeMap<String, T>) -> Vec<&str> {
        map.keys().map(String::as_str).collect()
    }

    fn pair(a: &str, b: &str) -> (String, String) {
        (a.into(), b.into())
    }

    // ---- the real backups

    /// What holds for all three, each from two places.
    #[test]
    fn the_real_backups_agree_with_themselves() {
        // autorewritten
        for name in fixture::ALL {
            let f = read(&fixture::load(name));
            assert_eq!((&f.notes[..], &f.unread[..]), (&[][..], &[][..]), "{name}");
            assert_eq!((&f.unused[..], f.has_log()), (&[][..], true), "{name}");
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
        // autorewritten
        let [deb, uefi, rlvm] = fixture::ALL.map(|name| read(&fixture::load(name)));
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
        assert_eq!(deb.releases["/etc/debian_version"].trim(), "12.15");
        assert_eq!(deb.lvm_devices, Found::Absent);
        let pv = LvmDevice {
            kind: "devname".into(),
            device: "/dev/vda3".into(),
        };
        assert_eq!(*here(&rlvm.lvm_devices), [pv]);
        assert_eq!(keys(&rlvm.lvm_backups), ["rl_rocky10-lvm"]);
        here(&rlvm.lvm_backups["rl_rocky10-lvm"]);
        assert_eq!(rlvm.loader_entries.len(), 4);
        assert!(
            rlvm.loader_entries
                .values()
                .all(|e| !here(e).cmdline.is_empty())
        );
        assert_eq!(keys(&rlvm.grub_cfg), ["/boot/grub2/grub.cfg"]);
        assert_eq!(keys(&deb.grub_cfg), ["/boot/grub/grub.cfg"]);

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

    // ---- where each part comes from, and what a bad one is called

    #[test]
    fn a_source_that_is_bad_is_never_absent() {
        // autorewritten
        let mut b = fixture::load("rlvm");
        for file in b.files.values_mut() {
            *file = Small::Unreadable("set 3 is damaged".into());
        }
        let f = read(&b);
        for (what, fault) in [
            ("/etc/crypttab", fault(&f.crypttab)),
            ("/etc/os-release", fault(&f.os_release)),
            ("/etc/hostname", fault(&f.hostname)),
            (
                "/etc/lvm/backup/rl_rocky10-lvm",
                fault(&f.lvm_backups["rl_rocky10-lvm"]),
            ),
            ("/etc/lvm/devices/system.devices", fault(&f.lvm_devices)),
            (
                "/boot/grub2/grub.cfg",
                fault(&f.grub_cfg["/boot/grub2/grub.cfg"]),
            ),
        ] {
            assert_eq!(fault, format!("{what}: set 3 is damaged"));
        }
        // The records have a copy of this one, and nobody is left to guess.
        assert_eq!(here(&f.fstab).len(), 3);
        assert_eq!(f.notes[0].code, "fstab_copy");
        assert!(f.notes[0].text.contains("set 3 is damaged"));

        b.records.insert("etc/fstab".into(), Small::Absent);
        assert_eq!(fault(&read(&b).fstab), "/etc/fstab: set 3 is damaged");
    }

    /// Every file and record alone: a damaged one, and one that is no text.  Each
    /// fault has the name of its own source.
    #[test]
    fn a_fault_names_its_source() {
        // autorewritten
        type Of = fn(&Facts) -> String;
        let all: [(&str, Of); 19] = [
            ("etc/fstab", |f| fault(&f.fstab)),
            ("etc/raidtab", |f| fault(&f.raidtab)),
            ("etc/crypttab", |f| fault(&f.crypttab)),
            ("etc/mdadm/mdadm.conf", |f| fault(&f.mdadm)),
            ("etc/mdadm.conf", |f| fault(&f.mdadm)),
            ("etc/os-release", |f| fault(&f.os_release)),
            ("usr/lib/os-release", |f| fault(&f.os_release)),
            ("etc/hostname", |f| fault(&f.hostname)),
            ("etc/default/grub", |f| fault(&f.default_grub)),
            ("etc/default/grub.d/x.cfg", |f| {
                fault(&f.grub_drop_ins["x.cfg"])
            }),
            ("etc/kernel/cmdline", |f| fault(&f.kernel_cmdline)),
            ("etc/selinux/config", |f| fault(&f.selinux)),
            ("etc/initramfs-tools/conf.d/resume", |f| fault(&f.resume)),
            ("etc/lvm/devices/system.devices", |f| fault(&f.lvm_devices)),
            ("etc/mke2fs.conf", |f| fault(&f.mke2fs)),
            ("boot/grub/grub.cfg", |f| {
                fault(&f.grub_cfg["/boot/grub/grub.cfg"])
            }),
            ("boot/grub2/grub.cfg", |f| {
                fault(&f.grub_cfg["/boot/grub2/grub.cfg"])
            }),
            ("boot/loader/entries/x.conf", |f| {
                fault(&f.loader_entries["x.conf"])
            }),
            ("efi/EFI/x/grub.cfg", |f| fault(&f.esps[0].stubs["x"])),
        ];
        for (path, of) in all {
            let f = read(&files([(path, damaged())]));
            assert_eq!(of(&f), format!("/{path}: damaged"));
            let f = read(&files([(path, text("\n\u{1}\n"))]));
            let what = match path {
                "etc/mdadm/mdadm.conf" | "etc/mdadm.conf" => "mdadm.conf".into(),
                _ => format!("/{path}"),
            };
            assert_eq!(of(&f), format!("{what}:2: \u{1}"));
        }

        let records: [(&str, &str, Of); 7] = [
            ("tmp/mondorestore.cfg", "mondorestore.cfg", |f| {
                fault(&f.config)
            }),
            ("tmp/mountlist.txt", "mountlist.txt", |f| {
                fault(&f.mountlist)
            }),
            ("tmp/i-want-my-lvm", "i-want-my-lvm", |f| {
                fault(&f.lvm_commands)
            }),
            ("etc/raidtab", "/etc/raidtab", |f| fault(&f.raidtab)),
            ("BOOTLOADER.MBR", "BOOTLOADER.MBR", |f| fault(&f.mbr)),
            ("etc/fstab", "Mondo's copy of /etc/fstab", |f| {
                fault(&f.fstab_copy)
            }),
            ("etc/mke2fs.conf", "/etc/mke2fs.conf", |f| fault(&f.mke2fs)),
        ];
        for (name, what, of) in records {
            let mut b = Backup::default();
            assert_eq!(of(&read(&b)), "absent");
            b.records.insert(name.into(), damaged());
            assert_eq!(of(&read(&b)), format!("{what}: damaged"));
        }

        let f = read(&files([("boot/grub/grubenv", damaged())]));
        assert_eq!(fault(&f.env_block), "/boot/grub/grubenv: damaged");
        let f = read(&files([("efi/EFI/x/BOOTX64.CSV", damaged())]));
        let csv = &f.esps[0].csv["x"];
        assert_eq!(fault(csv), "/efi/EFI/x/BOOTX64.CSV: damaged");
    }

    /// What is taken over as it is, and each section of the log to its own field.
    #[test]
    fn the_log_and_what_nobody_parses() {
        // autorewritten
        let bad = |why: &str| {
            Found::Bad(Bad::Unreadable {
                what: "log".into(),
                why: why.into(),
            })
        };
        let mut b = Backup {
            serial: Some("serial".into()),
            made: Some("made".into()),
            ..Backup::default()
        };
        b.names.below.insert("usr".into(), 7);
        b.log.fdisk = bad("fdisk");
        b.log.mounts = bad("mounts");
        b.log.cmdline = bad("cmdline");
        b.log.swaps = bad("swaps");
        b.log.mdstat = bad("mdstat");
        b.log.partitions = bad("partitions");
        b.log.df = bad("df");
        b.log.df_inodes = bad("df_inodes");
        b.log.include = Some("include".into());
        b.log.own_list = Some("own_list".into());
        b.log.exclude = Some("exclude".into());
        b.log.left_out = Some("left_out".into());
        b.log.excluded = [pair("/dev/b", "1"), pair("/dev/a", "2")].into();
        let f = read(&b);
        for (fault, why) in [
            (fault(&f.fdisk), "fdisk"),
            (fault(&f.mounts), "mounts"),
            (fault(&f.cmdline), "cmdline"),
            (fault(&f.swaps), "swaps"),
            (fault(&f.mdstat), "mdstat"),
            (fault(&f.partitions), "partitions"),
            (fault(&f.df), "df"),
            (fault(&f.df_inodes), "df_inodes"),
        ] {
            assert_eq!(fault, format!("log: {why}"));
        }
        for (given, name) in [
            (&f.serial, "serial"),
            (&f.made, "made"),
            (&f.include, "include"),
            (&f.own_list, "own_list"),
            (&f.exclude, "exclude"),
            (&f.left_out, "left_out"),
        ] {
            assert_eq!(given.as_deref(), Some(name));
        }
        assert_eq!(f.excluded, [pair("/dev/a", "2"), pair("/dev/b", "1")]);
        assert_eq!((&f.names, f.os_set), (&b.names, None));

        b.log.cmdline = Found::Here(b"\x01".to_vec());
        let what = "the log's cmdline section:1: \u{1}";
        assert_eq!(fault(&read(&b).cmdline), what);
    }

    #[test]
    fn has_log_is_any_part_of_use() {
        // autorewritten
        let of_use: [fn(&mut Facts); 6] = [
            |f| f.fdisk = Found::Here(Vec::new()),
            |f| f.mounts = Found::Here(Vec::new()),
            |f| f.cmdline = Found::Here(Cmdline::new()),
            |f| f.swaps = Found::Here(Vec::new()),
            |f| f.partitions = Found::Here(Vec::new()),
            |f| f.df = Found::Here(Vec::new()),
        ];
        for (n, set) in of_use.into_iter().enumerate() {
            let mut f = Facts::default();
            assert!(!f.has_log());
            set(&mut f);
            assert!(f.has_log(), "{n}");
        }
        let little = Facts {
            mdstat: Found::Here(Vec::new()),
            df_inodes: Found::Here(Vec::new()),
            ..Facts::default()
        };
        assert!(!little.has_log());
    }

    // ---- two places for one file

    #[test]
    fn which_fstab() {
        // autorewritten
        let mut b = fixture::load("deb");
        change(&mut b, "etc/fstab", |t| format!("{t}/dev/vdc1 /new ext4\n"));
        assert_eq!(here(&read(&b).fstab).len(), 6);
        // One that isn't understood is no reason to take another.
        change(&mut b, "etc/fstab", |_| "x\n".into());
        let f = read(&b);
        assert_eq!(
            (&fault(&f.fstab)[..], &f.notes[..]),
            ("/etc/fstab:1: x", &[][..])
        );
        b.files.remove("etc/fstab");
        let f = read(&b);
        assert_eq!((&f.fstab, &f.notes[..]), (&Found::Absent, &[][..]));

        // The note comes after those that the backup has, and also where the copy
        // turns out to be of no use.
        let no_log = Note {
            code: "no_log",
            text: "no log".into(),
        };
        b.notes.push(no_log.clone());
        b.files.insert("etc/fstab".into(), damaged());
        let used = Note {
            code: "fstab_copy",
            text: "/etc/fstab can't be read from the file sets (damaged): \
                   the copy in Mondo's records was used"
                .into(),
        };
        let f = read(&b);
        assert_eq!((here(&f.fstab).len(), here(&f.fstab_copy).len()), (5, 5));
        assert_eq!(f.notes, [no_log.clone(), used.clone()]);
        b.records.insert("etc/fstab".into(), text("y\n"));
        let f = read(&b);
        assert_eq!(fault(&f.fstab), "/etc/fstab:1: y");
        assert_eq!(f.notes, [no_log.clone(), used]);
        // Neither can be read.
        b.records.insert("etc/fstab".into(), dir());
        let f = read(&b);
        assert_eq!(fault(&f.fstab), "/etc/fstab: damaged");
        assert_eq!(f.notes, [no_log]);
    }

    /// Mondo's record of these is only for a backup without the file.
    #[test]
    fn a_record_in_the_place_of_a_file() {
        // autorewritten
        let of = |file: Small| {
            let mut b = files([("etc/raidtab", file.clone()), ("etc/mke2fs.conf", file)]);
            b.records
                .insert("etc/raidtab".into(), text("raiddev /dev/md7\n"));
            b.records
                .insert("etc/mke2fs.conf".into(), text("[defaults]\n\tx = y\n"));
            let f = read(&b);
            let raid = f.raidtab.here().map(Vec::len);
            (raid, f.mke2fs.here().map(|m| m.defaults.len()))
        };
        assert_eq!(of(Small::Absent), (Some(1), Some(1)));
        assert_eq!(of(text("")), (Some(0), Some(0)));
        assert_eq!(of(damaged()), (None, None));
        assert_eq!(of(text("\u{1}")), (None, None));
    }

    /// Each row: `/etc/os-release` and `/usr/lib/os-release`, which of them is taken
    /// or what is wrong, and why it is the second.
    #[test]
    fn which_os_release() {
        // autorewritten
        let (gone, odd) = (|| Small::Absent, || text("?\n"));
        let (first, second) = (|| text("ID=first\n"), || text("ID=second\n"));
        let etc = |fault: &str| format!("/etc/os-release: {fault}");
        let usr = |fault: &str| format!("/usr/lib/os-release: {fault}");
        let (odd_etc, odd_usr) = ("/etc/os-release:1: ?", "/usr/lib/os-release:1: ?");
        let missing = "it isn't in the backup";
        for (a, b, want, copy) in [
            (first(), second(), "first".into(), None),
            (first(), damaged(), "first".into(), None),
            (text(""), second(), "none".into(), None),
            // One that isn't understood is no reason to take another.
            (odd(), second(), odd_etc.into(), None),
            // The usual thing.
            (link(), second(), "second".into(), None),
            // Then nobody knows which it is: no note is enough for that.
            (gone(), second(), "second".into(), Some(missing)),
            (damaged(), second(), "second".into(), Some("damaged")),
            (dir(), second(), "second".into(), Some(IS_DIR)),
            (damaged(), gone(), etc("damaged"), None),
            (damaged(), odd(), etc("damaged"), None),
            (damaged(), link(), etc("damaged"), None),
            (gone(), damaged(), usr("damaged"), None),
            (link(), damaged(), usr("damaged"), None),
            (gone(), odd(), odd_usr.into(), None),
            (link(), odd(), odd_usr.into(), None),
            (gone(), gone(), "absent".into(), None),
            // Not the same as nothing there, and named after the last link.
            (link(), gone(), etc(LINK_TO_NOTHING), None),
            (gone(), link(), usr(LINK_TO_NOTHING), None),
            (link(), link(), usr(LINK_TO_NOTHING), None),
        ] {
            let case = format!("{a:?}, {b:?}");
            let b = files([("etc/os-release", a), ("usr/lib/os-release", b)]);
            let f = read(&b);
            let given = match &f.os_release {
                Found::Here(os) => os.get("ID").cloned().unwrap_or("none".into()),
                bad => fault(bad),
            };
            assert_eq!((given, f.os_copy.as_deref()), (want, copy), "{case}");
            assert_eq!(f.notes, [], "{case}");
        }
        // A file in no list is the same as one that is known to be absent.
        let f = read(&files([("usr/lib/os-release", second())]));
        assert_eq!(f.os_copy.as_deref(), Some(missing));
        assert_eq!(read(&Backup::default()).os_release, Found::Absent);
    }

    #[test]
    fn which_mdadm_conf() {
        // autorewritten
        let of = |a: Small, b: Small| {
            let paths = ["etc/mdadm/mdadm.conf", "etc/mdadm.conf"];
            read(&files([(paths[0], a), (paths[1], b)])).mdadm
        };
        let array = || text("ARRAY /dev/md0 UUID=1\n");
        assert_eq!(here(&of(Small::Absent, array())).len(), 1);
        assert_eq!(here(&of(link(), array())).len(), 1);
        assert_eq!(here(&of(text(""), array())).len(), 0);
        assert_eq!(
            fault(&of(damaged(), array())),
            "/etc/mdadm/mdadm.conf: damaged"
        );
        assert_eq!(
            fault(&of(link(), Small::Absent)),
            format!("/etc/mdadm/mdadm.conf: {LINK_TO_NOTHING}")
        );
    }

    /// A second copy that can't be read is told, even if the first will do.
    #[test]
    fn a_second_copy_that_cannot_be_read_is_known() {
        // autorewritten
        let mut b = fixture::load("deb");
        b.records.insert("etc/mke2fs.conf".into(), damaged());
        b.files.insert("etc/mdadm.conf".into(), damaged());
        let mke2fs = pair("Mondo's copy of /etc/mke2fs.conf", "damaged");
        let mdadm = pair("/etc/mdadm.conf", "damaged");
        assert_eq!(read(&b).unread, [mke2fs.clone(), mdadm]);
        // Often a link to the first.
        b.files.insert("etc/mdadm.conf".into(), link());
        assert_eq!(read(&b).unread, [mke2fs.clone()]);
        // Nor is another file that says what system it is missed in silence.
        b.files.insert("etc/redhat-release".into(), link());
        b.files.insert("etc/debian_version".into(), damaged());
        let f = read(&b);
        assert_eq!(f.unread, [mke2fs, pair("/etc/debian_version", "damaged")]);
        assert_eq!(f.releases.len(), 0);
    }

    /// All of them, by what the first of each pair is.
    #[test]
    fn which_second_copies_are_missed() {
        // autorewritten
        let releases = RELEASES.map(|path| format!("/{path}"));
        let unread = |first: Option<Small>, second: &Small| -> Vec<String> {
            let mut b = Backup::default();
            for path in ["etc/mke2fs.conf", "etc/raidtab"] {
                b.records.insert(path.into(), second.clone());
                b.files.extend(first.clone().map(|f| (path.into(), f)));
            }
            for path in [
                "etc/mdadm/mdadm.conf",
                "etc/os-release",
                "boot/grub/grubenv",
            ] {
                b.files.extend(first.clone().map(|f| (path.into(), f)));
            }
            let seconds = ["etc/mdadm.conf", "usr/lib/os-release", "boot/grub2/grubenv"];
            for path in seconds.into_iter().chain(RELEASES) {
                b.files.insert(path.into(), second.clone());
            }
            let unread = read(&b).unread.into_iter();
            unread
                .map(|(what, why)| {
                    assert_eq!(why, "damaged");
                    what
                })
                .collect()
        };
        let records = [
            "Mondo's copy of /etc/mke2fs.conf",
            "Mondo's copy of /etc/raidtab",
        ];
        let seconds = [
            "/etc/mdadm.conf",
            "/usr/lib/os-release",
            "/boot/grub2/grubenv",
        ];
        let others = releases.each_ref().map(String::as_str);
        for first in [text("x"), damaged(), dir()] {
            let all = [&records[..], &seconds, &others].concat();
            assert_eq!(unread(Some(first), &damaged()), all);
        }
        // Behind a link it is no second copy, and without a first it is the only one.
        let all = [&records[..], &others].concat();
        assert_eq!(unread(Some(link()), &damaged()), all);
        assert_eq!(unread(Some(Small::Absent), &damaged()), others);
        assert_eq!(unread(None, &damaged()), others);
        for second in [text(""), Small::Absent, link(), dir()] {
            assert_eq!(unread(Some(text("x")), &second), [""; 0]);
        }
    }

    // ---- small files of the system

    #[test]
    fn records_sha256_tells_the_records_apart() {
        // autorewritten
        let mut b = fixture::load("deb");
        let sum = read(&b).records_sha256;
        change(&mut b, "tmp/mountlist.txt", |t| t.replace("ext4", "ext3"));
        assert_ne!(read(&b).records_sha256, sum);

        let two = |cfg: Small, rows: Small| {
            let mut b = Backup::default();
            b.records.insert("tmp/mondorestore.cfg".into(), cfg);
            b.records.insert("tmp/mountlist.txt".into(), rows);
            read(&b).records_sha256
        };
        // Where one file ends counts.
        let sum = sha256::hex(b"\0\0\0\0\0\0\0\x02ab\0\0\0\0\0\0\0\x01c");
        assert_eq!(two(text("ab"), text("c")), sum);
        assert_ne!(two(text("a"), text("bc")), sum);
        // One that can't be used is as one that is empty.
        let empty = sha256::hex(&[0; 16]);
        assert_eq!(two(text(""), text("")), empty);
        assert_eq!(two(damaged(), Small::Absent), empty);
        assert_eq!(read(&Backup::default()).records_sha256, empty);
    }

    #[test]
    fn hostname_is_the_first_row() {
        // autorewritten
        let of = |name: &str| read(&files([("etc/hostname", text(name))])).hostname;
        let longest = "a".repeat(255);
        for (text, name) in [
            ("# x\n\n a.b \nc\n", "a.b"),
            ("A-z_0.9\n", "A-z_0.9"),
            // What comes after it isn't looked at.
            ("a\nx y\n\u{1}\n", "a"),
            (&longest, &longest),
        ] {
            assert_eq!(here(&of(text)), name);
        }
        for text in ["", "\n", "# x\n"] {
            assert_eq!(of(text), Found::Absent);
        }
        assert_eq!(fault(&of("\n a b \n")), "/etc/hostname:2: a b");
        assert_eq!(fault(&of("a/b")), "/etc/hostname:1: a/b");
        assert_eq!(fault(&of("\u{e9}")), "/etc/hostname:1: \u{e9}");
        assert_eq!(fault(&of(" a\u{1} \n")), "/etc/hostname:1:  a\u{1} ");
        let long = format!("/etc/hostname:1: {}", "a".repeat(200));
        assert_eq!(fault(&of(&"a".repeat(256))), long);
    }

    #[test]
    fn releases_are_text_as_it_is() {
        // autorewritten
        let f = read(&files([
            ("etc/debian_version", text(b" 12\x1b\xff\n")),
            ("etc/lsb-release", text("")),
            ("etc/redhat-release", link()),
            ("etc/rocky-release", Small::Absent),
            ("usr/lib/fedora-release", text("Fedora")),
        ]));
        let want = [
            pair("/etc/debian_version", " 12 \u{fffd}\n"),
            pair("/etc/lsb-release", ""),
            pair("/usr/lib/fedora-release", "Fedora"),
        ];
        assert_eq!(f.releases, want.into());
    }

    #[test]
    fn the_devices_of_lvm() {
        // autorewritten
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

        let of = |t: &str| read(&files([(path, text(t))])).lvm_devices;
        let rows = "VERSION=1.1\n\
                    # IDTYPE=comment\n\
                    IDNAME=x\tDEVNAME=/dev/a=b DEVNAME=/dev/c IDTYPE=devname\n\
                    IDTYPE=crypt_uuid DEVNAMES=/dev/d\n\
                    XIDTYPE=y DEVNAME=/dev/e\n\
                    DEVNAME=/dev/f\n";
        let found = of(rows);
        let devices = here(&found).iter();
        let devices: Vec<_> = devices.map(|d| (&d.kind[..], &d.device[..])).collect();
        let want = [("devname", "/dev/a=b"), ("crypt_uuid", ""), ("", "/dev/e")];
        assert_eq!(devices, want);
        // One bad row, and none of them counts.
        assert_eq!(fault(&of("IDTYPE=a\n\u{1}\n")), format!("/{path}:2: \u{1}"));
    }

    // ---- GRUB and the ESP

    #[test]
    fn which_setting_of_grub_is_in_force() {
        // autorewritten
        let mut b = files([
            ("etc/default/grub", text("A=main\nB=main\nC=main\n")),
            ("etc/default/grub.d/1.cfg", text("A=1\nB=1\n")),
            // A script, which can have a line that sets nothing.
            ("etc/default/grub.d/2.cfg", text("set -e\nB=\n")),
            ("etc/default/grub.d/3.cfg", damaged()),
            ("etc/default/grub.d/4.cfg", Small::Absent),
        ]);
        let f = read(&b);
        let settings = f.grub_settings().map(|(file, set)| (file, set.len()));
        let want = [
            ("/etc/default/grub", 3),
            ("/etc/default/grub.d/1.cfg", 2),
            ("/etc/default/grub.d/2.cfg", 1),
        ];
        assert!(settings.eq(want.map(|(file, n)| (file.to_owned(), n))));
        for (key, file, value) in [
            ("A", "/etc/default/grub.d/1.cfg", "1"),
            ("B", "/etc/default/grub.d/2.cfg", ""),
            ("C", "/etc/default/grub", "main"),
        ] {
            assert_eq!(f.grub_setting(key), Some((file.into(), value)));
        }
        assert_eq!(f.grub_setting("D"), None);
        assert_eq!(keys(&f.grub_drop_ins), ["1.cfg", "2.cfg", "3.cfg", "4.cfg"]);

        b.files.insert("etc/default/grub".into(), damaged());
        assert_eq!(read(&b).grub_setting("C"), None);
    }

    #[test]
    fn which_file_of_grub_could_have_another_value() {
        // autorewritten
        let odd = "GRUB_\nGRUB_MAIN=1\n# GRUB_NOTE=1\nGRUB_LONG_NAME=1\n";
        let mut b = files([
            ("etc/default/grub", text(odd)),
            ("etc/default/grub.d/1.cfg", text("GRUB_KNOWN=1\n")),
            ("etc/default/grub.d/2.cfg", Small::Absent),
        ]);
        let unread = |b: &Backup, key: &str| read(b).grub_unread(key);
        let main = Some("/etc/default/grub".to_owned());
        // Its text is there to look at, but for the comments.
        assert_eq!(unread(&b, "GRUB_MAIN"), main);
        assert_eq!(unread(&b, "GRUB_LONG"), main);
        assert_eq!(unread(&b, "GRUB_NOTE"), None);
        // Of one that can't be read nobody knows, unless a later file has the key.
        b.files.insert("etc/default/grub".into(), damaged());
        assert_eq!(unread(&b, "GRUB_NOTE"), main);
        assert_eq!(unread(&b, "GRUB_KNOWN"), None);
        let path = "etc/default/grub.d/3.cfg";
        b.files.insert(path.into(), damaged());
        assert_eq!(unread(&b, "GRUB_KNOWN"), Some(format!("/{path}")));
        b.files.insert(path.into(), text("GRUB_\n"));
        assert_eq!(unread(&b, "GRUB_KNOWN"), None);
        assert_eq!(unread(&b, "GRUB_NOTE"), main);
        assert_eq!(unread(&Backup::default(), "GRUB_NOTE"), None);
    }

    /// The first grubenv that is there and no link decides alone.
    #[test]
    fn where_grub_notes_more() {
        // autorewritten
        let of = |a: Option<Small>, b: Small| {
            let mut backup = files([("boot/grub2/grubenv", b)]);
            let a = a.map(|a| ("boot/grub/grubenv".into(), a));
            backup.files.extend(a);
            read(&backup).env_block
        };
        let block = |b: &str| Found::Here(b.to_owned());
        let other = || text("env_block=2\n");
        for (first, want) in [
            (None, block("2")),
            (Some(link()), block("2")),
            (Some(Small::Absent), Found::Absent),
            (Some(text("saved_entry=0\n")), Found::Absent),
            (Some(text("x_env_block=1\n env_block=1\n")), Found::Absent),
            // The first line of that name, also if it says nothing.
            (Some(text("env_block=\nenv_block=1\n")), Found::Absent),
            (
                Some(text("# x\nenv_block=1+8 \r\nenv_block=3\n")),
                block("1+8  "),
            ),
        ] {
            assert_eq!(of(first.clone(), other()), want, "{first:?}");
        }
        assert_eq!(
            fault(&of(Some(damaged()), other())),
            "/boot/grub/grubenv: damaged"
        );
        assert_eq!(of(Some(link()), link()), Found::Absent);
    }

    #[test]
    fn an_esp_at_boot_and_one_without_files() {
        // autorewritten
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

    #[test]
    fn three_esps_and_their_files_in_any_case() {
        // autorewritten
        let csv = text("s\0h\0i\0m\0,\0U\0");
        let mut b = files([
            ("boot/EFI/a/shimx64.efi", Small::Absent),
            ("boot/efi/EFI/Ubuntu/GRUB.cfg", text("insmod lvm\n")),
            ("boot/efi/EFI/Ubuntu/bootx64.CSV", csv),
            ("boot/efi/EFI/Ubuntu/deep/grub.cfg", text("insmod lvm\n")),
            ("boot/efi/EFI/grub.cfg", text("insmod lvm\n")),
            ("efi/EFI/b/BOOTX64.CSV", text("x")),
        ]);
        // Its name is all there is of it.
        b.names.kept.insert("efi/EFI/b/grub.cfg".into(), Some(1));
        let sum = (9, "sum".to_owned());
        b.loaders.insert("boot/EFI/a/shimx64.efi".into(), sum);
        let f = read(&b);
        let mounts: Vec<_> = f.esps.iter().map(|e| e.mount.as_str()).collect();
        assert_eq!(mounts, ["/boot/efi", "/efi", "/boot"]);

        let [first, second, third] = &f.esps[..] else {
            unreachable!()
        };
        assert_eq!((first.files.len(), second.files.len()), (4, 2));
        assert_eq!(
            (&first.files[0].size, &first.files[0].sha256),
            (&None, &None)
        );
        assert_eq!(
            (keys(&first.csv), keys(&first.stubs)),
            (vec!["Ubuntu"], vec!["Ubuntu"])
        );
        assert_eq!(*here(&first.csv["Ubuntu"]), [pair("shim", "U")]);
        assert!(here(&first.stubs["Ubuntu"]).modules.contains("lvm"));
        assert!(fault(&second.csv["b"]).starts_with("BOOTX64.CSV:"));
        assert_eq!(second.stubs["b"], Found::Absent);
        let shim = EspFile {
            path: "EFI/a/shimx64.efi".into(),
            size: Some(9),
            sha256: Some("sum".into()),
        };
        assert_eq!(third.files, [shim]);
        assert!(third.csv.is_empty() && third.stubs.is_empty());
    }

    // ---- what no parser can use

    /// The words of each odd file that can have one of encryption, by its kind.
    #[test]
    fn the_words_of_what_cannot_be_used() {
        // autorewritten
        let settings = "GRUB_\n# GRUB_CMDLINE_LINUX=no\nGRUB_CMDLINE_LINUX=\"rd.luks a=b\"\n";
        let words = "\u{1}rd.luks\n# no\na=b\n";
        // Only the comments say that these lines are another system's.
        let grub = "### BEGIN /etc/grub.d/30_os-prober ###\ninsmod no\n\
                    ### END /etc/grub.d/30_os-prober ###\n\
                    insmod luks\nlinux /vmlinuz rd.luks a=b\n\u{1}\n";
        let mut b = files([
            ("boot/efi/EFI/x/Grub.cfg", text(grub)),
            ("boot/grub/grub.cfg", text(grub)),
            ("boot/grub2/grub.cfg", text(grub)),
            ("boot/loader/entries/x.conf", text(grub)),
            ("etc/crypttab", text(words)),
            ("etc/default/grub", text(settings)),
            ("etc/default/grub.d/x.cfg", text(settings)),
            ("etc/initramfs-tools/conf.d/resume", text(words)),
            ("etc/kernel/cmdline", text(words)),
            ("etc/lvm/devices/system.devices", text(words)),
            ("etc/selinux/config", text(words)),
        ]);
        b.log.cmdline = Found::Here(words.into());
        let f = read(&b);
        let want = [
            ("the log's kernel command line", " rd.luks\na=b\n"),
            ("/boot/efi/EFI/x/Grub.cfg", ""),
            ("/boot/grub/grub.cfg", ""),
            ("/boot/grub2/grub.cfg", ""),
            ("/boot/loader/entries/x.conf", ""),
            (
                "/etc/default/grub",
                "GRUB_\nGRUB_CMDLINE_LINUX=\"rd.luks a=b\"\n",
            ),
            (
                "/etc/default/grub.d/x.cfg",
                "GRUB_\nGRUB_CMDLINE_LINUX=\"rd.luks a=b\"\n",
            ),
            ("/etc/initramfs-tools/conf.d/resume", " rd.luks\na=b\n"),
            ("/etc/kernel/cmdline", " rd.luks\na=b\n"),
            ("/etc/lvm/devices/system.devices", " rd.luks\na=b\n"),
        ];
        assert_eq!(f.unused.len(), want.len(), "{:?}", f.unused);
        let rd_luks = [("rd.luks".into(), None), ("a".into(), Some("b".into()))];
        for (u, (what, text)) in f.unused.iter().zip(want) {
            assert_eq!(u.what, what);
            assert!(u.words.cmdline.iter().eq(&rd_luks), "{u:?}");
            if text.is_empty() {
                let rest = "insmod no\ninsmod luks\nlinux /vmlinuz rd.luks a=b\n \n";
                assert_eq!(u.text, rest);
                assert!(u.words.modules.iter().eq(["luks"]), "{u:?}");
            } else {
                assert_eq!(u.text, text);
                assert!(u.words.modules.is_empty(), "{u:?}");
            }
        }

        // One that can't be read has no words, and one that is good is of use.
        for (path, file) in &mut b.files {
            let odd = path.starts_with("etc/default/");
            *file = if odd { text("GRUB_A=1\n") } else { damaged() };
        }
        b.log.cmdline = Found::Here(b"quiet\n".to_vec());
        assert_eq!(read(&b).unused, []);
    }

    /// An ESP's file is known by the names alone: one with the same directory's name
    /// below the same mount counts too, though it is good.
    #[test]
    fn a_good_file_beside_an_odd_one() {
        // autorewritten
        let good = || text("insmod lvm\n");
        let whats = |stub: Small| -> Vec<String> {
            let b = files([
                ("boot/EFI/grub/grub.cfg", stub),
                ("boot/grub/grub.cfg", good()),
                ("boot/grub/grubenv", good()),
                ("boot/grub2/grub.cfg", good()),
                ("efi/EFI/grub/grub.cfg", good()),
            ]);
            read(&b).unused.into_iter().map(|u| u.what).collect()
        };
        assert_eq!(
            whats(text("\u{1}\n")),
            ["/boot/EFI/grub/grub.cfg", "/boot/grub/grub.cfg"]
        );
        assert_eq!(whats(good()), [""; 0]);
        assert_eq!(whats(damaged()), [""; 0]);
    }

    /// Damage of every kind to every text there is: the parsers may refuse,
    /// and never panic.
    #[test]
    fn no_damage_makes_a_parser_panic() {
        // autorewritten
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
