//! Files for the stick that wait in RAM while it is gone, and the stick
//! seen again (docs/design/rescue-ram.md, R5c and L2).
//!
//! - Run from RAM with the stick pulled, a restore log or a bug report
//!   waits under `/run/backotter/pending/` at its path on the config
//!   partition (report.rs's `keep_pending`).
//! - Before each screen, at most every CHECK_EVERY_S, while files wait,
//!   bko-rescue looks for the stick: a partition the kernel lists
//!   (`/sys/block/*/*/partition`) whose FAT serial and label, read off its
//!   device, are the ones `/run/backotter/config/source.json` records (or,
//!   with no copy made at boot, the ones bko-rescue read off the partition
//!   at start).  Nothing is mounted to look.  Linux only: no other image
//!   runs from RAM.
//! - Found, it offers "Save N files to the stick", once each time the
//!   stick is plugged in.  Yes: the partition is mounted read-write for
//!   this only, each file is written to its own path under `backotter/` by
//!   a temporary file renamed into place, a file of the same name there is
//!   kept (the new one gets `-1`, `-2`, ... before its first dot), the
//!   partition is unmounted, and only then are the waiting copies deleted.
//!   A mount or an unmount that fails deletes none.
//! - A BACKOTTER partition with another serial is never written; a notice
//!   says so, once each time it is plugged in.  Two partitions with the
//!   stick's serial (a copied stick) are not written either.
//! - The save removes nothing on the stick: the reports and logs beyond the
//!   newest are pruned by the next report or log saved there, as before (a
//!   default taken: this save only adds).
//! - `bko-rescue --save-pending` (`save_now`) does the same without asking:
//!   the boot test's way in.

use std::fs;
use std::io::{self, Read as _, Write as _};
use std::os::unix::fs::OpenOptionsExt as _;
use std::path::{Path, PathBuf};

use crate::term::profile::Os;
use crate::text::{cap, Clean};
use crate::ui::{Answer, Chrome, Message, Question, Ui};

use super::report::{self, REPORT_MAX};
use super::strings as s;
use super::sys;
use super::{App, Go};

/// How often, at most, the stick is looked for (seconds).
pub const CHECK_EVERY_S: i64 = 5;

/// The most files that wait: more are left where they are (none are made
/// by bko-rescue).
pub const WAITING_MAX: usize = 64;

/// The deepest folder they wait in, `backotter/` being the first.
const DEPTH_MAX: usize = 8;

/// The most `-N` suffixes tried for a name already on the stick.
pub const SUFFIX_MAX: u32 = 99;

/// The most of a root directory read for its volume label.
const ROOT_DIR_MAX: u64 = 64 * 1024;

/// A FAT file system's identity, read off its device.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FatId {
    /// The volume serial as blkid and bko-holt write it: `3F2A-9C71`.
    pub serial: String,
    /// Its labels: the boot sector's, and the root directory's volume
    /// entry, either of which a rename may have left alone.
    pub labels: Vec<String>,
}

impl FatId {
    /// One of its labels is LABEL (case aside).
    pub fn has_label(&self, label: &str) -> bool {
        self.labels.iter().any(|l| l.eq_ignore_ascii_case(label.trim()))
    }

    /// Its serial is SERIAL and one of its labels LABEL (case aside).
    pub fn is(&self, serial: &str, label: &str) -> bool {
        self.serial.eq_ignore_ascii_case(serial.trim()) && self.has_label(label)
    }
}

fn le16(b: &[u8], at: usize) -> u64 {
    u64::from(u16::from_le_bytes([b[at], b[at + 1]]))
}

fn le32(b: &[u8], at: usize) -> u64 {
    u64::from(u32::from_le_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]]))
}

/// An 11-byte FAT label: printable ASCII (any other byte is `?`), its
/// trailing spaces gone; none when blank or FAT's `NO NAME`.
fn label_of(b: &[u8]) -> Option<String> {
    let text: String = b.iter().map(|&c| if matches!(c, b' '..=b'~') { char::from(c) } else { '?' }).collect();
    let label = text.trim_end();
    (!label.is_empty() && label != "NO NAME").then(|| label.to_string())
}

/// A FAT boot sector B (its first 512 bytes): its serial and boot-sector
/// label, and where its root directory's first entries are (byte offset
/// and length, at most ROOT_DIR_MAX).  None when it isn't a FAT boot
/// sector with an extended signature (the serial's).
pub fn boot_sector(b: &[u8]) -> Option<(FatId, u64, u64)> {
    if b.len() < 512 || b[510..512] != [0x55, 0xAA] {
        return None;
    }
    let (extended_at, root_at, root_len) = fat_layout(b)?;
    let id = extended_id(&b[extended_at..])?;
    Some((id, root_at, root_len.min(ROOT_DIR_MAX)))
}

/// Where the boot sector B says its extended fields are, and its root
/// directory (byte offset and length; FAT32: the first cluster's).  None
/// when its numbers can't be a FAT's.
fn fat_layout(b: &[u8]) -> Option<(usize, u64, u64)> {
    // autorewritten
    let sector_size = le16(b, 11);
    let cluster_sectors = u64::from(b[13]);
    let reserved = le16(b, 14);
    let fats = u64::from(b[16]);
    // (0 is no power of two.)
    if !matches!(sector_size, 512 | 1024 | 2048 | 4096) || !cluster_sectors.is_power_of_two() || reserved == 0 || fats == 0 {
        return None;
    }
    let fat_sectors = le16(b, 22);
    if fat_sectors != 0 {
        let root_entries = le16(b, 17);
        return Some((38, (reserved + fats * fat_sectors) * sector_size, root_entries * 32));
    }
    // FAT32 when the 16-bit FAT size is 0: its extended fields move, and
    // its root directory is in a cluster (the first is number 2).
    let fat_sectors = le32(b, 36);
    let root_cluster = le32(b, 44);
    if fat_sectors == 0 || root_cluster < 2 {
        return None;
    }
    let root_sector = reserved + fats * fat_sectors + (root_cluster - 2) * cluster_sectors;
    Some((66, root_sector * sector_size, cluster_sectors * sector_size))
}

/// The identity in a boot sector's extended fields B: the signature, the
/// serial, the label.
fn extended_id(b: &[u8]) -> Option<FatId> {
    let label = match b[0] {
        0x29 => label_of(&b[5..16]),
        // 0x28 has a serial but no label.
        0x28 => None,
        _ => return None,
    };
    let n = le32(b, 1);
    Some(FatId { serial: format!("{:04X}-{:04X}", n >> 16, n & 0xFFFF), labels: label.into_iter().collect() })
}

/// The volume label in root directory entries B: the first entry with the
/// volume-label attribute that isn't a long name's or deleted, before the
/// end mark.
pub fn dir_label(b: &[u8]) -> Option<String> {
    const END: u8 = 0x00;
    const DELETED: u8 = 0xE5;
    const LONG_NAME: u8 = 0x0F;
    let is_label = |attr: u8| attr != LONG_NAME && attr & 0x08 != 0 && attr & 0x10 == 0;
    // A first byte 0x05 stands for 0xE5: `?` in the label either way.
    b.chunks_exact(32).take_while(|e| e[0] != END).find(|e| e[0] != DELETED && is_label(e[11])).and_then(|e| label_of(&e[..11]))
}

/// DEV's FAT identity, read off the device (no mount): its boot sector,
/// then its root directory's first entries for the label there.  A root
/// directory that can't be read adds none.
pub fn read_fat_id(dev: &Path) -> Option<FatId> {
    // autorewritten
    let mut f = fs::File::open(dev).ok()?;
    let mut b = [0u8; 512];
    f.read_exact(&mut b).ok()?;
    let (mut id, root_at, root_len) = boot_sector(&b)?;
    // Compared whole, not by `has_label`, which trims what it looks for.
    if let Some(label) = root_label(f, root_at, root_len) {
        if !id.labels.iter().any(|l| l.eq_ignore_ascii_case(&label)) {
            id.labels.push(label);
        }
    }
    Some(id)
}

/// The volume label in the root directory entries at AT in F, LEN bytes of
/// them; none when they can't be read.
fn root_label(mut f: fs::File, at: u64, len: u64) -> Option<String> {
    use std::io::{Seek as _, SeekFrom};
    if len == 0 {
        return None;
    }
    f.seek(SeekFrom::Start(at)).ok()?;
    let mut entries = Vec::new();
    f.take(len).read_to_end(&mut entries).ok()?;
    dir_label(&entries)
}

/// A kernel's name for a partition, as a device path takes it.
fn plain_part(n: &str) -> bool {
    !n.is_empty() && n.len() <= 64 && !n.starts_with('.') && n.bytes().all(|b| b.is_ascii_alphanumeric() || b"_-.".contains(&b))
}

/// The partitions SYS_BLOCK (`/sys/block`) lists, as `/dev/NAME`: each
/// disk's entries that have a `partition` file.  Sorted, at most 256.
pub fn partitions_in(sys_block: &Path) -> Vec<PathBuf> {
    // autorewritten
    let mut devs = Vec::new();
    let Ok(disks) = fs::read_dir(sys_block) else { return devs };
    for disk in disks.flatten() {
        let Ok(entries) = fs::read_dir(disk.path()) else { continue };
        for e in entries.flatten() {
            let Ok(name) = e.file_name().into_string() else { continue };
            if plain_part(&name) && e.path().join("partition").is_file() {
                devs.push(Path::new("/dev").join(name));
            }
        }
    }
    devs.sort();
    devs.truncate(256);
    devs
}

/// A file that waits for the stick: its path on the config partition
/// (`backotter/...`) and in RAM.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Waiting {
    pub rel: String,
    pub path: PathBuf,
}

/// A name a waiting file or folder may have: ours are stamps, install IDs
/// and words (`20261123T142630Z.log.gz`, `bko-report-...txt`).
fn plain_name(n: &str) -> bool {
    !n.is_empty() && n.len() <= 128 && !n.starts_with('.') && n.bytes().all(|b| b.is_ascii_alphanumeric() || b"_-.".contains(&b))
}

/// The files that wait under BASE (the pending folder), each under
/// `backotter/`: regular files of plain names in folders of plain names,
/// no link followed, each at most REPORT_MAX bytes; sorted, at most
/// WAITING_MAX.
pub fn waiting(base: &Path) -> Vec<Waiting> {
    let mut found = Vec::new();
    let top = base.join("backotter");
    if fs::symlink_metadata(&top).is_ok_and(|m| m.is_dir()) {
        add_waiting(&top, "backotter", 1, &mut found);
    }
    found
}

/// The files that wait in DIR, which is REL on the partition and the
/// DEPTH-th folder down, and in its folders, added to FOUND.
fn add_waiting(dir: &Path, rel: &str, depth: usize, found: &mut Vec<Waiting>) {
    // autorewritten
    let Ok(entries) = fs::read_dir(dir) else { return };
    let mut names: Vec<String> = entries.flatten().filter_map(|e| e.file_name().into_string().ok()).filter(|n| plain_name(n)).collect();
    names.sort();
    for name in names {
        if found.len() >= WAITING_MAX {
            return;
        }
        let path = dir.join(&name);
        let rel = format!("{rel}/{name}");
        let Ok(m) = fs::symlink_metadata(&path) else { continue };
        if m.is_dir() && depth < DEPTH_MAX {
            add_waiting(&path, &rel, depth + 1, found);
        } else if m.is_file() && m.len() <= REPORT_MAX {
            found.push(Waiting { rel, path });
        }
    }
}

/// Whether PATH is there (a link counts).
fn there(p: &Path) -> bool {
    fs::symlink_metadata(p).is_ok()
}

