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
    use super::*;

    /// A FAT boot sector: FAT32 when FAT32 (root cluster 2), else FAT16.
    pub fn boot(fat32: bool, serial: u32, label: &[u8; 11]) -> Vec<u8> {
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

    fn entry(name: &[u8; 11], attr: u8) -> Vec<u8> {
        let mut e = vec![0u8; 32];
        e[..11].copy_from_slice(name);
        e[11] = attr;
        e
    }

    #[test]
    fn boot_sectors() {
        let (id, at, len) = boot_sector(&boot(true, 0x3F2A_9C71, b"BACKOTTER  ")).unwrap();
        assert_eq!(id, FatId { serial: "3F2A-9C71".into(), labels: vec!["BACKOTTER".into()] });
        // Reserved 32 + 2 FATs of 100, cluster 2: sector 232; one cluster of 4.
        assert_eq!((at, len), (232 * 512, 4 * 512));
        let (id, at, len) = boot_sector(&boot(false, 0x0000_00AB, b"NO NAME    ")).unwrap();
        assert_eq!(id, FatId { serial: "0000-00AB".into(), labels: vec![] });
        assert_eq!((at, len), (104 * 512, 512 * 32));
        assert!(!id.is("0000-00ab", "x") && !id.has_label("NO NAME"));
        // Not FAT: no signature, no extended signature, a bad sector size.
        let mut b = boot(true, 1, b"BACKOTTER  ");
        b[511] = 0;
        assert!(boot_sector(&b).is_none());
        let mut b = boot(true, 1, b"BACKOTTER  ");
        b[66] = 0;
        assert!(boot_sector(&b).is_none());
        let mut b = boot(false, 1, b"BACKOTTER  ");
        b[11] = 7;
        assert!(boot_sector(&b).is_none());
        assert!(boot_sector(&[0u8; 100]).is_none());
    }

    #[test]
    fn the_root_directorys_label() {
        let mut d = entry(b"OLDLABEL   ", 0x08);
        d[0] = 0xE5; // deleted
        d.extend(entry(b"A\0B\0C\0D\0E\0F", 0x0F)); // a long name's
        d.extend(entry(b"BACKOTTER  ", 0x08));
        d.extend(entry(b"LATER      ", 0x08));
        assert_eq!(dir_label(&d).as_deref(), Some("BACKOTTER"));
        let mut e = entry(b"FILE    TXT", 0x20);
        e.extend(vec![0u8; 32]);
        e.extend(entry(b"AFTER END  ", 0x08));
        assert_eq!(dir_label(&e), None);
    }

    #[test]
    fn read_off_a_device() {
        let d = std::env::temp_dir().join(format!("bko-rescue-fat-{}", std::process::id()));
        let mut img = boot(false, 0x1234_ABCD, b"NO NAME    ");
        img.resize(104 * 512, 0);
        img.extend(entry(b"BACKOTTER  ", 0x08));
        fs::write(&d, &img).unwrap();
        let id = read_fat_id(&d);
        let _ = fs::remove_file(&d);
        assert_eq!(id, Some(FatId { serial: "1234-ABCD".into(), labels: vec!["BACKOTTER".into()] }));
        assert!(id.unwrap().is("1234-abcd", "backotter"));
    }

    #[test]
    fn partitions_from_sys_block() {
        let d = std::env::temp_dir().join(format!("bko-rescue-sysblock-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        for p in ["sda/sda1", "sda/sda3", "nvme0n1/nvme0n1p2", "loop0/holders"] {
            fs::create_dir_all(d.join(p)).unwrap();
        }
        for p in ["sda/sda1", "sda/sda3", "nvme0n1/nvme0n1p2"] {
            fs::write(d.join(p).join("partition"), "1\n").unwrap();
        }
        let v = partitions_in(&d);
        let _ = fs::remove_dir_all(&d);
        assert_eq!(v, ["/dev/nvme0n1p2", "/dev/sda1", "/dev/sda3"].map(PathBuf::from));
    }

    #[test]
    fn names_with_a_suffix() {
        assert_eq!(suffixed("bko-report-20261123-142630.txt", 1), "bko-report-20261123-142630-1.txt");
        assert_eq!(suffixed("20261123T142630Z.log.gz", 2), "20261123T142630Z-2.log.gz");
        assert_eq!(suffixed("plain", 3), "plain-3");
        let d = std::env::temp_dir().join(format!("bko-rescue-free-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        assert_eq!(free_name(&d, "a.txt").as_deref(), Some("a.txt"));
        fs::write(d.join("a.txt"), "x").unwrap();
        fs::write(d.join("a-1.txt"), "x").unwrap();
        assert_eq!(free_name(&d, "a.txt").as_deref(), Some("a-2.txt"));
        // put: the new file beside the old, which is kept; no temporary left.
        let src = d.join("src");
        fs::write(&src, "new").unwrap();
        assert_eq!(put(&src, &d.join("x/y"), "a.txt").unwrap(), "a.txt");
        assert_eq!(put(&src, &d, "a.txt").unwrap(), "a-2.txt");
        assert_eq!(fs::read_to_string(d.join("a.txt")).unwrap(), "x");
        assert_eq!(fs::read_to_string(d.join("a-2.txt")).unwrap(), "new");
        assert!(!fs::read_dir(&d).unwrap().flatten().any(|e| e.file_name().to_string_lossy().starts_with('.')));
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn a_lock_in_proc_locks() {
        let l = b"1: FLOCK  ADVISORY  WRITE 812 00:1a:4711 0 EOF\n2: POSIX  ADVISORY  WRITE 90 08:02:123 0 EOF\n";
        assert!(lock_held(l, 4711) && lock_held(l, 123));
        assert!(!lock_held(l, 471) && !lock_held(l, 12) && !lock_held(b"", 4711));
    }

    #[test]
    fn what_waits() {
        let d = std::env::temp_dir().join(format!("bko-rescue-waiting-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(d.join("backotter/reports")).unwrap();
        fs::create_dir_all(d.join("backotter/machines/0b7e/restore-logs")).unwrap();
        fs::create_dir_all(d.join("elsewhere")).unwrap();
        fs::write(d.join("backotter/reports/bko-report-20261123-142630.txt"), "r").unwrap();
        fs::write(d.join("backotter/machines/0b7e/restore-logs/20261123T142630Z.log.gz"), "l").unwrap();
        fs::write(d.join("backotter/reports/.hidden"), "h").unwrap();
        fs::write(d.join("backotter/reports/odd name"), "o").unwrap();
        fs::write(d.join("elsewhere/x"), "x").unwrap();
        std::os::unix::fs::symlink("/etc/passwd", d.join("backotter/reports/link")).unwrap();
        let v: Vec<String> = waiting(&d).into_iter().map(|w| w.rel).collect();
        let _ = fs::remove_dir_all(&d);
        assert_eq!(v, ["backotter/machines/0b7e/restore-logs/20261123T142630Z.log.gz", "backotter/reports/bko-report-20261123-142630.txt"]);
        assert!(waiting(&d).is_empty());
    }
}
