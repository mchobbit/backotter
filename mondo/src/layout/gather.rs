//! All that `layout` needs of a backup, out of its media and unparsed.

use super::left::IMAGE;
use super::logfile::{self, Log};
use super::names::{self, Counter, LOADERS_MAX, esp, is_loader, wanted};
use super::{Names, Note, Small, mountlist, tables};
use crate::codec::Tools;
use crate::gzip::Gunzip;
use crate::media::{IS_DIR, Media};
use crate::report::Refusal;
use crate::room;
use crate::sha256;
use crate::slices::is_device;
use crate::source::Range;
use std::collections::{BTreeMap, BTreeSet};
use std::io::{self, BufReader, Read};
use std::sync::Arc;

/// The most bytes of the log, unpacked.
const LOG_MAX: u64 = 1 << 30;
/// What the filter may keep: names, and their bytes.
const KEPT_MAX: usize = 64 << 10;
const KEPT_BYTES_MAX: usize = 16 << 20;
/// The small files that are read, and their bytes all together.
const FILES_MAX: usize = 256;
const FILES_BYTES_MAX: u64 = 32 << 20;
/// How many of them may be of LVM's volume groups, one for each.
const GROUPS_MAX: usize = 64;

/// `facts::read` takes it apart; a test can build one from fixtures without
/// any media.
#[derive(Debug, Clone, Default)]
pub struct Backup {
    pub serial: Option<String>,
    pub made: Option<String>,
    /// By their names in `images/all.tar.gz`, `tmp/mountlist.txt`.
    pub records: BTreeMap<String, Small>,
    pub log: Log,
    pub names: Names,
    /// By path without the first slash, `etc/fstab`.
    pub files: BTreeMap<String, Small>,
    /// The loaders on the ESP, by the same paths: size and SHA-256.
    pub loaders: BTreeMap<String, (u64, String)>,
    /// Names on the ESP that are empty directories: the file lists don't
    /// tell those from files.
    pub dirs: BTreeSet<String>,
    pub notes: Vec<Note>,
}

/// A missing or damaged log is no refusal, only a note.
///
/// # Errors
///
/// A file list that can't be read, or too many names or small files.
pub fn backup(media: &Media, tools: &Tools) -> Result<Backup, Refusal> {
    // autorewritten
    let mut b = Backup {
        serial: media.serial.clone(),
        made: media.records.made.clone(),
        records: media.record_files.clone(),
        ..Backup::default()
    };
    match log(media) {
        Ok(log) => b.log = log,
        Err(text) => b.notes.push(Note {
            code: "no_log",
            text,
        }),
    }
    b.names.kept = kept(media)?;
    let files = small(&b.names)?;
    b.files = media.small_files(tools, &b.names, &files, FILES_BYTES_MAX);
    b.dirs = empty_dirs(media, tools, &b.names);
    b.loaders = loaders(media, tools, &b.names);
    count(media, mount_points(&b), &mut b.names)?;
    Ok(b)
}

/// Those of the `leaves` that are directories.
fn empty_dirs(media: &Media, tools: &Tools, names: &Names) -> BTreeSet<String> {
    // Only what each one is matters: of a file no byte is kept.
    let leaves: Vec<_> = leaves(names).map(|n| (n.to_owned(), 0)).collect();
    let found = media.small_files(tools, names, &leaves, 0).into_iter();
    let dirs = found.filter(|(_, what)| *what == Small::Unreadable(IS_DIR.into()));
    dirs.map(|(name, _)| name).collect()
}

/// Counts the names on MEDIA for the directories DIRS, and what room the big
/// files took: all of NAMES but `kept`.
///
/// # Errors
///
/// A file list that can't be read.
fn count(
    media: &Media,
    dirs: impl IntoIterator<Item = String>,
    names: &mut Names,
) -> Result<(), Refusal> {
    // autorewritten
    let mut counter = Counter::new(dirs);
    each_name(media, |name, set| {
        counter.add(name, set);
        Ok(())
    })?;
    for (name, bytes) in room::bigs(media) {
        counter.room(name, bytes);
    }
    counter.done(names);
    Ok(())
}