/// NAME with `-N` before its first dot (not a leading one):
/// `bko-report-20261123-142630-1.txt`, `20261123T142630Z-2.log.gz`.
pub fn suffixed(name: &str, n: u32) -> String {
    let dot = name.char_indices().skip(1).find(|(_, c)| *c == '.').map_or(name.len(), |(i, _)| i);
    let (stem, ext) = name.split_at(dot);
    format!("{stem}-{n}{ext}")
}

/// NAME, or the first `suffixed` name that isn't in DIR: None when all
/// SUFFIX_MAX are.
pub fn free_name(dir: &Path, name: &str) -> Option<String> {
    first_free(dir, |n| if n == 0 { name.to_string() } else { suffixed(name, n) })
}

/// The first of the names NAMED gives for 0 to SUFFIX_MAX that isn't in
/// DIR.
fn first_free(dir: &Path, named: impl Fn(u32) -> String) -> Option<String> {
    (0..=SUFFIX_MAX).map(named).find(|name| !there(&dir.join(name)))
}

/// SRC written into DIR (made if missing) as NAME, or a free `-N` name
/// there, by a new temporary file renamed into place, synced, DIR synced:
/// the name it got.
pub fn put(src: &Path, dir: &Path, name: &str) -> io::Result<String> {
    // autorewritten
    let bytes = read_to_put(src)?;
    fs::create_dir_all(dir)?;
    let name = free_name(dir, name).ok_or_else(|| io::Error::other("every free name is taken"))?;
    let tmp_name = |n| if n == 0 { format!(".{name}.tmp") } else { format!(".{name}.tmp-{n}") };
    let tmp = dir.join(first_free(dir, tmp_name).ok_or_else(|| io::Error::other("no temporary name is free"))?);
    if let Err(e) = write_synced(&tmp, &bytes).and_then(|()| rename_to_new(&tmp, &dir.join(&name))) {
        let _ = fs::remove_file(&tmp);
        return Err(e);
    }
    // The file itself is synced: a folder that can't be is no failure.
    if let Ok(d) = fs::File::open(dir) {
        let _ = d.sync_all();
    }
    Ok(name)
}

/// SRC's bytes, unless it is over REPORT_MAX (it may have grown since it
/// was listed).
fn read_to_put(src: &Path) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    fs::File::open(src)?.take(REPORT_MAX + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > REPORT_MAX {
        return Err(io::Error::other("over the size the stick takes for one file"));
    }
    Ok(bytes)
}

/// BYTES in the new file PATH, 0600, synced and closed.
fn write_synced(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut f = fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(path)?;
    f.write_all(bytes)?;
    f.sync_all()
}

/// FROM renamed TO, unless something of that name is there by now.  Looked
/// for just before the rename: only what comes between the two is replaced.
fn rename_to_new(from: &Path, to: &Path) -> io::Result<()> {
    if there(to) {
        return Err(io::Error::other("a file of that name came in the meantime"));
    }
    fs::rename(from, to)
}

/// The empty folders under DIR removed, DIR's too (each a pending
/// folder of ours).
fn prune_empty(dir: &Path) {
    for e in fs::read_dir(dir).into_iter().flatten().flatten() {
        if e.file_type().is_ok_and(|t| t.is_dir()) {
            prune_empty(&e.path());
        }
    }
    // One that still holds something isn't removed: this fails.
    let _ = fs::remove_dir(dir);
}

/// What a save of the waiting files did.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Saved {
    /// Each file saved: its path on the stick.
    pub saved: Vec<String>,
    /// Each file that couldn't be: its path on the partition, and why.
    pub failed: Vec<(String, String)>,
    /// Why nothing was saved (the mount failed), or why the waiting copies
    /// were all kept although written (the unmount failed).
    pub mount: Option<String>,
    pub unmount: Option<String>,
    /// Why the partition wasn't written at all: it isn't (or is no longer)
    /// the stick this system was started from, checked again right before
    /// the mount and right after it, or a stick tool runs.
    pub refused: Option<String>,
}

impl Saved {
    /// Files were saved, every one, and nothing went wrong.
    pub fn all(&self) -> bool {
        self.failed.is_empty() && self.mount.is_none() && self.unmount.is_none() && self.refused.is_none() && !self.saved.is_empty()
    }

    fn not_mounted(why: String) -> Saved {
        Saved { mount: Some(why), ..Saved::default() }
    }

    fn refused(why: String) -> Saved {
        Saved { refused: Some(why), ..Saved::default() }
    }
}

/// bko-stick-lib's `stick_lock` file: held (flock) while bko-stick-backup,
/// bko-stick-restore or bko-realworld-1a runs, each of which mounts the
/// stick's partitions (the console's check, by /proc/locks, is the same).
pub const STICK_LOCK: &str = "/run/backotter/stick.lock";

/// Whether /proc/locks LOCKS holds a lock on inode INO (`MAJ:MIN:INO `).
pub fn lock_held(locks: &[u8], ino: u64) -> bool {
    String::from_utf8_lossy(locks).contains(&format!(":{ino} "))
}

/// Where the stick is, as looked for.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Look {
    /// The serial and label it is looked for by: none, none is looked for.
    pub want: Option<(String, String)>,
    /// The partitions with that serial and label.
    pub same: Vec<String>,
    /// The partitions with that label and another serial: (device, serial).
    pub other: Vec<(String, String)>,
}

impl Look {
    /// Every (device, serial) with the label: what has been plugged in.
    /// The stick's own come first (`stick_back` relies on it), its serial
    /// in capitals.
    fn present(&self) -> Vec<(String, String)> {
        let serial = self.want.as_ref().map(|(serial, _)| serial.to_ascii_uppercase()).unwrap_or_default();
        let same = self.same.iter().map(|dev| (dev.clone(), serial.clone()));
        same.chain(self.other.iter().cloned()).collect()
    }
}

/// The stick's serial and label in the source.json SOURCE: each there, and
/// at most 64 bytes.
fn identity_in(source: &[u8]) -> Option<(String, String)> {
    let v = crate::json::parse(std::str::from_utf8(source).ok()?).ok()?;
    let field = |key| v.get_str(key).filter(|x| !x.is_empty() && x.len() <= 64).map(str::to_string);
    Some((field("fat_serial")?, field("label")?))
}

/// FILES written on the partition mounted at MNT, each at its own path:
/// what was saved and what wasn't, and the waiting copies of those saved.
fn put_all<'a>(files: &'a [Waiting], mnt: &Path) -> (Saved, Vec<&'a Path>) {
    // autorewritten
    let mut r = Saved::default();
    let mut copies = Vec::new();
    for f in files {
        let (dir, name) = f.rel.rsplit_once('/').unwrap_or(("", &f.rel));
        match put(&f.path, &mnt.join(dir), name) {
            Ok(name) => {
                r.saved.push(format!("{dir}/{name}"));
                copies.push(f.path.as_path());
            }
            Err(e) => r.failed.push((f.rel.clone(), e.to_string())),
        }
    }
    (r, copies)
}

impl App {
    /// The serial and label of the stick this system was started from:
    /// the copy made at boot's source.json, else what bko-rescue read off
    /// the partition at start (`Stick::fat_id`).
    fn stick_identity(&self) -> Option<(String, String)> {
        let source = self.sys.read(Path::new(sys::RAM_COPY_SOURCE), 64 * 1024);
        source.and_then(|b| identity_in(&b)).or_else(|| {
            let id = self.stick.as_ref()?.fat_id.as_ref()?;
            Some((id.serial.clone(), id.labels.first()?.clone()))
        })
    }

    /// The stick looked for among the partitions, by `stick_identity`.
    pub(crate) fn look_for_stick(&self) -> Look {
        // autorewritten
        let mut look = Look { want: self.stick_identity(), ..Look::default() };
        let Some((serial, label)) = &look.want else { return look };
        for dev in self.sys.partitions() {
            let Some(id) = self.sys.fat_id(&dev).filter(|id| id.has_label(label)) else { continue };
            let dev = dev.display().to_string();
            if id.is(serial, label) {
                look.same.push(dev);
            } else {
                look.other.push((dev, id.serial));
            }
        }
        look
    }

    /// Whether a stick tool runs: `STICK_LOCK` is held.
    pub(crate) fn stick_tool_running(&self) -> bool {
        use std::os::unix::fs::MetadataExt as _;
        let Ok(lock) = fs::symlink_metadata(STICK_LOCK) else { return false };
        self.sys.read(Path::new("/proc/locks"), 4 << 20).is_some_and(|locks| lock_held(&locks, lock.ino()))
    }

    /// The waiting files saved on the partition DEV, mounted read-write
    /// for this only; each waiting copy deleted once the partition is
    /// unmounted.  DEV is checked again right before the mount (the stick
    /// may have been swapped while the question was up) and right after it
    /// (swapped between that check and the mount): unless it is the one
    /// partition with the stick's serial and label, nothing is written.
    pub(crate) fn save_pending(&mut self, dev: &str) -> Saved {
        // autorewritten
        let base = self.sys.pending_base();
        let files = waiting(&base);
        let (serial, label) = match self.check_before_mount(dev) {
            Ok(want) => want,
            Err(why_not) => return why_not,
        };
        let mnt = self.session.path("pending-mnt");
        if let Err(e) = sys::own_dir(&mnt, None) {
            return Saved::not_mounted(e.to_string());
        }
        let (mount, umount) = report::mount_argv(self.wh.os, dev, &mnt);
        if let Err(e) = report::run_argv(self, &mount) {
            let _ = fs::remove_dir(&mnt);
            return Saved::not_mounted(e);
        }
        // What is mounted is what DEV is now: still the stick, or unmounted
        // unwritten.
        if !self.sys.fat_id(Path::new(dev)).is_some_and(|id| id.is(&serial, &label)) {
            let unmount = report::run_argv(self, &umount).err();
            if unmount.is_none() {
                let _ = fs::remove_dir(&mnt);
            }
            return Saved { unmount, ..Saved::refused(s::pending_not_the_stick(dev)) };
        }
        let (mut r, copies) = put_all(&files, &mnt);
        r.unmount = report::run_argv(self, &umount).err();
        let _ = fs::remove_dir(&mnt);
        // Not unmounted, the stick's files may not all be written: every
        // waiting copy is kept.
        if r.unmount.is_none() {
            for copy in copies {
                let _ = fs::remove_file(copy);
            }
            prune_empty(&base.join("backotter"));
        }
        r
    }

    /// The stick's serial and label, when DEV may be mounted: no stick tool
    /// runs, and DEV is the one partition that has them.  Else the save's
    /// result, nothing done.
    fn check_before_mount(&self, dev: &str) -> Result<(String, String), Saved> {
        // autorewritten
        if !report::plain_dev(dev) {
            return Err(Saved::not_mounted(format!("{dev} isn't a device")));
        }
        if self.stick_tool_running() {
            return Err(Saved::refused(s::PENDING_STICK_TOOL.to_string()));
        }
        let look = self.look_for_stick();
        match look.want {
            Some(want) if look.same == [dev] => Ok(want),
            _ => Err(Saved::refused(s::pending_not_the_stick(dev))),
        }
    }
}

/// What has been offered or noticed, and when the stick was last looked
/// for.
#[derive(Clone, Debug, Default)]
pub struct Watch {
    pub last: Option<i64>,
    /// (device, serial) already asked or told about, while it stays in.
    pub told: Vec<(String, String)>,
}

impl Watch {
    /// Whether the stick is to be looked for at NOW, which is then the last
    /// time it was: at most every CHECK_EVERY_S, or when the clock went back.
    fn due(&mut self, now: i64) -> bool {
        if self.last.is_some_and(|t| (0..CHECK_EVERY_S).contains(&(now - t))) {
            return false;
        }
        self.last = Some(now);
        true
    }
}

