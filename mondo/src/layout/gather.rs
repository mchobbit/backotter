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
    use crate::afio::tests as afio;
    use crate::entry::Time;
    use crate::gzip::tests::pack;
    use crate::layout::{Bad, Found};
    use crate::media::{Format, IS_LINK, Medium, Place, Records, SetFile};
    use crate::slices::{Abi, BigFile, Slice0};
    use crate::target::testing::Tmp;
    use std::fs::{self, File};
    use std::os::unix::fs::FileExt;
    use std::sync::atomic::{AtomicU32, Ordering};

    // Media in a directory of their own.

    /// One medium, empty at first: each test puts on it what it needs.
    struct Disc {
        dir: Tmp,
        media: Media,
    }

    impl Disc {
        fn new() -> Self {
            // autorewritten
            static N: AtomicU32 = AtomicU32::new(0);
            let dir = Tmp::new(&format!("gather{}", N.fetch_add(1, Ordering::Relaxed)));
            let discs = vec![Medium {
                number: 1,
                dir: dir.0.clone(),
            }];
            let media = Media {
                discs,
                serial: None,
                records: Records::default(),
                sets: Vec::new(),
                bigs: Vec::new(),
                missing_bigs: Vec::new(),
                short_lists: false,
                big_xattrs: None,
                big_acls: None,
                log: None,
                record_files: BTreeMap::new(),
                notes: Vec::new(),
            };
            Self { dir, media }
        }

        fn put(&self, name: &str, data: impl AsRef<[u8]>) -> Place {
            fs::write(self.dir.0.join(name), data).unwrap();
            place(name)
        }

        /// Adds set NUMBER: its LIST, and the files in it.
        fn set(&mut self, number: u32, list: impl AsRef<[u8]>, files: &[Vec<u8>]) {
            // autorewritten
            let set = [files.concat(), afio::trailer(0)].concat();
            let size = set.len() as u64;
            let set = SetFile {
                number,
                format: Format::Afio,
                codec: None,
                place: self.put(&format!("{number}.afio"), set),
                size,
                filelist: Some(self.put(&format!("filelist.{number}"), list)),
                xattrs: None,
                acls: None,
            };
            self.media.sets.push(set);
        }

        /// Adds the big file NAME, which took so many BLOCKS of 512 bytes.  Its
        /// slice 0 comes back, for the test to change.
        fn big(&mut self, name: &str, blocks: u64) -> &mut Slice0 {
            // autorewritten
            let time = Time::default();
            let info = Slice0 {
                abi: Abi::X86_64,
                name: name.into(),
                md5: Some([7; 16]),
                dev: 1,
                ino: 2,
                nlink: 1,
                mode: 0o100_644,
                uid: 0,
                gid: 0,
                size: 1 << 30,
                block_size: 4096,
                blocks,
                atime: time,
                mtime: time,
                ctime: time,
                ntfs: false,
            };
            self.media.bigs.push(BigFile {
                number: 0,
                info,
                parts: Vec::new(),
                cut: None,
                had_holes: false,
            });
            &mut self.media.bigs.last_mut().unwrap().info
        }

        fn log(&mut self, text: impl AsRef<[u8]>) {
            self.media.log = Some(self.put("log", text));
        }

        fn backup(&self) -> Result<Backup, Refusal> {
            backup(&self.media, &Tools::default())
        }
    }

    fn place(rel: &str) -> Place {
        Place {
            medium: 0,
            rel: rel.into(),
        }
    }

    /// On a medium that isn't there.  The words of that error are the crate's own, not the
    /// system's.
    fn nowhere() -> Place {
        Place {
            medium: 9,
            ..place("x")
        }
    }

    fn file(name: &str, data: impl AsRef<[u8]>) -> Vec<u8> {
        afio::plain(name.as_bytes(), data.as_ref())
    }

    fn directory(name: &str) -> Vec<u8> {
        afio::old([1, 3, 0o040_755, 0, 0, 2, 0, 5], name.as_bytes(), b"")
    }

    fn link(name: &str, to: &str) -> Vec<u8> {
        let fields = [1, 4, 0o120_777, 0, 0, 1, 0, 5];
        afio::old(fields, name.as_bytes(), to.as_bytes())
    }

    fn bytes_of(data: impl AsRef<[u8]>) -> Small {
        Small::Bytes(data.as_ref().to_vec())
    }

    fn unreadable(why: &str) -> Small {
        Small::Unreadable(why.into())
    }

    fn by_name<T, const N: usize>(all: [(&str, T); N]) -> BTreeMap<String, T> {
        all.map(|(name, value)| (name.to_owned(), value)).into()
    }

    /// Names that are kept, all of them from set 0.
    fn names<S: AsRef<str>>(all: impl IntoIterator<Item = S>) -> Names {
        let kept = all.into_iter().map(|n| (n.as_ref().to_owned(), Some(0)));
        Names {
            kept: kept.collect(),
            ..Names::default()
        }
    }

    /// Of the names KEPT only the number: a failed test would print megabytes of them.
    fn how_many(kept: Result<BTreeMap<String, Option<u32>>, Refusal>) -> Result<usize, Refusal> {
        kept.map(|all| all.len())
    }

    fn too_many_names() -> Refusal {
        let text = "the file lists have more names below /boot than any system";
        Refusal::new("not_understood", text)
    }

    fn too_many_files() -> Refusal {
        let text = "the system has more loader entries or volume groups than can be read";
        Refusal::new("not_understood", text)
    }

    /// The SHA-256 of `abc`, of nothing and of a million `a`, as sha256sum gives them.
    const ABC: &str = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
    const NOTHING: &str = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";
    const MILLION: &str = "cdc76e5c9914fb9281a1c7e284d73e67f1809a48a497200e046d39ccc7112cd0";

    // The whole.

    /// Media with something of everything.
    fn whole() -> Disc {
        // autorewritten
        let mut d = Disc::new();
        d.media.serial = Some("0a0b".into());
        d.media.records.made = Some("Tue Dec 22".into());
        d.media.record_files = by_name([
            ("etc/fstab", bytes_of("/dev/sda9 /not-this ext4\n")),
            ("etc/raidtab", Small::Absent),
            (
                "tmp/mountlist.txt",
                bytes_of("/dev/sda3 /srv ext4 1024 x\n"),
            ),
        ]);
        d.log(
            "mount result:\n----------\n\
             /dev/sdb1 on /mnt/hand type ext4 (rw)\n\
             proc on /proc type proc (rw)\n----------\n",
        );
        // The first set isn't number 0: a set goes by its number, not by its place.
        d.set(
            4,
            "/\n/etc/fstab\n/etc/gone\n/boot\n/boot/vmlinuz\n/srv/a\n/srv/lost+found\n",
            &[
                file("etc/fstab", "/dev/sda2 /home ext4\n"),
                file("boot/vmlinuz", "4"),
            ],
        );
        d.set(
            5,
            "/boot/vmlinuz\n/etc/hostname\n/etc/crypttab\n/boot/efi/EFI/a/shimx64.efi\n\
             /boot/efi/EFI/a/grubx64.efi\n/boot/efi/EFI/a/fbx64.efi\n/boot/efi/EFI/none\n\
             /boot/efi/EFI/text\n/boot/efi/EFI/zero\n/boot/efi/EFI/link\n/boot/none\n",
            &[
                file("boot/vmlinuz", "5"),
                link("etc/hostname", "name"),
                file("boot/efi/EFI/a/shimx64.efi", "abc"),
                file("boot/efi/EFI/a/grubx64.efi", ""),
                file("boot/efi/EFI/a/fbx64.efi", "abc"),
                directory("boot/efi/EFI/none"),
                file("boot/efi/EFI/text", "text"),
                file("boot/efi/EFI/zero", ""),
                link("boot/efi/EFI/link", "text"),
                directory("boot/none"),
            ],
        );
        d.set(6, "/home/a\n/mnt/hand/a\n/mnt/hand/b\n/proc/x\n", &[]);
        d.set(7, "/home/b\n", &[]);
        // Two names of one file.
        for name in ["/home/film", "/home/link"] {
            d.big(name, 8).nlink = 2;
        }
        d.big("/boot/big", 16);
        d.big("/dev/sda7", 1 << 20);
        d
    }

    #[test]
    fn a_backup_has_all_that_its_media_say() {
        // autorewritten
        let d = whole();
        let b = d.backup().unwrap();

        assert_eq!(b.serial.as_deref(), Some("0a0b"));
        assert_eq!(b.made.as_deref(), Some("Tue Dec 22"));
        assert_eq!(b.records, d.media.record_files);
        assert_eq!(b.notes, []);
        let mounts = "/dev/sdb1 on /mnt/hand type ext4 (rw)\nproc on /proc type proc (rw)\n";
        assert_eq!(b.log.mounts, Found::Here(mounts.into()));

        let missing = "the file list of set 5 has it, the set doesn't";
        let files = [
            ("etc/fstab", bytes_of("/dev/sda2 /home ext4\n")),
            ("etc/hostname", unreadable(IS_LINK)),
            ("etc/crypttab", unreadable(missing)),
        ];
        assert_eq!(b.files, by_name(files));
        let loaders = [
            ("boot/efi/EFI/a/shimx64.efi", (3, ABC.to_owned())),
            ("boot/efi/EFI/a/grubx64.efi", (0, NOTHING.to_owned())),
        ];
        assert_eq!(b.loaders, by_name(loaders));
        // Not `boot/none`, which is on no ESP.
        assert_eq!(b.dirs, ["boot/efi/EFI/none".to_owned()].into());
    }

    #[test]
    fn the_names_of_a_backup_are_kept_and_counted() {
        // autorewritten
        let kept = [
            ("etc/fstab", Some(4)),
            // The later set's.
            ("boot/vmlinuz", Some(5)),
            ("etc/hostname", Some(5)),
            ("etc/crypttab", Some(5)),
            ("boot/efi/EFI/a/shimx64.efi", Some(5)),
            ("boot/efi/EFI/a/grubx64.efi", Some(5)),
            ("boot/efi/EFI/a/fbx64.efi", Some(5)),
            ("boot/efi/EFI/none", Some(5)),
            ("boot/efi/EFI/text", Some(5)),
            ("boot/efi/EFI/zero", Some(5)),
            ("boot/efi/EFI/link", Some(5)),
            ("boot/none", Some(5)),
            ("boot/big", None),
        ];
        let sets = [
            (vec!["", "etc", "srv"], 1),
            (vec!["", "etc"], 1),
            // Set 7, the last one, doesn't count.
            (vec!["", "home", "mnt/hand"], 1),
        ];
        let sets = sets.map(|(dirs, n)| (dirs.into_iter().map(Into::into).collect(), n));
        let want = Names {
            kept: by_name(kept),
            below: by_name([
                // `boot`, 10 names below it (vmlinuz is in two sets), the big file there and
                // `/proc/x`.
                ("", 13),
                ("etc", 4),
                ("home", 4),
                ("mnt/hand", 2),
                ("srv", 1),
                ("usr", 0),
                ("var", 0),
            ]),
            bigs: by_name([("", 1), ("home", 2)]),
            sets: sets.into(),
            // The room of a file with two names counts once.
            big_bytes: by_name([("", 8192), ("home", 4096)]),
        };
        assert_eq!(whole().backup().unwrap().names, want);
    }

    #[test]
    fn a_backup_without_a_good_log_has_a_note() {
        // autorewritten
        let mut d = Disc::new();
        d.set(0, "/a\n", &[]);
        let note = |text: &str| Note {
            code: "no_log",
            text: text.into(),
        };
        let missing = "Mondo's log isn't in the backup";
        let bad = "Mondo's log can't be read, so nothing of it is used: a medium that isn't there";
        for (log, text) in [(None, missing), (Some(nowhere()), bad)] {
            d.media.log = log;
            let b = d.backup().unwrap();
            assert_eq!(b.notes, [note(text)]);
            assert_eq!(b.log.mounts, Found::Absent);
            // The rest is there all the same.
            assert_eq!(b.names.below[""], 1);
        }
    }

    #[test]
    fn a_backup_is_refused_for_its_lists() {
        // autorewritten
        let mut d = Disc::new();
        let groups: Vec<_> = (0..65).map(|n| format!("/etc/lvm/backup/{n}\n")).collect();
        d.set(0, groups.concat(), &[]);
        assert_eq!(d.backup().unwrap_err(), too_many_files());
        // What is wrong with the lists themselves comes first.
        d.set(1, "", &[]);
        d.media.sets[1].filelist = None;
        let text = "the file list of set 1 can't be read: it is missing";
        assert_eq!(d.backup().unwrap_err(), Refusal::new("unreadable", text));
    }

    #[test]
    fn the_small_files_have_32_mib_together() {
        // autorewritten
        // The first 32 use it all up.  A file of 1 byte is then too long, an empty one isn't.
        let sizes: Vec<usize> = [vec![1 << 20; 32], vec![1, 0]].concat();
        let name = |n: usize| format!("boot/loader/entries/{n:02}.conf");
        let list: Vec<_> = (0..34).map(|n| format!("/{}\n", name(n))).collect();
        let files = sizes.iter().enumerate();
        let files = files.map(|(n, &size)| file(&name(n), vec![b'x'; size]));
        let mut d = Disc::new();
        d.set(0, list.concat(), &files.collect::<Vec<_>>());
        let got = d.backup().unwrap().files;
        let got = got.into_values().map(|file| match file {
            Small::Bytes(b) => Ok(b.len()),
            bad => Err(bad),
        });
        let mut want: Vec<_> = sizes.into_iter().map(Ok).collect();
        want[32] = Err(unreadable("it is too long"));
        assert_eq!(got.collect::<Vec<_>>(), want);
    }

    // The log.

    const DF: &str = "df result:\n----------\nx\n----------\n";

    #[test]
    fn the_log_is_read_packed_or_not() {
        // autorewritten
        let mut d = Disc::new();
        let long = "x\n".repeat(100 << 10) + DF;
        for text in [DF.into(), pack(DF.as_bytes()), pack(long.as_bytes())] {
            d.log(text);
            assert_eq!(log(&d.media).unwrap().df, Found::Here(b"x\n".to_vec()));
        }
        // By its first two bytes alone, not by one of them.
        for start in ["", "\u{1f}", "\u{1f}\n", "\n\u{1f}"] {
            d.log(format!("{start}\n{DF}"));
            assert!(log(&d.media).unwrap().df.here().is_some(), "{start:?}");
            d.log(start);
            assert_eq!(log(&d.media).unwrap().df, Found::Absent, "{start:?}");
        }
        d.log([b"?\x8b\n", DF.as_bytes()].concat());
        assert!(log(&d.media).unwrap().df.here().is_some());
    }

    #[test]
    fn why_there_is_no_log() {
        // autorewritten
        let mut d = Disc::new();
        let why = |d: &Disc| log(&d.media).unwrap_err();
        assert_eq!(why(&d), "Mondo's log isn't in the backup");
        let start = "Mondo's log can't be read, so nothing of it is used: ";
        d.media.log = Some(nowhere());
        assert_eq!(why(&d), format!("{start}a medium that isn't there"));
        // Nothing of one that is cut off is used, though its section was whole.
        let packed = pack(DF.as_bytes());
        for len in [2, packed.len() - 1] {
            d.log(&packed[..len]);
            let text = format!("{start}the compressed data end too soon");
            assert_eq!(why(&d), text, "{len}");
        }
    }

    #[test]
    fn a_log_is_read_up_to_its_limit() {
        // autorewritten
        const LIMIT: u64 = 1 << 30;
        let mut d = Disc::new();
        d.media.log = Some(place("log"));
        // The dashes that end the section are the last bytes within the limit.  With one byte
        // less they are too few, and with one more they have an `x` behind them: either way
        // the section has no end.  What is before it is a hole, which takes no room.
        let text = format!("\n{}x", DF.trim_end());
        let at = LIMIT + 1 - text.len() as u64;
        let file = File::create(d.dir.0.join("log")).unwrap();
        file.write_all_at(text.as_bytes(), at).unwrap();
        assert_eq!(log(&d.media).unwrap().df, Found::Here(b"x\n".to_vec()));
    }

    // The names.

    #[test]
    fn each_name_comes_with_its_set_and_without_its_first_slash() {
        // autorewritten
        let mut d = Disc::new();
        d.set(3, "/\n/a\nb/\n//c\n/dev/sda\n", &[]);
        d.set(8, b"/a\n\n/\xff\n", &[]);
        for name in ["/big", "/dev/sda1", "//dev/sda2", "/dev", "//devil", "/a"] {
            d.big(name, 8);
        }
        // Slice 0 calls it an image, but it isn't below `/dev`.
        d.big("/ntfs", 8).ntfs = true;
        let want: [(&[u8], _); 13] = [
            (b"", Some(3)),
            (b"a", Some(3)),
            (b"b/", Some(3)),
            (b"/c", Some(3)),
            // Only big files are left out there.
            (b"dev/sda", Some(3)),
            (b"a", Some(8)),
            // An empty line.
            (b"", Some(8)),
            (b"\xff", Some(8)),
            (b"big", None),
            (b"dev", None),
            (b"/devil", None),
            (b"a", None),
            (b"ntfs", None),
        ];
        let mut all = Vec::new();
        let take = |name: &[u8], set| {
            all.push((name.to_vec(), set));
            Ok(())
        };
        each_name(&d.media, take).unwrap();
        assert_eq!(all, want.map(|(name, set)| (name.to_vec(), set)));
        // An error ends it, in a set and among the big files.
        for last in [2, 9] {
            let mut met = 0;
            let stop = |_: &[u8], _| {
                met += 1;
                let more = met < last;
                more.then_some(()).ok_or(Refusal::new("stop", "here"))
            };
            let e = each_name(&d.media, stop).unwrap_err();
            assert_eq!((e, met), (Refusal::new("stop", "here"), last));
        }
    }

    #[test]
    fn a_file_list_that_cannot_be_read_ends_it() {
        // autorewritten
        let mut d = Disc::new();
        d.set(3, "/a\n", &[]);
        d.set(8, "/b\n", &[]);
        d.big("/big", 8);
        for (list, why) in [
            (None, "it is missing"),
            (Some(nowhere()), "a medium that isn't there"),
        ] {
            d.media.sets[1].filelist = list;
            let mut met = Vec::new();
            let e = each_name(&d.media, |name, _| {
                met.push(name.to_vec());
                Ok(())
            });
            let text = format!("the file list of set 8 can't be read: {why}");
            assert_eq!(e, Err(Refusal::new("unreadable", text)));
            assert_eq!(met, [b"a"]);
        }
    }

    #[test]
    fn the_names_kept_are_those_wanted_and_where_they_were_last() {
        // autorewritten
        let mut d = Disc::new();
        d.set(2, "/boot\n/boot/a\n/boot/b\n/srv/a\n/etc/fstab\n", &[]);
        d.set(3, b"/boot/a\n/boot/\xff\n/boot/c\n", &[]);
        d.big("/boot/c", 8);
        d.big("/srv/big", 8);
        let want = [
            ("boot/a", Some(3)),
            ("boot/b", Some(2)),
            ("boot/c", None),
            ("boot/\u{fffd}", Some(3)),
            ("etc/fstab", Some(2)),
        ];
        assert_eq!(kept(&d.media), Ok(by_name(want)));
        d.media.sets[0].filelist = None;
        assert_eq!(kept(&d.media).unwrap_err().code, "unreadable");
    }

    #[test]
    fn so_many_names_are_kept() {
        // autorewritten
        let mut d = Disc::new();
        let list: Vec<_> = (0..65_536).map(|n| format!("/boot/{n}\n")).collect();
        d.set(0, list.concat(), &[]);
        // One that comes again isn't one more, nor is one that isn't wanted.
        d.set(1, "/boot/7\n/srv/x\n", &[]);
        assert_eq!(how_many(kept(&d.media)), Ok(65_536));
        d.big("/boot/x", 8);
        assert_eq!(how_many(kept(&d.media)), Err(too_many_names()));
        assert_eq!(d.backup().unwrap_err(), too_many_names());
    }

    #[test]
    fn so_many_bytes_of_names_are_kept() {
        // autorewritten
        const MIB: usize = 1 << 20;
        let mut d = Disc::new();
        // Each has 1 MiB less 16 bytes, without its slash.
        let len = MIB - 16 - "boot/".len();
        // The first one isn't UTF-8: its bytes count as they are in the list.  In the text
        // that is kept they are three times as many.
        let name = |byte| [b"/boot/", &vec![byte; len][..], b"\n"].concat();
        let list = b"\xffabcdefg".map(name).concat();
        // The bytes of a name count each time that it comes.
        d.set(0, &list, &[]);
        d.set(1, &list, &[]);
        let rest = |len: usize| format!("/srv/{}\n/boot/{}\n", "x".repeat(999), "y".repeat(len));
        // 16 names have left 16 bytes each: 256, 5 of them for `boot/`.
        d.set(2, rest(251), &[]);
        assert_eq!(how_many(kept(&d.media)), Ok(9));
        d.put("filelist.2", rest(252));
        assert_eq!(how_many(kept(&d.media)), Err(too_many_names()));
    }

    // The files.

    #[test]
    fn the_files_to_read_and_the_most_of_each() {
        // autorewritten
        let all = names([
            "boot/grub/grub.cfg",
            "boot/grub/grubenv",
            "boot/vmlinuz",
            "etc/fstab",
            "etc/lvm/backup/vg0",
            "home",
        ]);
        let want = [
            ("boot/grub/grub.cfg", 4 << 20),
            ("boot/grub/grubenv", 1 << 20),
            ("etc/fstab", 1 << 20),
            ("etc/lvm/backup/vg0", 1 << 20),
        ];
        assert_eq!(small(&all), Ok(want.map(|(n, max)| (n.into(), max)).into()));
        assert_eq!(small(&Names::default()), Ok(Vec::new()));
    }

    #[test]
    fn so_many_files_and_volume_groups_are_read() {
        // autorewritten
        for (groups, others, fits) in [
            (64, 192, true),
            (64, 193, false),
            (0, 256, true),
            (0, 257, false),
            (65, 0, false),
        ] {
            let groups_named = (0..groups).map(|n| format!("etc/lvm/backup/{n}"));
            let others_named = (0..others).map(|n| format!("etc/default/grub.d/{n}.cfg"));
            // `boot/x` isn't read, so it doesn't count.
            let all = groups_named.chain(others_named).chain(["boot/x".into()]);
            let got = small(&names(all)).map(|files| files.len());
            let want = fits.then_some(256).ok_or(too_many_files());
            assert_eq!(got, want, "{groups} {others}");
        }
    }

    #[test]
    fn lvms_own_list_of_devices_is_no_volume_group() {
        let groups = (0..64).map(|n| format!("etc/lvm/backup/{n}"));
        let all = names(groups.chain(["etc/lvm/devices/system.devices".into()]));
        assert_eq!(small(&all).map(|files| files.len()), Ok(65));
    }

    #[test]
    fn leaves_are_names_on_an_esp_that_may_be_empty_directories() {
        // autorewritten
        let all = names([
            "boot/EFI/a",
            "boot/efi/EFI/a",
            // Nothing is below `a`: these only sort near it.
            "boot/efi/EFI/a-b",
            "boot/efi/EFI/a.d",
            "boot/efi/EFI/a0/x",
            "boot/efi/EFI/dir",
            "boot/efi/EFI/dir-b",
            "boot/efi/EFI/dir/x.efi",
            "boot/efi/EFI/v1.2/x",
            "boot/efi/x",
            "boot/grub",
            "efi/EFI/a",
            "etc/fstab",
        ]);
        let want = [
            "boot/EFI/a",
            "boot/efi/EFI/a",
            "boot/efi/EFI/a-b",
            "boot/efi/EFI/a0/x",
            "boot/efi/EFI/dir-b",
            "boot/efi/EFI/v1.2/x",
            "efi/EFI/a",
        ];
        assert_eq!(leaves(&all).collect::<Vec<_>>(), want);
    }

    #[test]
    fn a_directory_is_told_by_a_name_below_it() {
        // autorewritten
        let all = names(["a", "a-b", "a.b", "a/x/y", "a0", "b", "b-c/x", "c"]);
        for (name, is) in [
            ("a", true),
            // It has no name of its own.
            ("a/x", true),
            ("a/x/y", false),
            ("a0", false),
            ("b", false),
            ("b-c", true),
            ("b-", false),
            ("c", false),
            ("", false),
        ] {
            assert_eq!(has_children(&all, name), is, "{name}");
        }
    }

    #[test]
    fn the_loaders_that_can_be_read_have_their_sums() {
        // autorewritten
        let mut d = Disc::new();
        let on_esp = "boot/efi/EFI/a/shimx64.efi";
        let long = "efi/EFI/b/shimx64.efi";
        let set = [
            file(on_esp, "abc"),
            file("efi/EFI/BOOT/BOOTX64.EFI", ""),
            file(long, "a".repeat(1_000_000)),
            link("boot/EFI/a/grubx64.efi", "x"),
            // On no ESP, and no loader.
            file("boot/grub/grubx64.efi", "abc"),
            file("boot/efi/EFI/a/grub.cfg", "abc"),
        ];
        d.set(0, "", &set);
        let found = |all: &Names| loaders(&d.media, &Tools::default(), all);
        let mut all = names([
            on_esp,
            "efi/EFI/BOOT/BOOTX64.EFI",
            long,
            "boot/EFI/a/grubx64.efi",
            "boot/grub/grubx64.efi",
            "boot/efi/EFI/a/grub.cfg",
            // The set doesn't have it.
            "efi/EFI/a/grubx64.efi",
        ]);
        let shim = (on_esp, (3, ABC.to_owned()));
        let boot = ("efi/EFI/BOOT/BOOTX64.EFI", (0, NOTHING.to_owned()));
        let long = (long, (1_000_000, MILLION.to_owned()));
        assert_eq!(found(&all), by_name([shim, boot.clone(), long.clone()]));
        // One that is a big file can't be read either.
        all.kept.insert(on_esp.into(), None);
        assert_eq!(found(&all), by_name([boot, long]));
    }

    #[test]
    fn the_loaders_have_16_mib_together() {
        // autorewritten
        // Set 0 is cut off within its loader.  That one has no sum then, but the bytes that
        // were read of it count.  To sum a whole one of that size would take too long.
        let [first, second] = ["efi/EFI/a/grubx64.efi", "efi/EFI/b/grubx64.efi"];
        let long = file(first, vec![0; (16 << 20) + 1]);
        let mut d = Disc::new();
        d.set(0, "", &[]);
        d.set(1, "", &[file(second, "abc")]);
        let mut all = names([first, second]);
        all.kept.insert(second.into(), Some(1));
        for (lost, want) in [
            (1, by_name([])),
            (3, by_name([])),
            (4, by_name([(second, (3, ABC.to_owned()))])),
        ] {
            d.put("0.afio", &long[..long.len() - lost]);
            let found = loaders(&d.media, &Tools::default(), &all);
            assert_eq!(found, want, "{lost}");
        }
    }

    // The mount points.

    /// What a backup says of its mounts, from nothing at all.
    #[derive(Default)]
    struct Says {
        /// `/etc/fstab` out of a set, and out of the records.
        file: Option<Small>,
        record: Option<Small>,
        mountlist: Option<Small>,
        mounts: Found<Vec<u8>>,
        df: Found<Vec<u8>>,
    }

    fn here(text: &str) -> Found<Vec<u8>> {
        Found::Here(text.into())
    }

    /// Mount points by what SAYS has, in one line.
    fn points(says: Says) -> String {
        // autorewritten
        let mut b = Backup::default();
        let named = |name: &str, file: Option<Small>| file.map(|f| (name.to_owned(), f));
        b.files.extend(named("etc/fstab", says.file));
        b.records.extend(named("etc/fstab", says.record));
        b.records.extend(named("tmp/mountlist.txt", says.mountlist));
        b.log.mounts = says.mounts;
        b.log.df = says.df;
        let all: Vec<_> = mount_points(&b).into_iter().collect();
        all.join(",")
    }

    #[test]
    fn mount_points_by_fstab() {
        // autorewritten
        let good = "/dev/sda1 / ext4\n/dev/sda2 /a\\040b/ ext4\nbox:/x /srv nfs\n\
                    proc /proc proc\n/dev/sda3 none swap sw\n/dev/sda4 swap swap\n";
        let from_file = ",a b,proc,srv";
        let other = "/dev/sda1 /other ext4\n";
        for (file, record, want) in [
            (Some(bytes_of(good)), None, from_file),
            (None, Some(bytes_of(good)), from_file),
            // The system's own is asked first.
            (Some(bytes_of(good)), Some(bytes_of(other)), from_file),
            (Some(unreadable("x")), Some(bytes_of(other)), "other"),
            (Some(Small::Absent), Some(bytes_of(other)), "other"),
            // One that isn't understood isn't replaced.
            (Some(bytes_of("?\n")), Some(bytes_of(other)), ""),
            (None, Some(unreadable("x")), ""),
            (None, None, ""),
        ] {
            let what = format!("{file:?} {record:?}");
            let says = Says {
                file,
                record,
                ..Says::default()
            };
            assert_eq!(points(says), want, "{what}");
        }
    }

    #[test]
    fn mount_points_by_the_mountlist() {
        // autorewritten
        let rows = "/dev/sda1 / ext4 1024 id\n/dev/sda2 /a/b xfs 1024\n/dev/sda3 swap swap 1024\n\
                    /dev/sda4 lvm lvm lvm\n/dev/md0 raid raid raid\n";
        for (mountlist, want) in [
            (bytes_of(rows), ",a/b"),
            // Of a bad one nothing counts.
            (bytes_of(format!("{rows}?\n")), ""),
            (unreadable("x"), ""),
        ] {
            let says = Says {
                mountlist: Some(mountlist),
                ..Says::default()
            };
            assert_eq!(points(says), want);
        }
        // It is one of Mondo's records, not a file of the system.
        let b = Backup {
            files: by_name([("tmp/mountlist.txt", bytes_of(rows))]),
            ..Backup::default()
        };
        assert_eq!(mount_points(&b), BTreeSet::new());
    }

    const MOUNTS: &str = "/dev/sda1 on / type ext4 (rw)\n\
                          /dev/sdb1 on /by hand type vfat (rw)\n\
                          proc on /proc type proc (rw)\n\
                          tmpfs on /run type tmpfs (rw)\n\
                          /srv/a on /bound type none (rw,bind)\n\
                          /devices on /devices type odd (rw)\n\
                          box:/x on /share type odd (rw)\n\
                          remote on /ssh type fuse.sshfs (rw)\n\
                          a.snap on /snap/a type squashfs (ro)\n\
                          /dev/loop1 on /snap/b type squashfs (ro)\n";
    const BY_MOUNTS: &str = ",by hand,share,snap/a,snap/b,ssh";
    const DF_ROWS: &str = "Filesystem Type 1K-blocks Used Available Use% Mounted on\n\
                           /dev/sdc1 ext4 100 40 60 40% /by df\n\
                           tmpfs tmpfs 100 40 60 40% /run\n\
                           box:/x odd 100 40 60 40% /share\n\
                           remote fuse.sshfs 100 40 60 40% /ssh\n\
                           none squashfs 100 100 0 100% /snap/a\n";
    const BY_DF: &str = "by df,share,snap/a,ssh";

    #[test]
    fn mount_points_by_mount_or_else_by_df() {
        // autorewritten
        let bad = || {
            Found::Bad(Bad::Unreadable {
                what: "x".into(),
                why: "y".into(),
            })
        };
        for (mounts, df, want) in [
            (here(MOUNTS), Found::Absent, BY_MOUNTS),
            (Found::Absent, here(DF_ROWS), BY_DF),
            // Never both.
            (here(MOUNTS), here(DF_ROWS), BY_MOUNTS),
            (here(""), here(DF_ROWS), ""),
            // One that can't be read is like none.
            (bad(), here(DF_ROWS), BY_DF),
            (here("?"), here(DF_ROWS), BY_DF),
            (here("?"), here("?"), ""),
            (Found::Absent, bad(), ""),
            (Found::Absent, Found::Absent, ""),
        ] {
            let what = format!("{mounts:?} {df:?}");
            let says = Says {
                mounts,
                df,
                ..Says::default()
            };
            assert_eq!(points(says), want, "{what}");
        }
    }

    #[test]
    fn mount_points_by_all_of_them_together() {
        // autorewritten
        let all = |fstab: &str, mountlist: &str, mounts: &str| {
            points(Says {
                file: Some(bytes_of(fstab)),
                record: None,
                mountlist: Some(bytes_of(mountlist)),
                mounts: here(mounts),
                df: Found::Absent,
            })
        };
        let fstab = "/dev/sda1 /f ext4\n/dev/sda2 /each ext4\n";
        let mountlist = "/dev/sda1 /l ext4 1\n/dev/sda2 /each ext4 1\n";
        let mounts = "/dev/sda1 on /m type ext4 (rw)\n/dev/sda2 on /each type ext4 (rw)\n";
        assert_eq!(all(fstab, mountlist, mounts), "each,f,l,m");
        // A bad one takes nothing from the others.
        assert_eq!(all("?", mountlist, mounts), "each,l,m");
        assert_eq!(all(fstab, "?", mounts), "each,f,m");
        assert_eq!(all(fstab, mountlist, "?"), "each,f,l");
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
        // autoreviewed: original kept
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
        // autoreviewed: original kept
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
        // autoreviewed: original kept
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