/// The log's sections, or why there are none.
pub(crate) fn log(media: &Media) -> Result<Log, String> {
    // autorewritten
    let place = media
        .log
        .as_ref()
        .ok_or("Mondo's log isn't in the backup")?;
    let read = || -> io::Result<Log> {
        let r = Range::whole(Arc::new(media.file(place)?));
        let mut head = [0; 2];
        let packed = r.peek(0, &mut head)? == 2 && head == [0x1f, 0x8b];
        let text: Box<dyn Read> = if packed {
            Box::new(Gunzip::new(r, LOG_MAX))
        } else {
            Box::new(r.take(LOG_MAX))
        };
        logfile::read(&mut BufReader::new(text))
    };
    read().map_err(|e| format!("Mondo's log can't be read, so nothing of it is used: {e}"))
}

/// Gives F every name in the file lists, with its set, and then those of the big
/// files, which have none.  Each is without its first slash; big files below `/dev`,
/// which are partition images, are left out.
///
/// # Errors
///
/// A file list that can't be read, or what F gives: nothing comes after it.
pub(crate) fn each_name(
    media: &Media,
    mut f: impl FnMut(&[u8], Option<u32>) -> Result<(), Refusal>,
) -> Result<(), Refusal> {
    // autorewritten
    let mut give = |name: &[u8], set| f(name.strip_prefix(b"/").unwrap_or(name), set);
    for s in &media.sets {
        // A set without a list isn't passed over: nobody would know what is in it,
        // and `Small::Absent` is to mean that the backup doesn't have a file.
        let names = media.names(s).and_then(|n| n.ok_or("it is missing".into()));
        let names = names.map_err(|e| {
            let text = format!("the file list of set {} can't be read: {e}", s.number);
            Refusal::new("unreadable", text)
        })?;
        for name in names {
            give(&name, Some(s.number))?;
        }
    }
    let bigs = media.bigs.iter().map(|b| &b.info.name);
    for name in bigs.filter(|n| !is_device(n)) {
        give(name, None)?;
    }
    Ok(())
}

/// The names that the filter wants, for `Names::kept`.
fn kept(media: &Media) -> Result<BTreeMap<String, Option<u32>>, Refusal> {
    // autoreviewed: original kept
    let mut kept = BTreeMap::new();
    let mut bytes = 0;
    each_name(media, |n, set| {
        if !wanted(n) {
            return Ok(());
        }
        bytes += n.len();
        // A name that isn't UTF-8 is none that is looked for.
        kept.insert(String::from_utf8_lossy(n).into_owned(), set);
        if kept.len() > KEPT_MAX || bytes > KEPT_BYTES_MAX {
            let text = "the file lists have more names below /boot than any system";
            return Err(Refusal::new("not_understood", text));
        }
        Ok(())
    })?;
    Ok(kept)
}

/// The files to read, and the most of each.
fn small(names: &Names) -> Result<Vec<(String, u64)>, Refusal> {
    // autorewritten
    let sized = |n: &String| names::small(n).map(|max| (n.clone(), max));
    let files: Vec<_> = names.kept.keys().filter_map(sized).collect();
    let group = |n: &str| n.starts_with("etc/lvm/backup/");
    let groups = files.iter().filter(|(n, _)| group(n)).count();
    if files.len() > FILES_MAX || groups > GROUPS_MAX {
        let text = "the system has more loader entries or volume groups than can be read";
        return Err(Refusal::new("not_understood", text));
    }
    Ok(files)
}

/// The names on an ESP that nothing is below and that have no suffix: any of them
/// can be an empty directory.
fn leaves(names: &Names) -> impl Iterator<Item = &str> {
    let bare = |n: &str| n.rsplit('/').next().is_some_and(|file| !file.contains('.'));
    let all = names.kept.keys().map(String::as_str);
    all.filter(move |n| esp(n).is_some() && bare(n) && !has_children(names, n))
}