/// "1 file", "3 files".
fn files(n: usize) -> String {
    match n {
        1 => "1 file".to_string(),
        n => format!("{n} files"),
    }
}

/// Where answer A leads: None, on to the screen, unless it is one for the
/// app itself (the shell, plain mode, quit).
fn elsewhere<T>(a: Answer<T>) -> Option<Go> {
    match a {
        Answer::Ok(_) | Answer::Back | Answer::Button(_) => None,
        Answer::Shell | Answer::Plain | Answer::Quit => Some(Go::of(a)),
    }
}

/// A notice about the stick, and where its answer leads.
fn tell(ui: &mut dyn Ui, title: &str, text: &str) -> Option<Go> {
    elsewhere(ui.message(&Message::new(Chrome::ours(s::SCR_STICK, title), Clean::text(text, cap::PROBLEM))))
}

/// The one partition the stick is at, by LOOK.  Else the lines that say why
/// there is none; WAIT: "N files wait in DIR".
fn only_stick<'a>(look: &'a Look, wait: &str) -> Result<&'a str, Vec<String>> {
    // autorewritten
    let Some((serial, label)) = &look.want else {
        return Err(vec![format!("{wait}, and nothing says which stick this system was started from ({} is missing)", sys::RAM_COPY_SOURCE)]);
    };
    match look.same.as_slice() {
        [dev] => Ok(dev),
        [] => {
            let gone = format!("{wait}; the stick this system was started from ({label}, serial {serial}) isn't plugged in");
            let others = look.other.iter().map(|(dev, serial)| format!("another stick's partition, {dev}, serial {serial}: never written"));
            Err(std::iter::once(gone).chain(others).collect())
        }
        more => Err(vec![format!("{wait}; two partitions have this stick's serial {serial} ({}): neither is written", more.join(", "))]),
    }
}

/// What the save R on DEV did, as `--save-pending`'s lines.
fn saved_lines(r: &Saved, dev: &str, dir: &str) -> Vec<String> {
    let saved = r.saved.iter().map(|p| format!("saved {p} on {dev}"));
    let failed = r.failed.iter().map(|(p, why)| format!("not saved {p}: {why}"));
    let refused = r.refused.iter().map(|e| format!("{dev} not written: {e}; nothing saved"));
    let mount = r.mount.iter().map(|e| format!("{dev} couldn't be mounted: {e}; nothing saved"));
    let unmount = r.unmount.iter().map(|e| format!("{dev} couldn't be unmounted: {e}; the copies in {dir} are kept"));
    saved.chain(failed).chain(refused).chain(mount).chain(unmount).collect()
}

/// What the save R did, as its result screen's title and words.
fn saved_words(r: &Saved, dir: &str) -> (&'static str, String) {
    // autorewritten
    let line = |e: &str| Clean::line(e, cap::LOG_LINE).as_str().to_string();
    let mut text = if let Some(e) = &r.refused {
        s::pending_refused(&line(e), dir)
    } else if let Some(e) = &r.mount {
        s::pending_mount_failed(&line(e), dir)
    } else {
        let saved = (!r.saved.is_empty()).then(|| s::pending_saved(&files(r.saved.len()), &r.saved.join("\n  ")));
        let failed = r.failed.iter().map(|(p, why)| s::pending_failed(p, &line(why), dir));
        saved.into_iter().chain(failed).collect::<Vec<_>>().join("\n")
    };
    if let Some(e) = &r.unmount {
        // On a line of its own, even with nothing said before it.
        text.push('\n');
        text.push_str(&s::pending_unmount_failed(&line(e), dir));
    }
    (if r.all() { s::PENDING_SAVED_TITLE } else { s::PENDING_NOT_SAVED_TITLE }, text)
}

impl App {
    /// Before a screen (docs/design/rescue-ram.md, L2): while files wait for
    /// the stick, at most every CHECK_EVERY_S, the stick looked for, and
    /// offered the files when it is back; another stick's notice.  None to
    /// go on to the screen, else where to.
    pub(crate) fn stick_back(&mut self, ui: &mut dyn Ui) -> Option<Go> {
        // autorewritten
        // Not in a dry run, which writes nothing, nor while a restore runs.
        if self.wh.os != Os::Linux || self.opts.dry_run || self.restore.as_ref().is_some_and(|r| r.run.is_some()) {
            return None;
        }
        if !self.watch.due(self.sys.now()) {
            return None;
        }
        let n = waiting(&self.sys.pending_base()).len();
        if n == 0 {
            self.watch.told.clear();
            return None;
        }
        // A stick tool runs (it mounts the stick): offered once it ends.
        if self.stick_tool_running() {
            return None;
        }
        let look = self.look_for_stick();
        // Unplugged since: told again when it comes back.
        let present = look.present();
        self.watch.told.retain(|k| present.contains(k));
        let (want, _) = look.want.as_ref()?;
        let (count, dir) = (files(n), self.sys.pending_base().display().to_string());
        if look.same.len() > 1 {
            // `present` has these first.
            let same = &present[..look.same.len()];
            if same.iter().all(|k| self.watch.told.contains(k)) {
                return None;
            }
            self.watch.told.extend_from_slice(same);
            return tell(ui, s::PENDING_TWO_TITLE, &s::pending_two(&look.same.join(", "), &count, &dir));
        }
        // One notice a look: the next stick's comes with the next look.
        let new = present.into_iter().find(|k| !self.watch.told.contains(k))?;
        self.watch.told.push(new.clone());
        let (dev, serial) = new;
        if look.same.contains(&dev) {
            return self.offer_pending(ui, &dev, &count, &dir);
        }
        tell(ui, s::OTHER_STICK_TITLE, &s::other_stick(&dev, &serial, &want.to_ascii_uppercase(), &count, &dir))
    }

    /// The stick this system was started from is back, as DEV, and COUNT
    /// ("3 files") wait in DIR: "Save 3 files to the stick", and what the
    /// save did.
    fn offer_pending(&mut self, ui: &mut dyn Ui, dev: &str, count: &str, dir: &str) -> Option<Go> {
        // autorewritten
        let mut q = Question::new(Chrome::ours(s::SCR_STICK, s::STICK_BACK_TITLE), Clean::text(&s::stick_back(dev, count, dir), cap::PROBLEM));
        q.yes = Clean::line(&s::btn_save_files(count), cap::LINE);
        q.no = Clean::ours(s::BTN_NOT_NOW);
        let a = ui.yes_no(&q);
        if a != Answer::Ok(true) {
            return elsewhere(a);
        }
        let (title, text) = saved_words(&self.save_pending(dev), dir);
        tell(ui, title, &text)
    }