/// Whether NAME is a directory by the names alone.
pub(super) fn has_children(names: &Names, name: &str) -> bool {
    let below = format!("{name}/");
    let next = names.kept.range(below.clone()..).next();
    next.is_some_and(|(n, _)| n.starts_with(&below))
}

/// Size and SHA-256 of the loaders on an ESP, without those that can't be read.
fn loaders(media: &Media, tools: &Tools, names: &Names) -> BTreeMap<String, (u64, String)> {
    // autorewritten
    let compared = |n: &&String| esp(n).is_some_and(|(_, path)| is_loader(path));
    let loaders = names.kept.keys().filter(compared);
    let wanted: Vec<_> = loaders.map(|n| (n.clone(), LOADERS_MAX)).collect();
    let files = media.small_files(tools, names, &wanted, LOADERS_MAX);
    let sum = |(n, file)| match file {
        Small::Bytes(b) => Some((n, (b.len() as u64, sha256::hex(&b)))),
        Small::Absent | Small::Unreadable(_) => None,
    };
    files.into_iter().filter_map(sum).collect()
}

/// Without the first slash: those of fstab, the mountlist and `mount` in the log, or
/// `df` there, as far as they can be read.  A bad one of the first two stops the run
/// later, with its line.
fn mount_points(b: &Backup) -> BTreeSet<String> {
    // autorewritten
    let mut all = Vec::new();
    let fstab = bytes(&b.files, "etc/fstab").or_else(|| bytes(&b.records, "etc/fstab"));
    if let Some(Ok(lines)) = fstab.map(tables::fstab) {
        all.extend(lines.into_iter().map(|l| l.file));
    }
    if let Some(Ok(rows)) = bytes(&b.records, "tmp/mountlist.txt").map(mountlist::parse) {
        all.extend(rows.into_iter().map(|r| r.mount));
    }
    // One made by hand is only in the log.  What is neither on a device nor a
    // share (`/proc`) keeps its files with the file system above it.  An image has
    // its file's name there, or a loop device.
    let own = |device: &str, kind: &str, target| {
        let counts = device.starts_with("/dev/") || tables::share(device, kind) || kind == IMAGE;
        counts.then_some(target)
    };
    if let Some(Ok(mounts)) = b.log.mounts.here().map(|t| tables::mounts(t)) {
        let by_mount = |m: tables::Mounted| own(&m.source, &m.fstype, m.target);
        all.extend(mounts.into_iter().filter_map(by_mount));
    } else if let Some(Ok(rows)) = b.log.df.here().map(|t| tables::df(t)) {
        let by_df = |r: tables::DfRow| own(&r.device, &r.kind, r.target);
        all.extend(rows.into_iter().filter_map(by_df));
    }
    // `swap`, `none` and `lvm` are no paths.
    let paths = all.iter().filter_map(|m| m.strip_prefix('/'));
    paths.map(Into::into).collect()
}

/// What is in the file NAME, if that could be read.
fn bytes<'a>(files: &'a BTreeMap<String, Small>, name: &str) -> Option<&'a [u8]> {
    match files.get(name)? {
        Small::Bytes(b) => Some(b),
        Small::Absent | Small::Unreadable(_) => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::Found;

    #[test]
    fn a_mount_made_by_hand_has_its_files_counted() {
        let mut b = Backup::default();
        let fstab = b"/dev/vda1 / ext4 defaults\n/dev/vda2 /home ext4 defaults\n";
        b.files
            .insert("etc/fstab".into(), Small::Bytes(fstab.to_vec()));
        let mounts = b"proc on /proc type proc (rw)\n\
                       /dev/vda1 on / type ext4 (rw)\n\
                       /dev/vdc1 on /mnt/by hand type ext4 (rw)\n\
                       box:/x on /srv type nfs (rw)\n\
                       /var/lib/snapd/snaps/a_1.snap on /snap/a/1 type squashfs (ro)\n";
        b.log.mounts = Found::Here(mounts.to_vec());
        let all: Vec<_> = mount_points(&b).into_iter().collect();
        assert_eq!(all, ["", "home", "mnt/by hand", "snap/a/1", "srv"]);
        // Without that list: by the other one in the log.
        b.log.mounts = Found::Here(b"?".to_vec());
        assert_eq!(mount_points(&b).len(), 2);
        let df = b"Filesystem Type 1K-blocks Used Available Use% Mounted on\n\
                   /dev/vdc1 ext4 100 40 50 45% /mnt/by hand\n\
                   box:/x nfs 100 40 60 40% /srv\n\
                   none squashfs 100 100 0 100% /snap/a/1\n";
        b.log.df = Found::Here(df.to_vec());
        let all: Vec<_> = mount_points(&b).into_iter().collect();
        assert_eq!(all, ["", "home", "mnt/by hand", "snap/a/1", "srv"]);
    }
}