    /// `bko-rescue --save-pending`: the waiting files saved on the stick
    /// this system was started from, when it is plugged in, without
    /// asking.  Its lines and exit status: 0 when nothing waits or all
    /// were saved, 1 otherwise.
    pub(crate) fn save_now(&mut self) -> (Vec<String>, i32) {
        // autorewritten
        let dir = self.sys.pending_base().display().to_string();
        if self.wh.os != Os::Linux {
            return (vec!["only the Linux image runs from RAM: nothing waits for its stick".to_string()], 0);
        }
        let n = waiting(&self.sys.pending_base()).len();
        if n == 0 {
            return (vec![format!("nothing waits in {dir}")], 0);
        }
        let look = self.look_for_stick();
        let dev = match only_stick(&look, &format!("{} wait in {dir}", files(n))) {
            Ok(dev) => dev,
            Err(lines) => return (lines, 1),
        };
        let r = self.save_pending(dev);
        (saved_lines(&r, dev, &dir), i32::from(!r.all()))
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::os::unix::fs::{symlink, DirBuilderExt as _, PermissionsExt as _};
    use std::rc::Rc;

    use super::super::stick::Stick;
    use super::super::{Opts, Where};
    use super::*;
    use crate::secret::Secret;
    use crate::testkit::{fuzz_cases, Rng};
    use crate::ui::{self, Reply, Scripted};

    /// A test's own folder, 0700, removed when the test ends.
    struct Dir(PathBuf);

    impl Dir {
        fn new(test: &str) -> Dir {
            let d = std::env::temp_dir().join(format!("bko-rescue-pending-{test}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&d);
            fs::DirBuilder::new().mode(0o700).create(&d).unwrap();
            Dir(d)
        }

        /// The file REL in it, its folders made.
        fn file(&self, rel: &str, body: &str) -> PathBuf {
            let p = self.0.join(rel);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(&p, body).unwrap();
            p
        }

        fn text(&self, rel: &str) -> String {
            fs::read_to_string(self.0.join(rel)).unwrap_or_else(|e| panic!("{rel}: {e}"))
        }
    }

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    /// The names in DIR, sorted.
    fn names(dir: &Path) -> Vec<String> {
        let mut v: Vec<String> = fs::read_dir(dir).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
        v.sort();
        v
    }

    /// The paths that wait under BASE.
    fn rels(base: &Path) -> Vec<String> {
        waiting(base).into_iter().map(|w| w.rel).collect()
    }

    fn fat(serial: &str, labels: &[&str]) -> FatId {
        FatId { serial: serial.into(), labels: labels.iter().map(|l| l.to_string()).collect() }
    }

    fn key(dev: &str, serial: &str) -> (String, String) {
        (dev.to_string(), serial.to_string())
    }

    // ---- A FAT file system's identity ----

    /// A FAT boot sector: FAT32 when FAT32 (root cluster 2), else FAT16.
    fn boot(fat32: bool, serial: u32, label: &[u8; 11]) -> Vec<u8> {
        // autoreviewed: original kept
        let mut b = vec![0u8; 512];
        b[11..13].copy_from_slice(&512u16.to_le_bytes());
        b[13] = 4;
        b[14..16].copy_from_slice(&(if fat32 { 32u16 } else { 4u16 }).to_le_bytes());
        b[16] = 2;
        if fat32 {
            b[36..40].copy_from_slice(&100u32.to_le_bytes());
            b[44..48].copy_from_slice(&2u32.to_le_bytes());
            b[66] = 0x29;
            b[67..71].copy_from_slice(&serial.to_le_bytes());
            b[71..82].copy_from_slice(label);
        } else {
            b[17..19].copy_from_slice(&512u16.to_le_bytes());
            b[22..24].copy_from_slice(&50u16.to_le_bytes());
            b[38] = 0x29;
            b[39..43].copy_from_slice(&serial.to_le_bytes());
            b[43..54].copy_from_slice(label);
        }
        b[510] = 0x55;
        b[511] = 0xAA;
        b
    }

    /// `boot` with BYTES put AT.
    fn boot_with(fat32: bool, at: usize, bytes: &[u8]) -> Vec<u8> {
        let mut b = boot(fat32, 1, b"BACKOTTER  ");
        b[at..at + bytes.len()].copy_from_slice(bytes);
        b
    }

    fn entry(name: &[u8; 11], attr: u8) -> Vec<u8> {
        let mut e = vec![0u8; 32];
        e[..11].copy_from_slice(name);
        e[11] = attr;
        e
    }

    #[test]
    fn an_identity_matched() {
        let id = fat("3F2A-9C71", &["OLD NAME", "BackOtter"]);
        assert!(id.has_label("OLD NAME") && id.has_label("BACKOTTER") && id.has_label(" backotter\n"));
        assert!(!id.has_label("BACKOTTE") && !id.has_label("BACKOTTER2") && !id.has_label(""));
        assert!(id.is("3F2A-9C71", "BACKOTTER") && id.is(" 3f2a-9c71\n", "old name"));
        assert!(!id.is("3F2A-9C72", "BACKOTTER"), "another serial");
        assert!(!id.is("3F2A-9C71", "EFI"), "another label");
        assert!(!fat("3F2A-9C71", &[]).is("3F2A-9C71", ""), "no label");
    }

    #[test]
    fn boot_sectors() {
        // autorewritten
        // Reserved 32 + 2 FATs of 100, cluster 2: sector 232; one cluster of 4.
        assert_eq!(boot_sector(&boot(true, 0x3F2A_9C71, b"BACKOTTER  ")), Some((fat("3F2A-9C71", &["BACKOTTER"]), 232 * 512, 4 * 512)));
        // Reserved 4 + 2 FATs of 50; 512 entries of 32 bytes.
        assert_eq!(boot_sector(&boot(false, 0x0000_00AB, b"BACKOTTER  ")), Some((fat("0000-00AB", &["BACKOTTER"]), 104 * 512, 512 * 32)));
        // Only the first 512 bytes count.
        let mut b = boot(true, 1, b"BACKOTTER  ");
        b.extend([0xFF; 512]);
        assert_eq!(boot_sector(&b), boot_sector(&b[..512]));
        // A root directory that isn't in the first cluster.
        assert_eq!(boot_sector(&boot_with(true, 44, &[5, 0, 0, 0])).unwrap().1, (232 + 3 * 4) * 512);
    }

    #[test]
    fn a_boot_sectors_label() {
        // autorewritten
        let label = |l: &[u8; 11]| {
            let ids = [true, false].map(|fat32| boot_sector(&boot(fat32, 1, l)).unwrap().0);
            assert_eq!(ids[0], ids[1], "FAT32 and FAT16");
            ids[0].labels.clone()
        };
        assert_eq!(label(b"ELEVENCHARS"), ["ELEVENCHARS"]);
        assert_eq!(label(b" A  B      "), [" A  B"]);
        assert_eq!(label(b"A\x1fB~\x7f\x80\xe5\0\0\0\0"), ["A?B~???????"]);
        assert_eq!(label(b"no name    "), ["no name"]);
        assert!(label(b"NO NAME    ").is_empty() && label(b"           ").is_empty());
        // The signature 0x28: a serial, and no label whatever is there.
        for (fat32, at) in [(true, 66), (false, 38)] {
            assert_eq!(boot_sector(&boot_with(fat32, at, &[0x28])).unwrap().0, fat("0000-0001", &[]));
        }
    }

    #[test]
    fn not_a_fat_boot_sector() {
        // autorewritten
        let none = |fat32: bool, at: usize, bytes: &[u8], what: &str| assert_eq!(boot_sector(&boot_with(fat32, at, bytes)), None, "FAT32 {fat32}: {what}");
        for fat32 in [true, false] {
            none(fat32, 510, &[0x54], "the end mark's first byte");
            none(fat32, 511, &[0], "the end mark's second byte");
            for size in [0u16, 7, 256, 513, 1536, 8192, 0x8000] {
                none(fat32, 11, &size.to_le_bytes(), "the sector size");
            }
            for sectors in [0, 3, 129, 255] {
                none(fat32, 13, &[sectors], "sectors in a cluster");
            }
            none(fat32, 14, &[0, 0], "nothing reserved");
            none(fat32, 16, &[0], "no FAT");
            for sig in [0, 0x27, 0x2A, 0xFF] {
                none(fat32, if fat32 { 66 } else { 38 }, &[sig], "no extended signature");
            }
        }
        none(true, 36, &[0; 4], "a FAT of no sector");
        for cluster in [0, 1] {
            none(true, 44, &[cluster, 0, 0, 0], "a root cluster before the first");
        }
        assert_eq!(boot_sector(&[]), None);
        assert_eq!(boot_sector(&boot(true, 1, b"BACKOTTER  ")[..511]), None);
    }

    #[test]
    fn where_the_root_directory_is() {
        // autorewritten
        let root = |b: &[u8]| boot_sector(b).map(|(_, at, len)| (at, len)).unwrap();
        for size in [512u16, 1024, 2048, 4096] {
            let bytes = u64::from(size);
            assert_eq!(root(&boot_with(true, 11, &size.to_le_bytes())), (232 * bytes, 4 * bytes));
            assert_eq!(root(&boot_with(false, 11, &size.to_le_bytes())), (104 * bytes, 512 * 32));
        }
        for sectors in [1u8, 2, 8, 64, 128] {
            assert_eq!(root(&boot_with(true, 13, &[sectors])), (232 * 512, u64::from(sectors) * 512));
        }
        // At most 64 KiB of it.
        for (entries, len) in [(0u16, 0), (1, 32), (2047, 2047 * 32), (2048, 65536), (2049, 65536), (0xFFFF, 65536)] {
            assert_eq!(root(&boot_with(false, 17, &entries.to_le_bytes())), (104 * 512, len));
        }
        // The largest numbers a damaged sector can hold.
        let mut b = boot_with(true, 11, &[0x00, 0x10, 128, 0xFF, 0xFF, 0xFF]);
        b[36..40].fill(0xFF);
        b[44..48].fill(0xFF);
        let max = u64::from(u32::MAX);
        assert_eq!(root(&b), ((0xFFFF + 255 * max + (max - 2) * 128) * 4096, 65536));
    }

    #[test]
    fn damaged_sectors_and_directories_are_read_without_a_panic() {
        // autorewritten
        let mut rng = Rng::new(0x3F2A_9C71);
        for i in 0..fuzz_cases(2000) {
            let mut b: Vec<u8> = (0..512).map(|_| rng.next_u64() as u8).collect();
            dir_label(&b[..rng.below(513) as usize]);
            // Half of them get as far as the numbers.
            if i % 2 == 0 {
                b[11..13].copy_from_slice(&4096u16.to_le_bytes());
                b[13] = 1 << rng.below(8);
                b[22..24].fill(0);
            }
            b[510..].copy_from_slice(&[0x55, 0xAA]);
            b[66] = 0x29;
            assert!(boot_sector(&b).is_none_or(|(id, _, len)| id.serial.len() == 9 && len <= 65536));
        }
    }

    #[test]
    fn the_root_directorys_label() {
        // autorewritten
        let mut d = entry(b"OLDLABEL   ", 0x08);
        d[0] = 0xE5; // deleted
        d.extend(entry(b"A\0B\0C\0D\0E\0F", 0x0F)); // a long name's
        d.extend(entry(b"FILE    TXT", 0x20));
        d.extend(entry(b"FOLDER     ", 0x18));
        d.extend(entry(b"BACKOTTER  ", 0x08));
        d.extend(entry(b"LATER      ", 0x08));
        assert_eq!(dir_label(&d).as_deref(), Some("BACKOTTER"));
        // Nothing after the end mark counts.
        let mut e = entry(b"FILE    TXT", 0x20);
        e.extend(vec![0u8; 32]);
        e.extend(entry(b"AFTER END  ", 0x08));
        assert_eq!(dir_label(&e), None);
        // Other attributes beside the label's; a first byte 0x05.
        assert_eq!(dir_label(&entry(b"ARCHIVED   ", 0x28)).as_deref(), Some("ARCHIVED"));
        assert_eq!(dir_label(&entry(b"\x05TTER      ", 0x08)).as_deref(), Some("?TTER"));
        // The first label is the one, though it says nothing.
        for blank in [b"NO NAME    ", b"           "] {
            let e = [entry(blank, 0x08), entry(b"LATER      ", 0x08)].concat();
            assert_eq!(dir_label(&e), None);
        }
        // A piece of an entry is none.
        assert_eq!(dir_label(&entry(b"BACKOTTER  ", 0x08)[..31]), None);
        assert_eq!(dir_label(&[]), None);
    }

    #[test]
    fn read_off_a_device() {
        // autorewritten
        let d = Dir::new("fat");
        // A device of the boot sector B, and the root directory ROOT AT.
        let read = |b: Vec<u8>, at: usize, root: &[u8]| {
            let mut img = b;
            img.resize(at, 0);
            img.extend(root);
            let dev = d.0.join("dev");
            fs::write(&dev, &img).unwrap();
            read_fat_id(&dev)
        };
        let root = |name: &[u8; 11]| entry(name, 0x08);
        assert_eq!(read(boot(false, 0x1234_ABCD, b"NO NAME    "), 104 * 512, &root(b"BACKOTTER  ")), Some(fat("1234-ABCD", &["BACKOTTER"])));
        assert_eq!(read(boot(true, 0x1234_ABCD, b"NO NAME    "), 232 * 512, &root(b"BACKOTTER  ")), Some(fat("1234-ABCD", &["BACKOTTER"])));
        // Renamed in one place: both labels, the boot sector's first.
        assert_eq!(read(boot(true, 1, b"BACKOTTER  "), 232 * 512, &root(b"MY STICK   ")), Some(fat("0000-0001", &["BACKOTTER", "MY STICK"])));
        // The same in both, case aside, is one, a leading space or not.
        assert_eq!(read(boot(true, 1, b"BACKOTTER  "), 232 * 512, &root(b"backotter  ")), Some(fat("0000-0001", &["BACKOTTER"])));
        assert_eq!(read(boot(true, 1, b" TOOLS     "), 232 * 512, &root(b" tools     ")), Some(fat("0000-0001", &[" TOOLS"])));
        // Its first cluster (4 sectors) is read, no more.
        let far = |n: usize| [entry(b"FILE    TXT", 0x20).repeat(n), root(b"MY STICK   ")].concat();
        assert_eq!(read(boot(true, 1, b"BACKOTTER  "), 232 * 512, &far(63)).unwrap().labels, ["BACKOTTER", "MY STICK"]);
        assert_eq!(read(boot(true, 1, b"BACKOTTER  "), 232 * 512, &far(64)).unwrap().labels, ["BACKOTTER"]);
        // No root directory there: what the boot sector says.
        assert_eq!(read(boot(true, 1, b"BACKOTTER  "), 512, &[]), Some(fat("0000-0001", &["BACKOTTER"])));
        assert_eq!(read(boot_with(false, 17, &[0, 0]), 104 * 512, &root(b"MY STICK   ")), Some(fat("0000-0001", &["BACKOTTER"])));
        // Not FAT, too short, not there, not a file.
        assert_eq!(read(vec![0; 512], 512, &[]), None);
        assert_eq!(read(boot(true, 1, b"BACKOTTER  ")[..511].to_vec(), 511, &[]), None);
        assert_eq!(read_fat_id(&d.0.join("none")), None);
        assert_eq!(read_fat_id(&d.0), None);
    }

    #[test]
    fn partitions_from_sys_block() {
        // autorewritten
        let d = Dir::new("sysblock");
        for p in ["sda/sda3", "sda/sda1", "nvme0n1/nvme0n1p2", "sdb/.sdb1", "sdb/sd b2", "sdb/sdb\u{e9}"] {
            d.file(&format!("{p}/partition"), "1\n");
        }
        fs::create_dir_all(d.0.join("loop0/holders")).unwrap();
        fs::create_dir_all(d.0.join("sdc/sdc1/partition")).unwrap();
        d.file("a-file", "");
        assert_eq!(partitions_in(&d.0), ["/dev/nvme0n1p2", "/dev/sda1", "/dev/sda3"].map(PathBuf::from));
        assert!(partitions_in(&d.0.join("none")).is_empty());
        // As in /sys, where each disk is a link; a name of 64 bytes, not 65.
        let (fits, long) = ("p".repeat(64), "q".repeat(65));
        d.file(&format!("devices/sdd/{fits}/partition"), "1\n");
        d.file(&format!("devices/sdd/{long}/partition"), "1\n");
        fs::create_dir(d.0.join("block")).unwrap();
        symlink("../devices/sdd", d.0.join("block/sdd")).unwrap();
        assert_eq!(partitions_in(&d.0.join("block")), [Path::new("/dev").join(fits)]);
    }

    #[test]
    fn at_most_256_partitions() {
        let d = Dir::new("sysblock-many");
        for i in 0..300 {
            d.file(&format!("sd{}/p{i:03}/partition", i % 3), "1\n");
        }
        let v = partitions_in(&d.0);
        assert_eq!(v, (0..256).map(|i| PathBuf::from(format!("/dev/p{i:03}"))).collect::<Vec<_>>());
    }

    // ---- The files that wait, and one written to the stick ----

    #[test]
    fn what_waits() {
        // autorewritten
        let d = Dir::new("waiting");
        let report = d.file("backotter/reports/bko-report-20261123-142630.txt", "r");
        d.file("backotter/machines/0b7e/restore-logs/20261123T142630Z.log.gz", "l");
        d.file("backotter/reports/.hidden", "h");
        d.file("backotter/reports/odd name", "o");
        d.file("backotter/.hidden/x", "x");
        d.file("elsewhere/x", "x");
        symlink("/etc/passwd", d.0.join("backotter/reports/link")).unwrap();
        symlink(d.0.join("elsewhere"), d.0.join("backotter/folder-link")).unwrap();
        let v = waiting(&d.0);
        assert_eq!(rels(&d.0), ["backotter/machines/0b7e/restore-logs/20261123T142630Z.log.gz", "backotter/reports/bko-report-20261123-142630.txt"]);
        assert_eq!(v[1].path, report);
        assert!(waiting(&d.0.join("none")).is_empty() && waiting(&d.0.join("elsewhere")).is_empty());
        // `backotter` itself a link, or a file.
        symlink(d.0.join("backotter"), d.0.join("elsewhere/backotter")).unwrap();
        assert!(waiting(&d.0.join("elsewhere")).is_empty());
        d.file("a-file/backotter", "x");
        assert!(waiting(&d.0.join("a-file")).is_empty());
    }

    #[test]
    fn what_waits_is_sorted_folder_by_folder() {
        let d = Dir::new("waiting-order");
        for f in ["b", "a-b", "a/z", "a/B", "Z"] {
            d.file(&format!("backotter/{f}"), "x");
        }
        assert_eq!(rels(&d.0), ["Z", "a/B", "a/z", "a-b", "b"].map(|f| format!("backotter/{f}")));
    }

    #[test]
    fn the_limits_of_what_waits() {
        // autorewritten
        // `backotter` and seven folders in it, not eight.
        let d = Dir::new("waiting-limits");
        d.file("deep/backotter/2/3/4/5/6/7/8/in", "x");
        d.file("deep/backotter/2/3/4/5/6/7/8/9/out", "x");
        assert_eq!(rels(&d.0.join("deep")), ["backotter/2/3/4/5/6/7/8/in"]);
        // Names of 128 bytes, not 129.
        let (fits, long) = ("n".repeat(128), "o".repeat(129));
        d.file(&format!("names/backotter/{fits}"), "x");
        d.file(&format!("names/backotter/{long}"), "x");
        assert_eq!(rels(&d.0.join("names")), [format!("backotter/{fits}")]);
        // Files of REPORT_MAX bytes, no more (holes: nothing is written).
        for (name, len) in [("fits", REPORT_MAX), ("over", REPORT_MAX + 1)] {
            let p = d.file(&format!("sizes/backotter/{name}"), "");
            fs::File::options().write(true).open(p).unwrap().set_len(len).unwrap();
        }
        assert_eq!(rels(&d.0.join("sizes")), ["backotter/fits"]);
        // The first WAITING_MAX files, over all folders.
        for i in 0..40 {
            d.file(&format!("many/backotter/a/{i:02}"), "x");
            d.file(&format!("many/backotter/b/{i:02}"), "x");
        }
        let v = rels(&d.0.join("many"));
        assert_eq!((v.len(), v[WAITING_MAX - 1].as_str()), (64, "backotter/b/23"));
    }

    #[test]
    fn names_with_a_suffix() {
        // autorewritten
        for (name, n, want) in [
            ("bko-report-20261123-142630.txt", 1, "bko-report-20261123-142630-1.txt"),
            ("20261123T142630Z.log.gz", 2, "20261123T142630Z-2.log.gz"),
            ("plain", 3, "plain-3"),
            (".hidden", 1, ".hidden-1"),
            (".hidden.txt", 1, ".hidden-1.txt"),
            ("..x", 1, ".-1.x"),
            ("end.", 99, "end-99."),
            ("\u{e9}\u{e9}.txt", 1, "\u{e9}\u{e9}-1.txt"),
            ("", 1, "-1"),
        ] {
            assert_eq!(suffixed(name, n), want);
        }
    }

    #[test]
    fn a_free_name() {
        // autorewritten
        let d = Dir::new("free");
        assert_eq!(free_name(&d.0, "a.txt").as_deref(), Some("a.txt"));
        assert_eq!(free_name(&d.0.join("none"), "a.txt").as_deref(), Some("a.txt"));
        d.file("a.txt", "x");
        d.file("a-2.txt", "x");
        assert_eq!(free_name(&d.0, "a.txt").as_deref(), Some("a-1.txt"));
        // A folder takes a name, and a link that leads nowhere.
        fs::create_dir(d.0.join("a-1.txt")).unwrap();
        symlink("nowhere", d.0.join("a-3.txt")).unwrap();
        assert_eq!(free_name(&d.0, "a.txt").as_deref(), Some("a-4.txt"));
        // SUFFIX_MAX is the last one tried.
        for n in 4..SUFFIX_MAX {
            d.file(&suffixed("a.txt", n), "x");
        }
        assert_eq!(free_name(&d.0, "a.txt").as_deref(), Some("a-99.txt"));
        d.file("a-99.txt", "x");
        assert_eq!(free_name(&d.0, "a.txt"), None);
    }

    #[test]
    fn a_file_put_on_the_stick() {
        // autorewritten
        let d = Dir::new("put");
        let src = d.file("src", "new");
        // Into folders made for it, 0600, nothing else beside it.
        let dir = d.0.join("x/y");
        assert_eq!(put(&src, &dir, "a.txt").unwrap(), "a.txt");
        assert_eq!(d.text("x/y/a.txt"), "new");
        assert_eq!(fs::metadata(dir.join("a.txt")).unwrap().permissions().mode() & 0o7777, 0o600);
        assert_eq!(names(&dir), ["a.txt"]);
        // Beside files of its name, which are kept, as the source is.
        fs::write(&src, "newer").unwrap();
        assert_eq!(put(&src, &dir, "a.txt").unwrap(), "a-1.txt");
        symlink("nowhere", dir.join("a-2.txt")).unwrap();
        assert_eq!(put(&src, &dir, "a.txt").unwrap(), "a-3.txt");
        assert_eq!(["a.txt", "a-1.txt", "a-3.txt"].map(|n| d.text(&format!("x/y/{n}"))), ["new", "newer", "newer"]);
        assert_eq!(names(&dir), ["a-1.txt", "a-2.txt", "a-3.txt", "a.txt"]);
        assert_eq!(d.text("src"), "newer");
    }

    #[test]
    fn a_temporary_file_left_by_another_is_kept() {
        // autorewritten
        let d = Dir::new("put-tmp");
        let src = d.file("src", "new");
        d.file("to/.a.txt.tmp", "left");
        d.file("to/.a.txt.tmp-1", "left");
        assert_eq!(put(&src, &d.0.join("to"), "a.txt").unwrap(), "a.txt");
        assert_eq!(names(&d.0.join("to")), [".a.txt.tmp", ".a.txt.tmp-1", "a.txt"]);
        assert_eq!((d.text("to/.a.txt.tmp"), d.text("to/.a.txt.tmp-1")), ("left".into(), "left".into()));
        // `.b.tmp-99` is the last one tried; with none free nothing is written.
        d.file("to/.b.tmp", "left");
        for n in 1..SUFFIX_MAX {
            d.file(&format!("to/.b.tmp-{n}"), "left");
        }
        assert_eq!(put(&src, &d.0.join("to"), "b").unwrap(), "b");
        fs::remove_file(d.0.join("to/b")).unwrap();
        d.file("to/.b.tmp-99", "left");
        assert_eq!(put(&src, &d.0.join("to"), "b").unwrap_err().to_string(), "no temporary name is free");
        assert!(!d.0.join("to/b").exists());
    }

    #[test]
    fn a_file_that_cannot_be_put() {
        // autorewritten
        let d = Dir::new("put-fails");
        let to = d.0.join("to");
        // Not there, or over REPORT_MAX (grown since it was listed): the
        // folder isn't made.
        assert_eq!(put(&d.0.join("none"), &to, "a").unwrap_err().kind(), io::ErrorKind::NotFound);
        let big = d.file("big", "");
        fs::File::options().write(true).open(&big).unwrap().set_len(REPORT_MAX + 1).unwrap();
        assert_eq!(put(&big, &to, "a").unwrap_err().to_string(), "over the size the stick takes for one file");
        assert!(!to.exists());
        // One of REPORT_MAX gets past that, to a folder that can't be made.
        fs::File::options().write(true).open(&big).unwrap().set_len(REPORT_MAX).unwrap();
        assert_eq!(put(&big, &big.join("to"), "a").unwrap_err().kind(), io::ErrorKind::NotADirectory);
        // Every name taken.
        let src = d.file("src", "new");
        d.file("to/a", "x");
        for n in 1..=SUFFIX_MAX {
            d.file(&format!("to/a-{n}"), "x");
        }
        assert_eq!(put(&src, &to, "a").unwrap_err().to_string(), "every free name is taken");
        assert_eq!(names(&to).len(), 100);
        // A file where its folder goes.
        assert!(put(&src, &src, "a").is_err());
        assert_eq!(d.text("src"), "new");
    }

    #[test]
    fn empty_folders_pruned() {
        // autorewritten
        let d = Dir::new("prune");
        fs::create_dir_all(d.0.join("top/a/b/c")).unwrap();
        fs::create_dir_all(d.0.join("top/d/empty")).unwrap();
        fs::create_dir_all(d.0.join("linked/empty")).unwrap();
        let kept = d.file("top/d/kept", "x");
        symlink(d.0.join("linked"), d.0.join("top/link")).unwrap();
        prune_empty(&d.0.join("top"));
        assert_eq!(names(&d.0.join("top")), ["d", "link"]);
        assert_eq!(names(&d.0.join("top/d")), ["kept"]);
        assert!(d.0.join("linked/empty").is_dir(), "no link followed");
        // Emptied: the top goes too, and what holds it stays.
        fs::remove_file(kept).unwrap();
        fs::remove_file(d.0.join("top/link")).unwrap();
        prune_empty(&d.0.join("top"));
        assert_eq!(names(&d.0), ["linked"]);
        prune_empty(&d.0.join("top"));
    }

    // ---- The stick looked for, and the save ----

    #[test]
    fn a_lock_in_proc_locks() {
        let l = b"1: FLOCK  ADVISORY  WRITE 812 00:1a:4711 0 EOF\n2: POSIX  ADVISORY  WRITE 90 08:02:123 0 EOF\n";
        assert!(lock_held(l, 4711) && lock_held(l, 123));
        assert!(!lock_held(l, 471) && !lock_held(l, 711) && !lock_held(l, 12) && !lock_held(l, 812));
        assert!(!lock_held(b"", 4711) && !lock_held(b"00:1a:4711\n", 4711));
        assert!(lock_held(b"\xFF\xFE\n1: FLOCK  ADVISORY  WRITE 812 00:1a:4711 0 EOF", 4711), "not UTF-8 elsewhere");
    }

    #[test]
    fn all_saved_or_not() {
        let all = Saved { saved: vec!["backotter/a".into()], ..Saved::default() };
        assert!(all.all());
        assert!(!Saved::default().all(), "nothing saved");
        assert!(!Saved { failed: vec![key("backotter/b", "why")], ..all.clone() }.all());
        assert!(!Saved { mount: Some("why".into()), ..all.clone() }.all());
        assert!(!Saved { unmount: Some("why".into()), ..all.clone() }.all());
        assert!(!Saved { refused: Some("why".into()), ..all }.all());
    }

    #[test]
    fn what_has_been_plugged_in() {
        let look = Look { want: Some(key("3f2a-9c71", "BACKOTTER")), same: vec!["/dev/sdd3".into(), "/dev/sde3".into()], other: vec![key("/dev/sdf3", "aaaa-bbbb")] };
        assert_eq!(look.present(), [key("/dev/sdd3", "3F2A-9C71"), key("/dev/sde3", "3F2A-9C71"), key("/dev/sdf3", "aaaa-bbbb")]);
        assert!(Look::default().present().is_empty());
    }

    /// What the fake system has, and what was done with it.
    #[derive(Default)]
    struct Seen {
        now: i64,
        source: Option<Vec<u8>>,
        parts: Vec<(&'static str, FatId)>,
        /// The partitions once the mount is made: a stick swapped then.
        parts_on_mount: Option<Vec<(&'static str, FatId)>>,
        /// The program that fails (`mount`, `umount`).
        fails: &'static str,
        /// Each command run, MNT for the mount point; umount's with how
        /// many files still wait.
        ran: Vec<String>,
        /// How many times the partitions were listed.
        looks: usize,
    }

    /// A system with a stick: BASE's `stick` folder, moved into the mount
    /// point while it is mounted.
    struct Fake {
        base: PathBuf,
        seen: Rc<RefCell<Seen>>,
    }

    struct Ended(sys::Output);

    impl sys::Job for Ended {
        fn poll(&mut self) -> Option<sys::Output> {
            Some(self.0.clone())
        }
        fn kill(&mut self) {}
    }

    impl sys::Sys for Fake {
        fn start(&mut self, c: sys::Cmd) -> Box<dyn sys::Job> {
            // autorewritten
            let mut seen = self.seen.borrow_mut();
            let prog = c.prog.file_name().unwrap().to_str().unwrap().to_string();
            let mnt = PathBuf::from(c.args.last().unwrap());
            let mut line = c.line().replace(mnt.to_str().unwrap(), "MNT");
            if prog == "umount" {
                line += &format!(", {} waiting", waiting(&self.pending_base()).len());
            }
            seen.ran.push(line);
            if seen.fails == prog {
                return Box::new(Ended(sys::Output { code: Some(32), stderr: format!("{prog}: it is so.\nmore\n").into_bytes(), ..sys::Output::default() }));
            }
            let (on, off) = (mnt.join("backotter"), self.base.join("stick/backotter"));
            if prog == "mount" {
                let _ = fs::rename(off, on);
                if let Some(parts) = seen.parts_on_mount.take() {
                    seen.parts = parts;
                }
            } else {
                let _ = fs::rename(on, off);
            }
            Box::new(Ended(sys::Output { code: Some(0), ..sys::Output::default() }))
        }
        fn now(&self) -> i64 {
            self.seen.borrow().now
        }
        fn read(&self, path: &Path, max: usize) -> Option<Vec<u8>> {
            // Read only where the machine that runs the tests has a stick's
            // lock file: no lock is held here.
            if path == Path::new("/proc/locks") {
                return None;
            }
            let source = self.seen.borrow().source.clone();
            source.filter(|b| path == Path::new(sys::RAM_COPY_SOURCE) && b.len() <= max)
        }
        fn which(&self, name: &str) -> Option<PathBuf> {
            Some(Path::new("/bin").join(name))
        }
        fn run_base(&self) -> PathBuf {
            self.base.clone()
        }
        fn pending_base(&self) -> PathBuf {
            self.base.join("pending")
        }
        fn partitions(&self) -> Vec<PathBuf> {
            let mut seen = self.seen.borrow_mut();
            seen.looks += 1;
            seen.parts.iter().map(|(dev, _)| PathBuf::from(dev)).collect()
        }
        fn fat_id(&self, dev: &Path) -> Option<FatId> {
            // A FAT without a serial stands for a partition that isn't FAT.
            self.seen.borrow().parts.iter().find(|(d, id)| dev == Path::new(d) && !id.serial.is_empty()).map(|(_, id)| id.clone())
        }
        fn sleep_ms(&mut self, _: u64) {}
        fn start_load(&mut self, _: sys::Cmd, _: sys::How, _: &Path, _: &Path) -> Result<Box<dyn sys::Running>, sys::NotStarted> {
            unreachable!()
        }
        fn attach(&mut self, _: Option<u32>, _: &Path, _: &Path, _: Option<&str>) -> Result<Box<dyn sys::Running>, String> {
            unreachable!()
        }
        fn alive(&self, _: u32) -> bool {
            unreachable!()
        }
        fn proc_start(&self, _: u32) -> Option<String> {
            unreachable!()
        }
        fn exists(&self, _: &Path) -> bool {
            unreachable!()
        }
        fn shell(&mut self) {
            unreachable!()
        }
        fn read_tail(&self, _: &Path, _: usize) -> Option<Vec<u8>> {
            unreachable!()
        }
        fn ports(&self) -> Option<Vec<sys::Port>> {
            unreachable!()
        }
        fn reachable(&mut self, _: &str, _: u16, _: u64) -> bool {
            unreachable!()
        }
        fn room(&self, _: &Path) -> Option<(u64, u64)> {
            unreachable!()
        }
    }

    /// The app on the fake system (its session wiped before its folder).
    struct T {
        app: App,
        seen: Rc<RefCell<Seen>>,
        dir: Dir,
    }

    const SOURCE: &str = r#"{"fat_serial": "3f2a-9c71", "label": "BACKOTTER"}"#;
    const LOG: &str = "backotter/logs/20261123T142630Z.log.gz";
    const REPORT: &str = "backotter/reports/bko-report-20261123-142630.txt";
    const NOW: i64 = 1_000_000;

    /// Started from the stick 3F2A-9C71, a log and a report waiting for
    /// it, and PARTS plugged in.
    fn app_on(test: &str, os: Os, dry_run: bool, parts: &[(&'static str, FatId)]) -> T {
        // autorewritten
        let dir = Dir::new(test);
        dir.file(&format!("pending/{LOG}"), "the log");
        dir.file(&format!("pending/{REPORT}"), "the report");
        fs::create_dir(dir.0.join("stick")).unwrap();
        let seen = Rc::new(RefCell::new(Seen { now: NOW, source: Some(SOURCE.into()), parts: parts.to_vec(), ..Seen::default() }));
        let fake = Fake { base: dir.0.clone(), seen: seen.clone() };
        let session = sys::Session::new(&dir.0).unwrap();
        let app = App::new(Box::new(fake), session, Opts { holt: None, rustic: "rustic-bko".into(), dry_run }, Where { os, ssh: false, serial: false });
        T { app, seen, dir }
    }

    fn app(test: &str, parts: &[(&'static str, FatId)]) -> T {
        app_on(test, Os::Linux, false, parts)
    }

    fn ours() -> FatId {
        fat("3F2A-9C71", &["BACKOTTER"])
    }

    fn another() -> FatId {
        fat("1111-2222", &["BACKOTTER"])
    }

    impl T {
        fn pending(&self) -> PathBuf {
            self.dir.0.join("pending")
        }

        /// The pending folder, as the texts name it.
        fn at(&self) -> String {
            self.pending().display().to_string()
        }

        fn waits(&self) -> Vec<String> {
            rels(&self.pending())
        }

        fn ran(&self) -> Vec<String> {
            std::mem::take(&mut self.seen.borrow_mut().ran)
        }

        fn mount_point(&self) -> PathBuf {
            self.app.session.path("pending-mnt")
        }

        /// A look CHECK_EVERY_S after the last, the screens answered with
        /// REPLIES: where to, and the screens.
        fn back(&mut self, replies: impl IntoIterator<Item = Reply>) -> (Option<Go>, Vec<(String, String)>) {
            self.seen.borrow_mut().now += CHECK_EVERY_S;
            let mut ui = Screens::new(replies);
            let go = self.app.stick_back(&mut ui);
            assert!(ui.script.replies.is_empty(), "replies left: {:?}", ui.script.replies);
            (go, ui.shown)
        }

        /// The offer taken, the program FAILS failing, MEANWHILE done while
        /// the question is up: the result's text, titled as not all saved.
        fn not_all_saved(&mut self, fails: &'static str, meanwhile: impl FnMut() + 'static) -> String {
            self.seen.borrow_mut().fails = fails;
            let mut ui = Screens { meanwhile: Box::new(meanwhile), ..Screens::new([Reply::Yes, Reply::Ok]) };
            assert_eq!(self.app.stick_back(&mut ui), None);
            let (title, text) = ui.shown.pop().unwrap();
            assert_eq!(title, s::PENDING_NOT_SAVED_TITLE);
            text
        }

        /// What is said of an unmount that failed.
        fn still_mounted(&self) -> String {
            s::pending_unmount_failed("umount: it is so.", &self.at())
        }
    }

    /// The scripted Ui, with each screen's title and text kept.
    struct Screens {
        script: Scripted,
        shown: Vec<(String, String)>,
        /// Done while a question is up.
        meanwhile: Box<dyn FnMut()>,
    }

    impl Screens {
        fn new(replies: impl IntoIterator<Item = Reply>) -> Screens {
            Screens { script: Scripted::new(replies), shown: Vec::new(), meanwhile: Box::new(|| ()) }
        }
    }

    impl Ui for Screens {
        fn yes_no(&mut self, d: &Question) -> Answer<bool> {
            assert_eq!(d.chrome.screen.as_str(), s::SCR_STICK);
            self.shown.push((d.chrome.title.as_str().into(), format!("{}\n< {} > < {} >", d.text.as_str(), d.yes.as_str(), d.no.as_str())));
            (self.meanwhile)();
            self.script.yes_no(d)
        }
        fn message(&mut self, d: &Message) -> Answer<()> {
            assert_eq!(d.chrome.screen.as_str(), s::SCR_STICK);
            self.shown.push((d.chrome.title.as_str().into(), d.text.as_str().into()));
            self.script.message(d)
        }
        fn menu(&mut self, _: &ui::Menu) -> Answer<usize> {
            unreachable!()
        }
        fn radio(&mut self, _: &ui::Radio) -> Answer<usize> {
            unreachable!()
        }
        fn input(&mut self, _: &ui::Input) -> Answer<String> {
            unreachable!()
        }
        fn password(&mut self, _: &ui::Password) -> Answer<Secret> {
            unreachable!()
        }
        fn view(&mut self, _: &ui::TextView) -> Answer<()> {
            unreachable!()
        }
        fn progress(&mut self, _: &ui::Progress, _: &mut dyn FnMut() -> ui::Tick) -> Answer<()> {
            unreachable!()
        }
        fn words(&mut self, _: &ui::Words) -> Answer<Secret> {
            unreachable!()
        }
    }

    fn screen(title: &str, text: String) -> (String, String) {
        (title.to_string(), text)
    }

    #[test]
    fn the_stick_among_the_partitions() {
        let efi = fat("3F2A-9C71", &["EFI"]);
        let t = app("look", &[("/dev/sda1", efi), ("/dev/sda2", fat("", &["BACKOTTER"])), ("/dev/sdc3", another()), ("/dev/sdd3", fat("3f2a-9C71", &["OLD", "backotter"]))]);
        let look = t.app.look_for_stick();
        assert_eq!(look, Look { want: Some(key("3f2a-9c71", "BACKOTTER")), same: vec!["/dev/sdd3".into()], other: vec![key("/dev/sdc3", "1111-2222")] });
        assert!(t.ran().is_empty(), "nothing mounted to look");
    }

    #[test]
    fn which_stick_it_is() {
        // autorewritten
        let mut t = app("which", &[("/dev/sdd3", ours())]);
        let at_start = |id: Option<FatId>| Stick { state: "ok".into(), why: None, dev: None, from_ram_copy: false, fat_id: id, machines: Vec::new() };
        t.app.stick = Some(at_start(Some(fat("AAAA-BBBB", &["FIRST", "SECOND"]))));
        let read = Some(key("AAAA-BBBB", "FIRST"));
        let source = |serial: &str, label: &str| Some(format!(r#"{{"fat_serial": "{serial}", "label": "{label}"}}"#).into_bytes());
        // 64 bytes, and 64 characters of 65 bytes.
        let (fits, long) = ("x".repeat(64), format!("\u{e9}{}", "x".repeat(63)));
        let padded = |len: usize| Some([SOURCE.as_bytes(), &b" ".repeat(len - SOURCE.len())].concat());
        // The copy's source.json when it is whole, else the one read at start.
        for (json, want) in [
            (Some(SOURCE.into()), Some(key("3f2a-9c71", "BACKOTTER"))),
            (source(&fits, &fits), Some(key(&fits, &fits))),
            (padded(64 * 1024), Some(key("3f2a-9c71", "BACKOTTER"))),
            (padded(64 * 1024 + 1), read.clone()),
            (source(&long, "BACKOTTER"), read.clone()),
            (source("3F2A-9C71", &long), read.clone()),
            (source("", "BACKOTTER"), read.clone()),
            (source("3F2A-9C71", ""), read.clone()),
            (Some(br#"{"fat_serial": "3F2A-9C71"}"#.to_vec()), read.clone()),
            (Some(br#"{"label": "BACKOTTER"}"#.to_vec()), read.clone()),
            (Some(br#"{"fat_serial": 1, "label": "BACKOTTER"}"#.to_vec()), read.clone()),
            (Some(SOURCE.as_bytes()[..30].to_vec()), read.clone()),
            (Some([SOURCE.as_bytes(), b"\xFF"].concat()), read.clone()),
            (Some(Vec::new()), read.clone()),
            (None, read),
        ] {
            let said = json.as_deref().map(|b| String::from_utf8_lossy(b).chars().take(80).collect::<String>());
            t.seen.borrow_mut().source = json;
            assert_eq!(t.app.look_for_stick().want, want, "{said:?}");
        }
        // Neither says it: nothing is looked for.
        t.seen.borrow_mut().looks = 0;
        for stick in [None, Some(at_start(None)), Some(at_start(Some(fat("3F2A-9C71", &[]))))] {
            t.app.stick = stick;
            assert_eq!(t.app.look_for_stick(), Look::default());
        }
        assert_eq!(t.seen.borrow().looks, 0);
    }

    #[test]
    fn a_save_in_its_order() {
        // autorewritten
        let mut t = app("save", &[("/dev/sdd3", ours())]);
        t.dir.file(&format!("stick/{REPORT}"), "an older report");
        let r = t.app.save_pending("/dev/sdd3");
        let new = "backotter/reports/bko-report-20261123-142630-1.txt";
        assert_eq!(r, Saved { saved: vec![LOG.into(), new.into()], ..Saved::default() });
        // The waiting copies are still there when it is unmounted.
        assert_eq!(t.ran(), ["/bin/mount -t vfat -o rw,nosuid,nodev,noexec /dev/sdd3 MNT", "/bin/umount MNT, 2 waiting"]);
        assert_eq!([LOG, REPORT, new].map(|f| t.dir.text(&format!("stick/{f}"))), ["the log", "an older report", "the report"]);
        // Then they go, and their folders, not the pending folder.
        assert!(names(&t.pending()).is_empty() && !t.mount_point().exists());
    }

    #[test]
    fn a_file_that_fails_still_waits() {
        // autorewritten
        // `backotter/logs` is a file on the stick: the log can't be saved.
        let mut t = app("save-part", &[("/dev/sdd3", ours())]);
        t.dir.file("stick/backotter/logs", "in the way");
        let r = t.app.save_pending("/dev/sdd3");
        assert_eq!(r.saved, [REPORT]);
        assert!(r.failed.len() == 1 && r.failed[0].0 == LOG && !r.failed[0].1.is_empty(), "{r:?}");
        assert!(r.mount.is_none() && r.unmount.is_none() && r.refused.is_none() && !r.all(), "{r:?}");
        assert_eq!(t.waits(), [LOG]);
        assert_eq!(names(&t.pending().join("backotter")), ["logs"], "the empty folder went");
        assert_eq!(t.dir.text("stick/backotter/logs"), "in the way");
    }

    #[test]
    fn a_save_that_may_not_start() {
        // autorewritten
        let mut t = app("save-not", &[("/dev/sdd3", ours()), ("/dev/sdc3", another())]);
        let not_mounted = |why: &str| Saved { mount: Some(why.into()), ..Saved::default() };
        let refused = |dev: &str| Saved { refused: Some(s::pending_not_the_stick(dev)), ..Saved::default() };
        // Not a device: not even looked for.
        for dev in ["sdd3", "/dev/../sdd3", "/dev/sd d3", ""] {
            assert_eq!(t.app.save_pending(dev), not_mounted(&format!("{dev} isn't a device")));
        }
        assert_eq!(t.seen.borrow().looks, 0);
        // Another stick, one not there, one of two alike, or nothing that
        // says which it is.
        assert_eq!(t.app.save_pending("/dev/sdc3"), refused("/dev/sdc3"));
        assert_eq!(t.app.save_pending("/dev/sde3"), refused("/dev/sde3"));
        t.seen.borrow_mut().parts.push(("/dev/sdf3", ours()));
        assert_eq!(t.app.save_pending("/dev/sdd3"), refused("/dev/sdd3"));
        t.seen.borrow_mut().parts.pop();
        t.seen.borrow_mut().source = None;
        assert_eq!(t.app.save_pending("/dev/sdd3"), refused("/dev/sdd3"));
        // No folder to mount it on: what is there is kept.
        t.seen.borrow_mut().source = Some(SOURCE.into());
        let mnt = t.mount_point();
        fs::write(&mnt, "a file").unwrap();
        assert_eq!(t.app.save_pending("/dev/sdd3"), not_mounted(&format!("{} is not a directory", mnt.display())));
        assert!(t.ran().is_empty() && mnt.is_file());
        assert_eq!(t.waits(), [LOG, REPORT]);
    }

    #[test]
    fn a_mount_that_fails() {
        let mut t = app("save-mount", &[("/dev/sdd3", ours())]);
        t.seen.borrow_mut().fails = "mount";
        assert_eq!(t.app.save_pending("/dev/sdd3"), Saved { mount: Some("mount: it is so.".into()), ..Saved::default() });
        assert_eq!(t.ran().len(), 1, "no unmount");
        assert!(!t.mount_point().exists());
        assert_eq!(t.waits(), [LOG, REPORT]);
    }

    #[test]
    fn an_unmount_that_fails() {
        // Written, but maybe not all on the stick yet: every copy is kept.
        let mut t = app("save-umount", &[("/dev/sdd3", ours())]);
        t.seen.borrow_mut().fails = "umount";
        assert_eq!(t.app.save_pending("/dev/sdd3"), Saved { saved: vec![LOG.into(), REPORT.into()], unmount: Some("umount: it is so.".into()), ..Saved::default() });
        assert_eq!(t.waits(), [LOG, REPORT]);
        assert_eq!(fs::read_to_string(t.mount_point().join(LOG)).unwrap(), "the log");
    }

    #[test]
    fn a_stick_swapped_as_it_is_mounted() {
        // autorewritten
        // Another serial, another label, or gone: unmounted, not written.
        for (i, now) in [vec![("/dev/sdd3", another())], vec![("/dev/sdd3", fat("3F2A-9C71", &["EFI"]))], vec![]].into_iter().enumerate() {
            let mut t = app(&format!("save-swapped{i}"), &[("/dev/sdd3", ours())]);
            t.seen.borrow_mut().parts_on_mount = Some(now);
            assert_eq!(t.app.save_pending("/dev/sdd3"), Saved { refused: Some(s::pending_not_the_stick("/dev/sdd3")), ..Saved::default() });
            assert_eq!(t.ran().last().unwrap(), "/bin/umount MNT, 2 waiting");
            assert!(names(&t.dir.0.join("stick")).is_empty() && !t.mount_point().exists());
            assert_eq!(t.waits(), [LOG, REPORT]);
        }
    }

    // ---- What the user sees ----

    #[test]
    fn when_the_stick_is_looked_for() {
        // autorewritten
        let mut t = app("when", &[]);
        // Never yet, 5 s ago, or later than now (the clock was set back):
        // yes.  Less than 5 s ago: no.
        for (last, looks) in [(None, 1), (Some(NOW), 0), (Some(NOW - 4), 0), (Some(NOW - 5), 1), (Some(NOW + 1), 1)] {
            t.seen.borrow_mut().looks = 0;
            t.app.watch.last = last;
            assert_eq!(t.app.stick_back(&mut Screens::new([])), None);
            assert_eq!(t.seen.borrow().looks, looks, "{last:?}");
            assert_eq!(t.app.watch.last, if looks == 1 { Some(NOW) } else { last });
        }
        // Nothing waits: not looked for, and what was told is forgotten.
        fs::remove_dir_all(t.pending()).unwrap();
        t.app.watch = Watch { last: None, told: vec![key("/dev/sdd3", "3F2A-9C71")] };
        t.seen.borrow_mut().looks = 0;
        assert_eq!(t.app.stick_back(&mut Screens::new([])), None);
        assert_eq!((t.seen.borrow().looks, t.app.watch.last, t.app.watch.told.len()), (0, Some(NOW), 0));
    }

    #[test]
    fn not_looked_for_in_a_dry_run_or_off_linux() {
        for (test, os, dry_run) in [("dry", Os::Linux, true), ("freebsd", Os::FreeBsd, false), ("illumos", Os::Illumos, false)] {
            let mut t = app_on(test, os, dry_run, &[("/dev/sdd3", ours())]);
            assert_eq!(t.back([]), (None, vec![]), "{test}");
            assert_eq!((t.seen.borrow().looks, t.app.watch.last), (0, None), "{test}");
        }
    }

    #[test]
    fn the_offer_and_what_came_of_it() {
        // autorewritten
        let mut t = app("offer", &[("/dev/sdd3", ours())]);
        let at = t.at();
        let offer = |files: &str| screen(s::STICK_BACK_TITLE, format!("{}\n< Save {files} to the stick > < Not now >", s::stick_back("/dev/sdd3", files, &at)));
        // One can't be saved.
        t.dir.file("stick/backotter/logs", "in the way");
        let (go, shown) = t.back([Reply::Yes, Reply::Ok]);
        assert_eq!((go, shown.len()), (None, 2));
        assert_eq!(shown[0], offer("2 files"));
        assert_eq!(shown[1].0, s::PENDING_NOT_SAVED_TITLE);
        let (saved, failed) = shown[1].1.rsplit_once('\n').unwrap();
        assert_eq!(saved, s::pending_saved("1 file", REPORT));
        assert!(failed.starts_with(&format!("{LOG} couldn't be saved (")) && failed.ends_with(&format!("it still waits in {at}.")), "{failed}");
        // Plugged in again with room for it: all saved.
        t.app.watch.told.clear();
        fs::remove_file(t.dir.0.join("stick/backotter/logs")).unwrap();
        assert_eq!(t.back([Reply::Yes, Reply::Ok]), (None, vec![offer("1 file"), screen(s::PENDING_SAVED_TITLE, s::pending_saved("1 file", LOG))]));
    }

    #[test]
    fn the_words_of_a_mount_or_an_unmount_that_fails() {
        let mut t = app("words-mount", &[("/dev/sdd3", ours())]);
        assert_eq!(t.not_all_saved("mount", || ()), s::pending_mount_failed("mount: it is so.", &t.at()));
        let mut t = app("words-umount", &[("/dev/sdd3", ours())]);
        let saved = s::pending_saved("2 files", &format!("{LOG}\n  {REPORT}"));
        assert_eq!(t.not_all_saved("umount", || ()), format!("{saved}\n{}", t.still_mounted()));
    }

    #[test]
    fn the_words_of_a_stick_swapped() {
        // autorewritten
        let refused = |t: &T| s::pending_refused(&s::pending_not_the_stick("/dev/sdd3"), &t.at());
        // As it was mounted, and it can't be unmounted: nothing is written.
        let mut t = app("words-swapped", &[("/dev/sdd3", ours())]);
        t.seen.borrow_mut().parts_on_mount = Some(vec![("/dev/sdd3", another())]);
        assert_eq!(t.not_all_saved("umount", || ()), format!("{}\n{}", refused(&t), t.still_mounted()));
        assert!(names(&t.mount_point()).is_empty());
        // While the question was up: not mounted.
        let mut t = app("words-swapped-early", &[("/dev/sdd3", ours())]);
        let seen = t.seen.clone();
        assert_eq!(t.not_all_saved("", move || seen.borrow_mut().parts = vec![("/dev/sdd3", another())]), refused(&t));
        assert!(t.ran().is_empty());
    }

    #[test]
    fn the_words_when_the_files_went_meanwhile() {
        // None saved, and none that failed: an empty text, or an empty first
        // line.  So it is, which isn't to say that it should be.
        for (test, fails) in [("words-none", ""), ("words-none-umount", "umount")] {
            let mut t = app(test, &[("/dev/sdd3", ours())]);
            let pending = t.pending();
            let text = t.not_all_saved(fails, move || fs::remove_dir_all(&pending).unwrap());
            assert_eq!(text, if fails.is_empty() { String::new() } else { format!("\n{}", t.still_mounted()) });
        }
    }

    #[test]
    fn where_each_answer_leads() {
        // autorewritten
        let ends = || [(Reply::Shell, Go::Shell), (Reply::Plain, Go::Plain), (Reply::Quit, Go::Quit)];
        let mut t = app("answers", &[("/dev/sdd3", ours())]);
        // The question: anything but yes saves nothing.
        for (reply, go) in [(Reply::No, None), (Reply::Back, None), (Reply::Button(3), None)].into_iter().chain(ends().map(|(r, go)| (r, Some(go)))) {
            t.app.watch.told.clear();
            let (got, shown) = t.back([reply]);
            assert_eq!((got, shown.len()), (go, 1));
        }
        assert!(t.ran().is_empty() && t.waits().len() == 2);
        // The result, and each notice.
        for (parts, saves) in [(vec![("/dev/sdd3", ours())], true), (vec![("/dev/sdd3", another())], false), (vec![("/dev/sdd3", ours()), ("/dev/sde3", ours())], false)] {
            t.seen.borrow_mut().parts = parts;
            for (reply, go) in [(Reply::Ok, None), (Reply::Back, None), (Reply::Button(3), None)].into_iter().chain(ends().map(|(r, go)| (r, Some(go)))) {
                t.app.watch.told.clear();
                t.dir.file(&format!("pending/{LOG}"), "the log");
                let yes = saves.then_some(Reply::Yes);
                assert_eq!(t.back(yes.into_iter().chain([reply])).0, go);
            }
        }
    }

    #[test]
    fn told_once_while_it_stays_in() {
        // autorewritten
        let mut t = app("told", &[("/dev/sdb3", another()), ("/dev/sdc3", fat("aaaa-bbbb", &["BACKOTTER"])), ("/dev/sdd3", ours())]);
        let at = t.at();
        let notice = |dev: &str, serial: &str| (None, vec![screen(s::OTHER_STICK_TITLE, s::other_stick(dev, serial, "3F2A-9C71", "2 files", &at))]);
        // The stick first, then the others, one a look, then nothing.
        assert_eq!(t.back([Reply::No]).1[0].0, s::STICK_BACK_TITLE);
        assert_eq!(t.app.watch.told, [key("/dev/sdd3", "3F2A-9C71")]);
        assert_eq!(t.back([Reply::Ok]), notice("/dev/sdb3", "1111-2222"));
        assert_eq!(t.back([Reply::Ok]), notice("/dev/sdc3", "aaaa-bbbb"));
        assert_eq!(t.app.watch.told, [key("/dev/sdd3", "3F2A-9C71"), key("/dev/sdb3", "1111-2222"), key("/dev/sdc3", "aaaa-bbbb")]);
        assert_eq!(t.back([]), (None, vec![]));
        // One pulled is forgotten, the rest are not; back, it is told again.
        let pulled = t.seen.borrow_mut().parts.remove(0);
        assert_eq!(t.back([]), (None, vec![]));
        assert_eq!(t.app.watch.told, [key("/dev/sdd3", "3F2A-9C71"), key("/dev/sdc3", "aaaa-bbbb")]);
        t.seen.borrow_mut().parts.push(pulled);
        assert_eq!(t.back([Reply::Ok]), notice("/dev/sdb3", "1111-2222"));
        // Another stick under a name told about: told.
        t.seen.borrow_mut().parts[0].1.serial = "CCCC-DDDD".into();
        assert_eq!(t.back([Reply::Ok]), notice("/dev/sdc3", "CCCC-DDDD"));
        // Nothing says any more which stick it is: all are forgotten.
        t.seen.borrow_mut().source = None;
        assert_eq!(t.back([]), (None, vec![]));
        assert!(t.app.watch.told.is_empty());
    }

    #[test]
    fn two_sticks_alike() {
        // autorewritten
        let mut t = app("alike", &[("/dev/sdd3", ours()), ("/dev/sde3", ours()), ("/dev/sdf3", another())]);
        let at = t.at();
        let alike = |devs: &str| (None, vec![screen(s::PENDING_TWO_TITLE, s::pending_two(devs, "2 files", &at))]);
        assert_eq!(t.back([Reply::Ok]), alike("/dev/sdd3, /dev/sde3"));
        assert_eq!(t.app.watch.told, [key("/dev/sdd3", "3F2A-9C71"), key("/dev/sde3", "3F2A-9C71")]);
        // Told once, and no other stick's notice while both are in.
        assert_eq!(t.back([]), (None, vec![]));
        // A third: told of all three.
        t.seen.borrow_mut().parts.push(("/dev/sdg3", ours()));
        assert_eq!(t.back([Reply::Ok]), alike("/dev/sdd3, /dev/sde3, /dev/sdg3"));
        // Only the stick left, told about already: not offered, and now the
        // other one's notice.
        t.seen.borrow_mut().parts.retain(|(dev, _)| ["/dev/sdd3", "/dev/sdf3"].contains(dev));
        assert_eq!(t.back([Reply::Ok]).1[0].0, s::OTHER_STICK_TITLE);
        assert!(t.ran().is_empty());
    }

    #[test]
    fn the_lines_of_a_save_without_asking() {
        // autorewritten
        let mut t = app("now", &[("/dev/sdd3", ours())]);
        let at = t.at();
        let fails = |line: String| (vec![line], 1);
        // A mount that fails; an unmount.
        t.seen.borrow_mut().fails = "mount";
        assert_eq!(t.app.save_now(), fails("/dev/sdd3 couldn't be mounted: mount: it is so.; nothing saved".into()));
        t.seen.borrow_mut().fails = "umount";
        let (saved_log, saved_report) = (format!("saved {LOG} on /dev/sdd3"), format!("saved {REPORT} on /dev/sdd3"));
        let kept = format!("/dev/sdd3 couldn't be unmounted: umount: it is so.; the copies in {at} are kept");
        assert_eq!(t.app.save_now(), (vec![saved_log.clone(), saved_report.clone(), kept.clone()], 1));
        fs::remove_dir_all(t.mount_point()).unwrap();
        // Swapped as it was mounted.
        t.seen.borrow_mut().parts_on_mount = Some(vec![("/dev/sdd3", another())]);
        let refused = format!("/dev/sdd3 not written: {}; nothing saved", s::pending_not_the_stick("/dev/sdd3"));
        assert_eq!(t.app.save_now(), (vec![refused, kept], 1));
        // One can't be saved; then it can.
        t.seen.borrow_mut().fails = "";
        t.seen.borrow_mut().parts = vec![("/dev/sdd3", ours())];
        let in_the_way = t.dir.file("stick/backotter/logs", "in the way");
        let (lines, code) = t.app.save_now();
        assert_eq!((lines.len(), &lines[0], code), (2, &saved_report, 1));
        assert!(lines[1].starts_with(&format!("not saved {LOG}: ")), "{lines:?}");
        fs::remove_file(in_the_way).unwrap();
        assert_eq!(t.app.save_now(), (vec![saved_log], 0));
        assert_eq!(t.app.save_now(), (vec![format!("nothing waits in {at}")], 0));
    }

    #[test]
    fn no_save_without_the_one_stick() {
        // autorewritten
        let mut t = app("now-not", &[("/dev/sdb3", another()), ("/dev/sdc3", fat("aaaa-bbbb", &["BACKOTTER"]))]);
        let wait = format!("2 files wait in {}", t.at());
        assert_eq!(
            t.app.save_now(),
            (
                vec![
                    format!("{wait}; the stick this system was started from (BACKOTTER, serial 3f2a-9c71) isn't plugged in"),
                    "another stick's partition, /dev/sdb3, serial 1111-2222: never written".into(),
                    "another stick's partition, /dev/sdc3, serial aaaa-bbbb: never written".into(),
                ],
                1
            )
        );
        t.seen.borrow_mut().parts = vec![("/dev/sdd3", ours()), ("/dev/sde3", ours())];
        assert_eq!(t.app.save_now(), (vec![format!("{wait}; two partitions have this stick's serial 3f2a-9c71 (/dev/sdd3, /dev/sde3): neither is written")], 1));
        t.seen.borrow_mut().source = None;
        let missing = format!("{wait}, and nothing says which stick this system was started from ({} is missing)", sys::RAM_COPY_SOURCE);
        assert_eq!(t.app.save_now(), (vec![missing], 1));
        assert!(t.ran().is_empty() && t.waits().len() == 2);
        // Off Linux nothing waits for a stick.
        let mut t = app_on("now-bsd", Os::FreeBsd, false, &[("/dev/sdd3", ours())]);
        assert_eq!(t.app.save_now(), (vec!["only the Linux image runs from RAM: nothing waits for its stick".into()], 0));
        assert!(t.ran().is_empty() && t.waits().len() == 2);
    }
}