/// The real backups in `tests/fixtures/layout`, without their media.
#[cfg(test)]
pub(crate) mod fixture {
    use super::*;
    use crate::media::{IS_LINK, LAYOUT_RECORDS};
    use std::path::{Path, PathBuf};

    pub(crate) const ALL: [&str; 3] = ["deb", "ubuefi", "rlvm"];

    fn dir(name: &str) -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/layout")
            .join(name)
    }

    /// Every backup here whose restore was approved, sorted.  Only these have the file
    /// `room`.  kali-old-kernel hasn't: its medium is gone, and its test didn't pass.
    pub(crate) fn whole() -> Vec<String> {
        let all = std::fs::read_dir(dir("")).unwrap().map(Result::unwrap);
        let all = all.filter(|d| d.path().join("room").exists());
        let mut all: Vec<_> = all.map(|d| d.file_name().into_string().unwrap()).collect();
        all.sort_unstable();
        all
    }

    fn text(path: &Path) -> String {
        std::fs::read_to_string(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
    }

    /// The log as it is cut.
    pub(crate) fn log(name: &str) -> Vec<u8> {
        std::fs::read(dir(name).join("log")).unwrap()
    }

    /// The real backup NAME: `deb`, `ubuefi`, `rlvm` or a test guest's.
    pub(crate) fn load(name: &str) -> Backup {
        read(&dir(name))
    }

    /// TEXT cut short, with bits turned over, and with lines lost, doubled
    /// and swapped.  Some hundred of each: every place in a short text.
    pub(crate) fn damaged(text: &[u8], mut f: impl FnMut(Vec<u8>)) {
        for n in (0..text.len()).step_by(text.len() / 150 + 1) {
            f(text[..n].to_vec());
        }
        for n in (0..text.len()).step_by(text.len() / 250 + 1) {
            let mut t = text.to_vec();
            t[n] ^= 1 << (n % 8);
            f(t);
        }
        let lines: Vec<_> = text.split_inclusive(|&b| b == b'\n').collect();
        for n in 0..lines.len() {
            let (before, rest) = lines.split_at(n);
            f([before, &rest[1..]].concat().concat());
            f([before, &rest[..1], rest].concat().concat());
            if let [a, b, after @ ..] = rest {
                f([before, &[*b, *a], after].concat().concat());
            }
        }
    }

    /// The backup whose fixture is in DIR: one of the three, one that
    /// tests/model/make.py wrote, or a new real one.
    pub(crate) fn read(dir: &Path) -> Backup {
        let split = |file: &str| -> Vec<(String, String)> {
            let text = text(&dir.join(file));
            let pair = |l: &str| l.split_once(' ').map(|(a, b)| (a.to_owned(), b.to_owned()));
            text.lines().map(|l| pair(l).unwrap()).collect()
        };
        let small = |path: PathBuf| std::fs::read(path).map_or(Small::Absent, Small::Bytes);
        let record = |n: &str| (n.to_owned(), small(dir.join("records").join(n)));
        let mut b = Backup {
            serial: Some(text(&dir.join("serial")).trim().to_owned()),
            records: LAYOUT_RECORDS.map(record).into(),
            log: logfile::read(&mut std::fs::read(dir.join("log")).unwrap().as_slice()).unwrap(),
            ..Backup::default()
        };
        let cfg = text(&dir.join("records/tmp/mondorestore.cfg"));
        b.made = cfg
            .lines()
            .find_map(|l| l.strip_prefix("datestamp "))
            .map(Into::into);
        for (set, n) in split("names") {
            b.names.kept.insert(n, set.parse().ok());
        }
        for (file, to) in [("below", &mut b.names.below), ("bigs", &mut b.names.bigs)] {
            let count = |(n, d): (String, String)| (d[1..].to_owned(), n.parse().unwrap());
            to.extend(split(file).into_iter().map(count));
        }
        // Only of a backup of the whole system.
        if dir.join("room").exists() {
            for (what, rest) in split("room") {
                let (n, dirs) = rest.split_once(' ').unwrap();
                let n = n.parse().unwrap();
                let mut dirs: Vec<String> = dirs.split('\t').map(|d| d[1..].into()).collect();
                match &what[..] {
                    "sets" => b.names.sets.insert(dirs, n),
                    "big" => b.names.big_bytes.insert(dirs.remove(0), n),
                    _ => panic!("{}: room: {what}", dir.display()),
                };
            }
        }
        let odd: BTreeMap<_, _> = split("odd").into_iter().map(|(k, n)| (n, k)).collect();
        for (n, set) in &b.names.kept {
            let file = match odd.get(n).map(String::as_str) {
                Some("l") => Small::Unreadable(IS_LINK.into()),
                Some("d") => Small::Unreadable(IS_DIR.into()),
                _ if set.is_none() => Small::Unreadable("it was backed up as a big file".into()),
                _ => small(dir.join("files").join(n)),
            };
            if file == Small::Unreadable(IS_DIR.into()) {
                b.dirs.insert(n.clone());
            } else if file == Small::Absent && names::GRUBENV.contains(&&n[..]) {
                // Those cut before 2026-12-24 lack it: none had `env_block`.
            } else if names::small(n).is_some() {
                assert_ne!(file, Small::Absent, "{}: {n}", dir.display());
                b.files.insert(n.clone(), file);
            }
        }
        for (size, rest) in split("loaders") {
            let (sum, n) = rest.split_once(' ').unwrap();
            let sum = (size.parse().unwrap(), sum.to_owned());
            b.loaders.insert(n.to_owned(), sum);
        }
        b
    }

    /// One medium each, unpacked, in the directory `BKO_MONDO_LAYOUT_MEDIA`.
    fn real(name: &str) -> Backup {
        let top =
            std::env::var("BKO_MONDO_LAYOUT_MEDIA").expect("BKO_MONDO_LAYOUT_MEDIA isn't set");
        let tools = Tools::find(&crate::codec::TOOL_DIRS.map(Path::new));
        let media = Media::open(&[Path::new(&top).join(name)], &tools).unwrap();
        backup(&media, &tools).unwrap()
    }

    #[test]
    #[ignore = "needs the real backups in BKO_MONDO_LAYOUT_MEDIA"]
    fn real_media_give_what_the_fixtures_hold() {
        for name in ALL {
            let (real, cut) = (real(name), load(name));
            assert_eq!(
                (&real.serial, &real.made),
                (&cut.serial, &cut.made),
                "{name}"
            );
            assert_eq!(real.records, cut.records, "{name}");
            assert_eq!(real.files, cut.files, "{name}");
            assert_eq!(real.loaders, cut.loaders, "{name}");
            assert_eq!(real.dirs, cut.dirs, "{name}");
            assert_eq!(real.names, cut.names, "{name}");
            assert_eq!(
                format!("{:?}", real.log),
                format!("{:?}", cut.log),
                "{name}"
            );
            assert_eq!(real.notes, [], "{name}");
        }
    }
}
