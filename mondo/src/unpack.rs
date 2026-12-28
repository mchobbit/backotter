//! `bko-mondo unpack`: the order of the whole restore.
//! docs/design/mondo-unpack.md, "The order".

use crate::check::{Listing, NO_MD5, Sockets, Told, known, no_checksum, no_data};
use crate::codec::Tools;
use crate::entry::{Entry, Kind, RelPath, Time, no_slash, show};
use crate::json::Value;
use crate::layout::btrfs;
use crate::media::{Media, SetFile};
use crate::meta::{self, Later, Names};
use crate::progress::Progress;
use crate::report::{Code, Item, Refusal, Report};
use crate::set::{self, DataEnd, DataError, DataSink, SetDamage, SetEnd, SetReader, Step};
use crate::slices::{self, BigEnd, BigFile, Slice0};
use crate::target::{Mount, Target};
use crate::write::{Holes, Stopped, put};
use std::collections::HashMap;

/// Each file system that LAYOUT's fstab mounts from its own disks is one of
/// MOUNTS, of its type.  Else `/boot`'s files, say, would go into the root
/// file system, and nothing would say so.  `load` mounts the `noauto` ones too,
/// but for those that it leaves out itself (`left_out`).  Of a btrfs the right
/// subvolume has to be there, for the same reason; and what was mounted by hand
/// counts like a line of fstab.
///
/// # Errors
///
/// `target`: the first that isn't.
pub fn is_mounted(layout: &Value, mounts: &[Mount]) -> Result<(), Refusal> {
    // autorewritten
    let storage = |list| layout.arr_at(&["storage", list]).iter();
    let fstab = storage("fstab")
        .filter(|l| !left_out(layout, l, mounts))
        .map(|l| (l, l.get_str("resolves_to"), l.get_str("file")));
    let by_hand = storage("backup_sources").map(|l| (l, l.get_str("device"), l.get_str("path")));
    for (line, device, place) in fstab.chain(by_hand) {
        let (Some(device), Some(place)) = (device, place) else {
            continue;
        };
        if !place.starts_with('/') {
            continue; // swap
        }
        is_there(layout, line, device, place, mounts)
            .map_err(|text| Refusal::new("target", text))?;
    }
    Ok(())
}

/// Whether L, a line of LAYOUT's fstab that MOUNTS lack, is one that `load` leaves out.
fn left_out(layout: &Value, l: &Value, mounts: &[Mount]) -> bool {
    let place = l.get_str("file").unwrap_or_default();
    seen_at(place, mounts).is_none() && btrfs::passed_over(layout, l)
}

/// What is seen at PLACE: of two that are mounted there, the later one.
fn seen_at<'a>(place: &str, mounts: &'a [Mount]) -> Option<&'a Mount> {
    let at = place.trim_matches('/').as_bytes();
    mounts.iter().rfind(|m| m.at.bytes() == at)
}

/// Whether PLACE shows what LINE of LAYOUT mounts there from DEVICE.  The error
/// says how it doesn't.
fn is_there(
    layout: &Value,
    line: &Value,
    device: &str,
    place: &str,
    mounts: &[Mount],
) -> Result<(), String> {
    // autorewritten
    let content = content_of(layout, device);
    let want = content.and_then(|c| c.get_str("type")).unwrap_or("?");
    let other = |why: &str| {
        Err(format!(
            "the layout has a file system of the type {} at {}, and in the target that {why}",
            show(want.as_bytes()),
            show(place.as_bytes())
        ))
    };
    let Some(seen) = seen_at(place, mounts) else {
        return other("isn't mounted");
    };
    if !is_same_type(&seen.fstype, want) {
        return other(&format!("is of the type {}", show(seen.fstype.as_bytes())));
    }
    let subvolume = content
        .filter(|_| want == btrfs::KIND)
        .and_then(|c| btrfs::wanted(layout, c, line));
    let shown = seen.root.strip_prefix(b"/").unwrap_or(&seen.root);
    match subvolume {
        Some(path) if path.as_bytes() != shown => Err(format!(
            "the layout has {} of a btrfs at {}, and in the target that shows {} of it",
            btrfs::the(&path),
            show(place.as_bytes()),
            show(&seen.root)
        )),
        _ => Ok(()),
    }
}

/// What LAYOUT has on the partition or volume NAME.
fn content_of<'a>(layout: &'a Value, name: &str) -> Option<&'a Value> {
    let storage = layout.get("storage")?;
    let disks = storage.arr_at(&["disks"]).iter();
    let partitions = disks.flat_map(|d| d.arr_at(&["partitions"]));
    let volumes = storage.arr_at(&["dm_devices"]);
    let mut devices = partitions.chain(volumes);
    let device = devices.find(|d| d.get_str("name") == Some(name))?;
    device.get("content")
}

/// ext2, ext3 and ext4 are one: one driver has the three, and may call itself by
/// another's name.
fn is_same_type(a: &str, b: &str) -> bool {
    let is_ext = |t| matches!(t, "ext2" | "ext3" | "ext4");
    a == b || (is_ext(a) && is_ext(b))
}

/// A run that began to write.
#[derive(Debug)]
pub struct Outcome {
    pub report: Report,
    /// Why it ended before its end.  The report then has what was done and
    /// what had failed until then.
    pub stopped: Option<Stopped>,
}

pub fn run(media: &Media, tools: &Tools, target: &mut Target, progress: &mut Progress) -> Outcome {
    // autorewritten
    let mut run = Run {
        target,
        progress,
        later: Later::default(),
        report: Report::default(),
        done: 0,
        bigs: Bigs::default(),
    };
    let told = known(media, &mut run.report);
    let stopped = run.all(media, tools, &told).err();
    // One that stopped within a set still has that set's number.
    run.report.set = None;
    no_checksum(media, &mut run.report);
    Outcome {
        report: run.report,
        stopped,
    }
}

struct Run<'a> {
    target: &'a mut Target,
    progress: &'a mut Progress,
    later: Later,
    report: Report,
    /// Bytes of the sets and slices that are behind.
    done: u64,
    bigs: Bigs,
}

/// The order of it all.
impl Run<'_> {
    fn all(&mut self, media: &Media, tools: &Tools, told: &Told) -> Result<(), Stopped> {
        // autorewritten
        self.sets(media, tools, told)?;
        self.big_files(media, tools)?;
        std::mem::take(&mut self.bigs).split(&mut self.report);

        // After all files, since a new one inherits its directory's default ACL.
        let mut names = Names::default();
        self.lists(media, &mut names)?;

        self.progress.at("directory times", self.done, true);
        let later = std::mem::take(&mut self.later);
        meta::finish(self.target, &later, &mut names, &mut self.report)?;

        self.progress.at("writing to disk", self.done, true);
        self.target
            .sync()
            .map_err(|failed| Stopped(format!("not all is on the disk: {}", failed.join("; "))))
    }

    fn sets(&mut self, media: &Media, tools: &Tools, told: &Told) -> Result<(), Stopped> {
        // autorewritten
        let last = media.sets.last().map_or(0, |s| s.number);
        for s in &media.sets {
            self.report.set = Some(s.number);
            let what = format!("set {} of 0 to {last}", s.number);
            self.progress.at(&what, self.done, true);
            self.set(media, tools, s, told.of(s.format), &what)?;
            self.done = self.done.saturating_add(s.size);
        }
        self.report.set = None;
        Ok(())
    }

    fn big_files(&mut self, media: &Media, tools: &Tools) -> Result<(), Stopped> {
        // autorewritten
        self.later.links_mut().next_set();
        for b in media.bigs.iter().filter(|b| !b.info.is_image()) {
            let what = format!("big file {}", show(&b.info.name));
            self.progress.at(&what, self.done, true);
            self.big(b, &what, &mut |out| slices::copy(media, b, tools, out))?;
            let sizes = b.parts.iter().map(|p| p.size);
            self.done = sizes.fold(self.done, u64::saturating_add);
        }
        Ok(())
    }

    /// Mondo's attribute lists: each set's, then the big files'.
    fn lists(&mut self, media: &Media, names: &mut Names) -> Result<(), Stopped> {
        // autorewritten
        self.progress.at("attributes", self.done, true);
        for s in &media.sets {
            self.report.set = Some(s.number);
            self.progress.at("attributes", self.done, false);
            meta::lists(
                self.target,
                media,
                s.xattrs.as_ref(),
                s.acls.as_ref(),
                &self.later,
                names,
                &mut self.report,
            )?;
        }
        self.report.set = None;
        meta::lists(
            self.target,
            media,
            media.big_xattrs.as_ref(),
            media.big_acls.as_ref(),
            &self.later,
            names,
            &mut self.report,
        )
    }
}

/// One set.
impl Run<'_> {
    fn set(
        &mut self,
        media: &Media,
        tools: &Tools,
        s: &SetFile,
        star: Option<&Sockets>,
        what: &str,
    ) -> Result<(), Stopped> {
        // autorewritten
        // A set without a list is among the media's notes.
        let names = media.names(s).unwrap_or_else(|e| {
            let text = format!("its file list can't be read: {e}");
            self.report
                .incomplete(Item::general(Code::ListDamaged, text));
            None
        });
        let mut listed = Listing::new(names.unwrap_or_default());
        let end = match media.reader(s, tools) {
            Ok(mut reader) => self.members(&mut *reader, Holes::of(s.format), &mut listed, what)?,
            Err(damage) => Err(damage),
        };
        self.set_end(end, &listed, star);
        Ok(())
    }

    /// Every member of a set.  The inner result is how the set itself ended.
    fn members(
        &mut self,
        reader: &mut dyn SetReader,
        holes: Holes,
        listed: &mut Listing,
        what: &str,
    ) -> Result<Result<SetEnd, SetDamage>, Stopped> {
        // autorewritten
        self.later.links_mut().next_set();
        loop {
            match reader.step() {
                Err(damage) => return Ok(Err(damage)),
                Ok(Step::End(end)) => return Ok(Ok(end)),
                Ok(Step::Skipped { name, code, text }) => {
                    listed.see(&name);
                    self.report
                        .incomplete(Item::about(code, no_slash(&name), text));
                }
                Ok(Step::Entry(e)) => {
                    listed.see(e.path.bytes());
                    put(
                        self.target,
                        &e,
                        holes,
                        &mut |out| reader.data(out),
                        &mut self.later,
                        &mut self.report,
                    )?;
                    let at = self.done.saturating_add(reader.offset());
                    self.progress.at(what, at, false);
                }
            }
        }
    }

    /// How the set ended, and what LISTED has that didn't come.
    fn set_end(
        &mut self,
        end: Result<SetEnd, SetDamage>,
        listed: &Listing,
        star: Option<&Sockets>,
    ) {
        // autorewritten
        let damaged = end.is_err();
        match end {
            Ok(SetEnd { split_links, notes }) => {
                self.report.counts.sets += 1;
                for link in split_links {
                    split_link(&link.names, link.nlink.into(), &mut self.report);
                }
                for text in notes {
                    self.report.note(Item::general(Code::Records, text));
                }
            }
            Err(SetDamage { offset, text }) => {
                let text = format!("at byte {offset}: {text}; what follows is lost");
                self.report
                    .incomplete(Item::general(Code::SetDamaged, text));
            }
        }
        for (is_loss, item) in listed.unseen(damaged, star) {
            // A piece of a name is no path that a list could have.
            let is_path = item.code != Code::NewlineName;
            let path = item.path.as_deref().filter(|_| is_path);
            if let Some(Ok(path)) = path.map(RelPath::clean) {
                self.later.missing(path);
            }
            if is_loss {
                self.report.incomplete(item);
            } else {
                self.report.note(item);
            }
        }
    }
}

/// One big file.
impl Run<'_> {
    /// Makes B, its data from COPY, and compares them with what slice 0 says.
    fn big(
        &mut self,
        b: &BigFile,
        what: &str,
        copy: &mut dyn FnMut(&mut dyn DataSink) -> Result<BigEnd, DataError>,
    ) -> Result<(), Stopped> {
        // autorewritten
        let Some(e) = self.big_entry(&b.info) else {
            return Ok(());
        };
        // `None` if it could be linked to, or copied from, an earlier name:
        // then nobody asks for its own data.
        let mut copied = None;
        let mut fill = |out: &mut dyn DataSink| {
            let end = copy(&mut Watched {
                out,
                progress: self.progress,
                what,
                done: self.done,
            });
            copied = Some(end.clone());
            Ok(DataEnd {
                bytes: end?.bytes,
                ..DataEnd::default()
            })
        };
        let files = self.report.counts.files;
        let made = put(
            self.target,
            &e,
            Holes::of_big(b),
            &mut fill,
            &mut self.later,
            &mut self.report,
        )?;
        let is_file = e.has_data;
        if !made || !is_file {
            return Ok(());
        }
        // `put` counted it among the sets' files.
        let counts = &mut self.report.counts;
        counts.big_files += counts.files - files;
        counts.files = files;
        self.bigs.add(&b.info, &e.path);
        match copied {
            None => {}
            // On the report as damaged.
            Some(Err(_)) => self.later.links_mut().forget(&e.path),
            Some(Ok(end)) => self.compare(&b.info, &e.path, &end),
        }
        Ok(())
    }

    /// The big file that INFO describes.  `None`: it can't be made, and that
    /// is on the report.
    fn big_entry(&mut self, info: &Slice0) -> Option<Entry> {
        // autorewritten
        let path = match RelPath::clean(&info.name) {
            Ok(path) => path,
            Err(why) => {
                self.report
                    .incomplete(Item::about(Code::BadName, no_slash(&info.name), why));
                return None;
            }
        };
        let is_file = match info.mode & 0o170_000 {
            0o100_000 => true,
            0o040_000 => false,
            _ => {
                self.report.incomplete(no_data(info));
                return None;
            }
        };
        let file = self.bigs.file(info).filter(|_| is_file);
        let kind = match self.later.links().name(file, 0) {
            Some(first) => Kind::HardLink { to: first.clone() },
            None if is_file => Kind::File,
            None => Kind::Dir,
        };
        Some(Entry {
            path,
            kind,
            file,
            has_data: is_file,
            uid: info.uid,
            gid: info.gid,
            mode: info.mode & 0o7777,
            mtime: info.mtime,
            atime: Some(info.atime),
            xattrs: Vec::new(),
            acl_access: Vec::new(),
            acl_default: Vec::new(),
            size: None, // `compare` does it, under a code of its own
        })
    }

    /// Compares the data that came to PATH, which END sums up, with what INFO
    /// says of them.
    fn compare(&mut self, info: &Slice0, path: &RelPath, end: &BigEnd) {
        // autorewritten
        if info.md5.is_none() {
            self.report
                .note(Item::about(Code::Records, path.bytes(), NO_MD5));
        }
        if let Some(text) = info.differs(end) {
            // The next name's own slices may be better.
            self.later.links_mut().forget(path);
            self.report
                .incomplete(Item::about(Code::Mismatch, path.bytes(), text));
        }
    }
}

/// A big file takes long enough to want progress lines of its own.
struct Watched<'a> {
    out: &'a mut dyn DataSink,
    progress: &'a mut Progress,
    what: &'a str,
    done: u64,
}

impl DataSink for Watched<'_> {
    fn data(&mut self, buf: &[u8]) -> Result<(), set::SinkError> {
        self.progress.at(self.what, self.done, false);
        self.out.data(buf)
    }

    fn hole(&mut self, len: u64) -> Result<(), set::SinkError> {
        self.out.hole(len)
    }
}

/// One item a name, since each is a path that isn't as on the source.
fn split_link(names: &[RelPath], nlink: u64, report: &mut Report) {
    let text = format!(
        "a hard link: {} of its {nlink} names are together in the backup, the others are \
         separate files or weren't backed up",
        names.len()
    );
    for name in names {
        report.note(Item::about(Code::SplitLink, name.bytes(), text.as_str()));
    }
}

/// All that has to be the same for two big files to have been one: slice 0
/// is the source's own `lstat`.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct Same {
    dev: u64,
    ino: u64,
    size: u64,
    uid: u32,
    gid: u32,
    mode: u32,
    mtime: Time,
    ctime: Time,
    md5: [u8; 16],
}

impl Same {
    /// `None`: it has no other name, or nothing shows that another is the same file.
    pub(crate) fn of(i: &Slice0) -> Option<Self> {
        // autorewritten
        if i.nlink < 2 {
            return None;
        }
        Some(Self {
            dev: i.dev,
            ino: i.ino,
            size: i.size,
            uid: i.uid,
            gid: i.gid,
            mode: i.mode,
            mtime: i.mtime,
            ctime: i.ctime,
            md5: i.md5?,
        })
    }
}

/// The big files with more names than one.
#[derive(Debug, Default)]
struct Bigs {
    /// `Entry::file` for each.
    files: HashMap<Same, u64>,
    /// By device and inode: the link count, the names.
    names: HashMap<(u64, u64), (u64, Vec<RelPath>)>,
}

impl Bigs {
    /// `Entry::file` for the file of I: its other names get the same.
    fn file(&mut self, i: &Slice0) -> Option<u64> {
        let next = self.files.len() as u64;
        Some(*self.files.entry(Same::of(i)?).or_insert(next))
    }

    /// The file of I was made at PATH.
    fn add(&mut self, i: &Slice0, path: &RelPath) {
        if i.nlink < 2 {
            return;
        }
        let entry = self.names.entry((i.dev, i.ino));
        let (_, names) = entry.or_insert((i.nlink, Vec::new()));
        if !names.contains(path) {
            names.push(path.clone());
        }
    }

    /// Notes the files that have fewer names here than on the source.
    fn split(self, report: &mut Report) {
        let all = self.names.into_values();
        let mut split: Vec<_> = all
            .filter(|(nlink, names)| (names.len() as u64) < *nlink)
            .collect();
        split.sort_by(|(_, a), (_, b)| a.cmp(b));
        for (nlink, names) in split {
            split_link(&names, nlink, report);
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::codec::Codec;
    use crate::gzip::tests::pack;
    use crate::json;
    use crate::md5::Md5;
    use crate::media::{Format, Medium, Place};
    use crate::render::tests::no_media;
    use crate::report::List;
    use crate::set::SplitLink;
    use crate::slices::{Abi, Part};
    use crate::target::testing::{Tmp, as_root, mount_tmpfs, rel, target};
    use crate::{acl, afio, check, star, sys};
    use std::collections::VecDeque;
    use std::os::unix::fs::MetadataExt as _;
    use std::path::Path;
    use std::sync::Arc;
    use std::{fs, io};

    // ---- What is mounted ----

    fn mount(at: &str, root: &str, fstype: &str) -> Mount {
        // autorewritten
        Mount {
            at: rel(at),
            dev: Vec::new(),
            root: root.into(),
            fstype: fstype.into(),
            dir: fs::File::open("/").unwrap(),
            fat: false,
            noted: false,
        }
    }

    #[test]
    fn a_layouts_file_systems_must_be_mounted() {
        // autorewritten
        use crate::layout::testing::{made, rlvm, ubuefi};
        let v = made(&ubuefi(), &[]);
        let why = |mounts: &[Mount]| is_mounted(&v, mounts).unwrap_err().text;
        let mut mounts = vec![mount(".", "/", "ext4"), mount("boot/efi", "/", "vfat")];
        is_mounted(&v, &mounts).unwrap();
        // One more is no concern of the layout's.
        mounts.push(mount("srv", "/", "xfs"));
        is_mounted(&v, &mounts).unwrap();
        assert!(
            why(&mounts[..1]).ends_with("vfat at /boot/efi, and in the target that isn't mounted")
        );
        // Mounted over.
        mounts.push(mount("boot/efi", "/", "tmpfs"));
        assert!(why(&mounts).ends_with("is of the type tmpfs"));
        mounts[0].fstype = "xfs".into();
        assert!(why(&mounts).contains("ext4 at /,"));
        mounts[0].fstype = "ext3".into();
        is_mounted(&v, &mounts[..3]).unwrap();
        // On volumes too.
        let v = made(&rlvm(), &[]);
        let two = |root| [mount(".", "/", root), mount("boot", "/", "xfs")];
        assert!(is_mounted(&v, &two("ext4")).is_err());
        is_mounted(&v, &two("xfs")).unwrap();
    }

    /// Of a btrfs the subvolume must be the layout's: else its files go into another one,
    /// and nothing says so.
    #[test]
    fn a_btrfs_must_show_the_subvolumes_of_the_layout() {
        // autorewritten
        use crate::layout::testing::{below, here, made, on_btrfs, ubuefi};
        let mut f = on_btrfs(&[
            ("/", "defaults", "subvolid=256,subvol=/@rootfs"),
            ("/home", "subvolid=257", "subvolid=257,subvol=/@home"),
            ("/srv/x", "", "subvolid=258,subvol=/@x"),
            ("/old", "noauto,subvol=@old", ""),
            ("/boot/old", "noauto,subvol=@old", ""),
        ]);
        // The backup's files from `/old` are the directory's own.
        let with_files = made(&f, &[]);
        let mut part = f.clone();
        here(&mut part.mounts).retain(|m| m.target != "/");
        let root = here(&mut part.fstab).iter_mut().find(|l| l.file == "/");
        root.unwrap().options = "subvol=@rootfs".into();
        let part = made(&part, &[]);
        below(&mut f, "old", 0);
        let v = made(&f, &[]);
        let all = || {
            vec![
                mount("boot", "/", "ext4"),
                mount(".", "/@rootfs", "btrfs"),
                mount("home", "/@home", "btrfs"),
                mount("srv/x", "/@x", "btrfs"),
                mount("boot/old", "/@old", "btrfs"),
            ]
        };
        // `/old` isn't there: `load` leaves out what wasn't mounted, but for /boot.
        is_mounted(&v, &all()).unwrap();
        is_mounted(&with_files, &all()).unwrap();
        // Where the log's list isn't whole it can have been there: it is mounted for them.
        let e = is_mounted(&part, &all()).unwrap_err();
        assert!(e.text.contains("btrfs at /old, and"), "{}", e.text);
        let why = |change: &dyn Fn(&mut Vec<Mount>)| {
            let mut mounts = all();
            change(&mut mounts);
            let e = is_mounted(&v, &mounts).unwrap_err();
            assert_eq!(e.code, "target");
            e.text
        };
        for (i, at, want) in [
            (1, "/", "the subvolume @rootfs"),
            (2, "/home", "the subvolume @home"),
            (3, "/srv/x", "the subvolume @x"),
        ] {
            for other in ["/", "/@other"] {
                let text = why(&|m| m[i].root = other.into());
                let want = format!(
                    "the layout has {want} of a btrfs at {at}, and in the target that shows \
                     {other} of it"
                );
                assert_eq!(text, want);
            }
        }
        for i in [2, 3, 4] {
            let text = why(&|m| drop(m.remove(i)));
            assert!(
                text.ends_with("and in the target that isn't mounted"),
                "{text}"
            );
        }
        // It is there, but not as it should be.
        let text = why(&|m| m.push(mount("old", "/@home", "btrfs")));
        assert!(text.contains("@old of a btrfs at /old"), "{text}");

        // Without one by hand `load` mounts every line, and so it was before.
        let f = on_btrfs(&[
            ("/", "subvol=@", "subvolid=256,subvol=/@"),
            ("/old", "noauto,subvol=@old", ""),
        ]);
        let v = made(&f, &[]);
        let two = [mount("boot", "/", "ext4"), mount(".", "/@", "btrfs")];
        assert!(is_mounted(&v, &two).unwrap_err().text.contains("at /old"));
        // What is mounted of another file system is no concern of this.
        let v = made(&ubuefi(), &[]);
        let bound = [mount(".", "/x", "ext4"), mount("boot/efi", "/y", "vfat")];
        is_mounted(&v, &bound).unwrap();
    }

    /// `is_mounted`'s text for a layout with these lines, or nothing.
    fn wrong(fstab: &str, by_hand: &str, mounts: &[Mount]) -> String {
        // autorewritten
        let layout = format!(
            r#"{{"storage": {{
                "disks": [{{"partitions": [
                    {{"name": "ext", "content": {{"type": "ext4"}}}},
                    {{"name": "btr", "content": {{"type": "btrfs", "uuid": "u"}}}},
                    {{"name": "empty"}}
                ]}}],
                "dm_devices": [
                    {{"name": "ext", "content": {{"type": "xfs"}}}},
                    {{"name": "dm", "content": {{"type": "vfat"}}}}
                ],
                "fstab": [{fstab}],
                "backup_sources": [{by_hand}]
            }}}}"#
        );
        let layout = json::parse(&layout).unwrap();
        is_mounted(&layout, mounts).map_or_else(|e| e.text, |()| String::new())
    }

    #[test]
    fn the_first_line_whose_file_system_is_not_there_is_the_answer() {
        // autorewritten
        let missing = |fstype: &str, at: &str| {
            format!(
                "the layout has a file system of the type {fstype} at {at}, and in the target \
                 that isn't mounted"
            )
        };
        // The place as it was written, and the first device of the name.
        let ext = r#"{"resolves_to": "ext", "file": "/a/"}"#;
        assert_eq!(wrong(ext, "", &[]), missing("ext4", "/a/"));
        assert_eq!(wrong(ext, "", &[mount("a", "/", "ext2")]), "");
        let dm = r#"{"device": "dm", "path": "/b"}"#;
        assert_eq!(wrong(ext, dm, &[]), missing("ext4", "/a/"));
        assert_eq!(
            wrong(ext, dm, &[mount("a", "/", "ext4")]),
            missing("vfat", "/b")
        );
        // No such device, and one with nothing on it.
        let gone = r#"{"resolves_to": "gone", "file": "/a"}"#;
        assert_eq!(wrong(gone, "", &[]), missing("?", "/a"));
        let empty = r#"{"resolves_to": "empty", "file": "/a"}"#;
        assert_eq!(
            wrong(empty, "", &[mount("a", "/", "ext4")]),
            "the layout has a file system of the type ? at /a, and in the target that is of the \
             type ext4"
        );
        // Not from the layout's disks, or at no place: swap, and half a line.
        let others = r#"{"file": "/proc"}, {"resolves_to": "ext"},
            {"resolves_to": "ext", "file": "none"}"#;
        assert_eq!(wrong(others, "", &[]), "");
        assert_eq!(
            wrong(&format!("{others}, {gone}"), "", &[]),
            missing("?", "/a")
        );
    }

    #[test]
    fn a_subvolume_counts_only_where_the_type_is_right_and_the_layout_knows_it() {
        // autorewritten
        let line = |subvolume: &str| {
            format!(r#"{{"resolves_to": "btr", "file": "/a", "subvol": "{subvolume}"}}"#)
        };
        let shows = |want: &str, root: &str| {
            format!(
                "the layout has {want} of a btrfs at /a, and in the target that shows {root} of it"
            )
        };
        let x = mount("a", "/@x", "btrfs");
        let y = mount("a", "/@y", "btrfs");
        let top = mount("a", "/", "btrfs");
        let at_x = line("/@x");
        assert!(wrong(&at_x, "", &[mount("a", "/@y", "xfs")]).ends_with("is of the type xfs"));
        // The later one hides the other.
        let mut both = [y, x];
        assert_eq!(wrong(&at_x, "", &both), "");
        both.reverse();
        assert_eq!(wrong(&at_x, "", &both), shows("the subvolume @x", "/@y"));
        assert_eq!(wrong(&line("/"), "", &both), shows("the top level", "/@y"));
        assert_eq!(wrong(&line("/"), "", &[top]), "");
        let unknown = r#"{"resolves_to": "btr", "file": "/a"}"#;
        assert_eq!(wrong(unknown, "", &both), "");
    }

    // ---- Parts of a run ----

    /// The directory for the copy of TEST that runs as root (`as_root`).
    fn inside(test: &str) -> Option<Tmp> {
        as_root(&format!("unpack::tests::{test}"))
    }

    fn started<'a>(target: &'a mut Target, progress: &'a mut Progress) -> Run<'a> {
        Run {
            target,
            progress,
            later: Later::default(),
            report: Report::default(),
            done: 0,
            bigs: Bigs::default(),
        }
    }

    fn path_of(i: &Item) -> String {
        show(i.path.as_deref().unwrap_or(b"-"))
    }

    /// The code and path of each item.
    fn items(l: &List) -> Vec<(Code, String)> {
        l.items().iter().map(|i| (i.code, path_of(i))).collect()
    }

    fn own(items: &[(Code, &str)]) -> Vec<(Code, String)> {
        items.iter().map(|(c, p)| (*c, (*p).to_string())).collect()
    }

    /// Plays entries back; every file's data are its own path.
    struct Played {
        steps: VecDeque<Result<Step, SetDamage>>,
        at: Vec<u8>,
    }

    impl Played {
        fn new(steps: impl Into<VecDeque<Result<Step, SetDamage>>>) -> Self {
            Self {
                steps: steps.into(),
                at: Vec::new(),
            }
        }
    }

    impl SetReader for Played {
        fn step(&mut self) -> Result<Step, SetDamage> {
            let s = self.steps.pop_front().unwrap();
            if let Ok(Step::Entry(e)) = &s {
                self.at = e.path.bytes().to_vec();
            }
            s
        }
        fn data(&mut self, out: &mut dyn DataSink) -> Result<DataEnd, DataError> {
            out.data(&self.at)?;
            Ok(DataEnd::default())
        }
        fn offset(&self) -> u64 {
            0
        }
    }

    fn file(path: &str) -> Step {
        // autorewritten
        Step::Entry(Box::new(Entry {
            path: rel(path),
            kind: Kind::File,
            file: None,
            has_data: false,
            uid: 0,
            gid: 0,
            mode: 0o644,
            mtime: Time::default(),
            atime: None,
            xattrs: Vec::new(),
            acl_access: Vec::new(),
            acl_default: Vec::new(),
            size: None,
        }))
    }

    #[test]
    fn what_a_set_lacks_is_listed_and_damage_says_what_it_took() {
        // autorewritten
        let Some(tmp) = inside("what_a_set_lacks_is_listed_and_damage_says_what_it_took") else {
            return;
        };
        let mut target = target(&tmp);
        let mut progress = Progress::new("test", 0);
        let mut run = started(&mut target, &mut progress);
        let names = |l: &[&str]| Listing::new(l.iter().map(|n| n.as_bytes().to_vec()).collect());
        let end = SetEnd {
            split_links: vec![SplitLink {
                names: vec![rel("b"), rel("b2")],
                nlink: 3,
            }],
            notes: vec!["odd".into()],
        };
        let skipped = Step::Skipped {
            name: b"/../x".to_vec(),
            code: Code::BadName,
            text: "no".into(),
        };
        let mut reader = Played::new([Ok(file("b")), Ok(skipped), Ok(Step::End(end))]);
        let mut listed = names(&["/b", "/../x", "/gone", "/dev/gone", "half"]);
        let how = Holes::Unknown;
        let end = run.members(&mut reader, how, &mut listed, "x").unwrap();
        run.set_end(end, &listed, None);
        let want = own(&[
            (Code::BadName, "../x"),
            (Code::NotInSet, "gone"),
            (Code::NewlineName, "half"),
        ]);
        assert_eq!(items(run.report.incomplete_list()), want);
        let notes = own(&[
            (Code::SplitLink, "b"),
            (Code::SplitLink, "b2"),
            (Code::Records, "-"),
            (Code::DeviceGone, "dev/gone"),
        ]);
        assert_eq!(items(run.report.note_list()), notes);
        assert_eq!(
            run.report.note_list().items()[1].text,
            "a hard link: 2 of its 3 names are together in the backup, the others are separate \
             files or weren't backed up"
        );
        assert_eq!(run.report.counts.sets, 1);

        // A damaged one: what came before it is there, the next set follows.
        run.report = Report::default();
        let damage = SetDamage {
            offset: 7,
            text: "bad".into(),
        };
        let mut reader = Played::new([Ok(file("c")), Err(damage)]);
        let mut listed = names(&["/c", "/d"]);
        let end = run.members(&mut reader, how, &mut listed, "x").unwrap();
        run.set_end(end, &listed, None);
        let lost = run.report.incomplete_list();
        let want = own(&[(Code::SetDamaged, "-"), (Code::AfterDamage, "d")]);
        assert_eq!(items(lost), want);
        assert_eq!(lost.items()[0].text, "at byte 7: bad; what follows is lost");
        assert_eq!(run.report.counts.sets, 0);
        assert_eq!(fs::read(target.path.join("c")).unwrap(), b"c");
    }

    // ---- Big files ----

    pub(crate) fn big_file(name: &str, ino: u64, size: u64) -> BigFile {
        // autorewritten
        BigFile {
            number: 0,
            info: Slice0 {
                abi: Abi::X86_64,
                name: name.as_bytes().to_vec(),
                md5: Some([1; 16]),
                dev: 1,
                ino,
                nlink: 3,
                mode: 0o100_600,
                uid: 7,
                gid: 8,
                size,
                block_size: 4096,
                blocks: 0,
                atime: Time { sec: 5, nsec: 6 },
                mtime: Time { sec: 7, nsec: 8 },
                ctime: Time::default(),
                ntfs: false,
            },
            parts: Vec::new(),
            cut: None,
            had_holes: true,
        }
    }

    #[test]
    fn big_files_were_one_only_if_all_that_lstat_said_is_the_same() {
        // autorewritten
        let one = big_file("/a", 5, 4).info;
        let same = Same::of(&one);
        assert!(same.is_some());
        // These may differ from name to name.
        let mut later = one.clone();
        later.name = b"/b".to_vec();
        later.atime.sec += 1;
        later.nlink = 2;
        assert_eq!(Same::of(&later), same);

        let changes: [fn(&mut Slice0); 11] = [
            |i| i.dev += 1,
            |i| i.ino += 1,
            |i| i.size += 1,
            |i| i.uid += 1,
            |i| i.gid += 1,
            |i| i.mode += 1,
            |i| i.mtime.sec += 1,
            |i| i.mtime.nsec += 1,
            |i| i.ctime.sec += 1,
            |i| i.ctime.nsec += 1,
            |i| i.md5 = Some([2; 16]),
        ];
        for (n, change) in changes.iter().enumerate() {
            let mut other = one.clone();
            change(&mut other);
            let other = Same::of(&other);
            assert!(other.is_some() && other != same, "change {n}");
        }
        let nobody_can_tell: [fn(&mut Slice0); 2] = [|i| i.nlink = 1, |i| i.md5 = None];
        for change in nobody_can_tell {
            let mut alone = one.clone();
            change(&mut alone);
            assert_eq!(Same::of(&alone), None);
        }
    }

    /// The path of each note that `split` makes, and how many names it says are there.
    fn split(bigs: Bigs) -> Vec<(String, String)> {
        // autorewritten
        let mut report = Report::default();
        bigs.split(&mut report);
        let notes = report.note_list().items().iter();
        let note = |i: &Item| {
            assert_eq!(i.code, Code::SplitLink);
            let n = i.text.strip_prefix("a hard link: ").unwrap();
            let n = n.split_once(" names are together").unwrap().0;
            (path_of(i), n.to_owned())
        };
        notes.map(note).collect()
    }

    fn pairs(all: &[(&str, &str)]) -> Vec<(String, String)> {
        let pair = |&(a, b): &(&str, &str)| (a.to_owned(), b.to_owned());
        all.iter().map(pair).collect()
    }

    /// A snapshot of btrfs has each big file once more: all is the same but the device.
    #[test]
    fn a_big_file_and_the_one_in_a_snapshot_are_two() {
        // autorewritten
        let all = [(45, "/a"), (45, "/b"), (49, "/snap/a"), (49, "/snap/b")];
        let mut bigs = Bigs::default();
        let files = all.map(|(dev, name)| {
            let mut info = big_file(name, 5, 4).info;
            info.dev = dev;
            bigs.add(&info, &rel(name));
            bigs.file(&info).unwrap()
        });
        assert_eq!(files, [0, 0, 1, 1]);
        let want = ["a", "b", "snap/a", "snap/b"].map(|name| (name, "2 of its 3"));
        assert_eq!(split(bigs), pairs(&want));
    }

    #[test]
    fn big_files_with_names_that_did_not_come_are_noted_by_name() {
        // autorewritten
        let mut bigs = Bigs::default();
        let mut add = |name: &str, ino, nlink| {
            let mut info = big_file(name, ino, 4).info;
            (info.nlink, info.md5) = (nlink, None); // which name it is, the inode says
            bigs.add(&info, &rel(name));
        };
        add("/z", 5, 3);
        add("/m", 6, 2);
        add("/c", 5, 9); // it had 3 when the first one came
        add("/z", 5, 3);
        // All there, and one that had no other until a second one took its inode.
        add("/x", 7, 2);
        add("/y", 7, 2);
        add("/alone", 8, 1);
        add("/after", 8, 2);
        let want = [
            ("after", "1 of its 2"),
            ("m", "1 of its 2"),
            ("z", "2 of its 3"),
            ("c", "2 of its 3"),
        ];
        assert_eq!(split(bigs), pairs(&want));
    }

    #[test]
    fn big_files_that_were_one_are_one_again_if_the_first_is_whole() {
        // autorewritten
        let Some(tmp) = inside("big_files_that_were_one_are_one_again_if_the_first_is_whole")
        else {
            return;
        };
        let mut target = target(&tmp);
        let top = target.path.clone();
        let mut progress = Progress::new("test", 0);
        let mut run = started(&mut target, &mut progress);
        let mut copies = 0;
        let mut one = |b: &BigFile, md5: [u8; 16]| {
            run.big(b, "x", &mut |out| {
                copies += 1;
                out.data(b"1234")?;
                Ok(BigEnd { bytes: 4, md5 })
            })
            .unwrap();
        };
        one(&big_file("/a", 5, 4), [1; 16]);
        one(&big_file("/b", 5, 4), [1; 16]);
        // The first of these isn't as it was: the second has its own data.
        one(&big_file("/c", 6, 4), [2; 16]);
        one(&big_file("/d", 6, 4), [1; 16]);
        one(&big_file("/e", 7, 9), [1; 16]);
        one(&big_file("/../e", 8, 4), [1; 16]);
        let mut dir = big_file("/dir", 9, 4);
        dir.info.mode = 0o040_750;
        one(&dir, [1; 16]);
        assert_eq!(copies, 4);
        std::mem::take(&mut run.bigs).split(&mut run.report);
        let want = own(&[
            (Code::Mismatch, "c"),
            (Code::Mismatch, "e"),
            (Code::BadName, "../e"),
        ]);
        assert_eq!(items(run.report.incomplete_list()), want);
        let mut notes = items(run.report.note_list());
        notes.retain(|(c, _)| *c == Code::SplitLink);
        let want = ["a", "b", "c", "d", "e"].map(|p| (Code::SplitLink, p));
        assert_eq!(notes, own(&want));
        let c = run.report.counts;
        assert_eq!((c.big_files, c.files), (4, 0));
        assert_eq!((c.hard_links, c.dirs), (1, 1));
        let meta = |n: &str| fs::metadata(top.join(n)).unwrap();
        assert_eq!(meta("a").ino(), meta("b").ino());
        assert_ne!(meta("c").ino(), meta("d").ino());
        let m = meta("a");
        assert_eq!((m.uid(), m.gid(), m.mode()), (7, 8, 0o100_600));
        assert_eq!((m.mtime(), m.mtime_nsec(), m.atime_nsec()), (7, 8, 6));
        assert_eq!(meta("dir").mode() & 0o7777, 0o750);
    }

    /// Without an MD5 no two names are known to be one file, and only a length can be wrong.
    #[test]
    fn a_big_file_without_an_md5_has_a_note_and_its_own_data() {
        // autorewritten
        let Some(tmp) = inside("a_big_file_without_an_md5_has_a_note_and_its_own_data") else {
            return;
        };
        let mut target = target(&tmp);
        let top = target.path.clone();
        let mut progress = Progress::new("test", 0);
        let mut run = started(&mut target, &mut progress);
        for (name, size) in [("/a", 4), ("/b", 9)] {
            let mut b = big_file(name, 5, size);
            (b.info.md5, b.info.mode) = (None, 0o104_755);
            let (bytes, md5) = (4, [3; 16]);
            let mut copy = |out: &mut dyn DataSink| {
                out.data(&name.as_bytes().repeat(2))?;
                Ok(BigEnd { bytes, md5 })
            };
            run.big(&b, "x", &mut copy).unwrap();
        }
        let notes = run.report.note_list().items().iter();
        let notes: Vec<_> = notes.filter(|i| i.text == NO_MD5).collect();
        let paths: Vec<_> = notes.iter().map(|i| (i.code, path_of(i))).collect();
        assert_eq!(paths, own(&[(Code::Records, "a"), (Code::Records, "b")]));
        let lost = run.report.incomplete_list();
        assert_eq!(items(lost), own(&[(Code::Mismatch, "b")]));
        let text = "it has 4 bytes, and had 9 when Mondo began with it";
        assert_eq!(lost.items()[0].text, text);
        assert_eq!(fs::read(top.join("b")).unwrap(), b"/b/b");
        assert_eq!(fs::metadata(top.join("a")).unwrap().mode(), 0o104_755);
    }

    #[test]
    fn what_cannot_be_a_big_file_is_never_read() {
        // autorewritten
        let Some(tmp) = inside("what_cannot_be_a_big_file_is_never_read") else {
            return;
        };
        let mut target = target(&tmp);
        let mut progress = Progress::new("test", 0);
        let mut run = started(&mut target, &mut progress);
        for (name, mode) in [
            ("/../a", 0o010_600), // both are wrong, and the name comes first
            ("/fifo", 0o010_600),
            ("/link", 0o120_777),
            ("/dir", 0o040_700),
        ] {
            let mut b = big_file(name, 5, 4);
            b.info.mode = mode;
            let mut copy = |_: &mut dyn DataSink| panic!("{name} was read");
            run.big(&b, "x", &mut copy).unwrap();
        }
        let want = own(&[
            (Code::BadName, "../a"),
            (Code::Unsupported, "fifo"),
            (Code::Unsupported, "link"),
        ]);
        assert_eq!(items(run.report.incomplete_list()), want);
        assert_eq!(split(std::mem::take(&mut run.bigs)), []);
        let c = run.report.counts;
        assert_eq!((c.big_files, c.files, c.dirs), (0, 0, 1));
    }

    #[test]
    fn a_long_big_file_has_progress_lines_and_holes_have_none() {
        // autorewritten
        let Some(tmp) = inside("a_long_big_file_has_progress_lines_and_holes_have_none") else {
            return;
        };
        let mut target = target(&tmp);
        let top = target.path.clone();
        let mut progress = Progress::new("test", 0);
        let mut run = started(&mut target, &mut progress);
        let mut b = big_file("/a", 5, 1 << 20);
        b.had_holes = false;
        let md5 = [1; 16];
        let mut one = |with_data: bool| {
            run.progress.last = None;
            let mut copy = |out: &mut dyn DataSink| {
                let data = if with_data { 4096 } else { 0 };
                out.hole((1 << 20) - data)?;
                if with_data {
                    out.data(&[1; 4096])?;
                }
                Ok(BigEnd {
                    bytes: 1 << 20,
                    md5,
                })
            };
            run.big(&b, "x", &mut copy).unwrap();
            let m = fs::metadata(top.join("a")).unwrap();
            fs::remove_file(top.join("a")).unwrap();
            run.later.links_mut().next_set();
            (run.progress.last.is_some(), m.len(), m.blocks())
        };
        assert_eq!(one(false), (false, 1 << 20, 0));
        assert_eq!(one(true), (true, 1 << 20, 8));
    }

    /// The first name can be another file by the time a later one comes.
    #[test]
    fn a_big_files_name_is_never_linked_to_what_took_the_first_ones_place() {
        // autorewritten
        let Some(tmp) =
            inside("a_big_files_name_is_never_linked_to_what_took_the_first_ones_place")
        else {
            return;
        };
        let mut target = target(&tmp);
        let top = target.path.clone();
        let mut progress = Progress::new("test", 0);
        let mut run = started(&mut target, &mut progress);
        let mut copies = 0;
        let mut one = |b: &BigFile, end: Result<[u8; 16], DataError>| {
            run.big(b, "x", &mut |out| {
                copies += 1;
                out.data(&b.info.ino.to_be_bytes())?;
                end.clone().map(|md5| BigEnd { bytes: 8, md5 })
            })
            .unwrap();
        };
        let whole = Ok([1; 16]);
        let big = |name: &str, ino| big_file(name, ino, 8);
        // By another big file: with names of its own, and with none.
        one(&big("/a", 5), whole.clone());
        one(&big("/a", 6), whole.clone());
        one(&big("/b", 5), whole.clone());
        one(&big("/b2", 5), whole.clone());
        one(&big("/a2", 6), whole.clone());
        let mut alone = big("/a", 7);
        alone.info.nlink = 1;
        one(&alone, whole.clone());
        // Two more names are left of this one, then none.
        one(&big("/a3", 6), whole.clone());
        one(&big("/a2", 8), whole.clone());
        one(&big("/a3", 8), whole.clone());
        one(&big("/a4", 6), whole.clone());
        // By a directory.
        one(&big("/c", 9), whole.clone());
        let mut dir = big("/c", 10);
        dir.info.mode = 0o040_700;
        one(&dir, whole.clone());
        one(&big("/c2", 9), whole.clone());
        // By one that is damaged, not as it was, or can't be written.
        let bad = Err(DataError::Bad("no".into()));
        let full = Err(DataError::Sink(set::SinkError::File("no".into())));
        for (n, end) in [(20, bad), (30, Ok([2; 16])), (40, full)] {
            one(&big(&format!("/d{n}"), n), whole.clone());
            one(&big(&format!("/d{n}"), n + 1), end);
            one(&big(&format!("/e{n}"), n), whole.clone());
            one(&big(&format!("/f{n}"), n + 1), whole.clone());
        }
        let ino = |n: &str| {
            let b = fs::read(top.join(n)).unwrap();
            u64::from_be_bytes(b.try_into().unwrap())
        };
        for (name, want) in [
            ("a", 7),
            ("b", 5),
            ("b2", 5),
            ("a2", 8),
            ("a3", 8),
            ("a4", 6),
            ("c2", 9),
            ("d20", 21),
            ("e20", 20),
            ("f20", 21),
            ("d30", 31),
            ("e30", 30),
            ("f30", 31),
            ("e40", 40),
            ("f40", 41),
        ] {
            assert_eq!(ino(name), want, "{name}");
        }
        assert!(!top.join("d40").exists());
        let same = |a: &str, b: &str| {
            let meta = |n: &str| fs::metadata(top.join(n)).unwrap().ino();
            meta(a) == meta(b)
        };
        assert!(same("b", "b2") && same("a2", "a3"));
        assert_eq!(copies, 20);
        let c = run.report.counts;
        assert_eq!((c.big_files, c.files, c.hard_links), (19, 0, 4));
    }

    /// What `members` makes of a sound set, and the paths of what it lost.
    fn members_of(run: &mut Run<'_>, reader: &mut dyn SetReader) -> Vec<(Code, String)> {
        run.report = Report::default();
        let mut listed = Listing::new(Vec::new());
        let end = run.members(reader, Holes::Unknown, &mut listed, "x");
        end.unwrap().unwrap();
        items(run.report.incomplete_list())
    }

    /// afio and star write just this when a file is replaced while they run
    /// and its path comes to them twice (run).
    #[test]
    fn a_member_is_never_linked_to_another_file_of_its_first_names_path() {
        // autorewritten
        let Some(tmp) = inside("a_member_is_never_linked_to_another_file_of_its_first_names_path")
        else {
            return;
        };
        let mut target = target(&tmp);
        let top = target.path.clone();
        let mut progress = Progress::new("test", 0);
        let mut run = started(&mut target, &mut progress);
        let read = |n: &str| fs::read(top.join(n)).unwrap();
        let ino = |n: &str| fs::symlink_metadata(top.join(n)).unwrap().ino();
        let there = |n: &str| top.join(n).symlink_metadata().is_ok();

        let afio = |set: &[Vec<u8>]| {
            let set = [&set.concat()[..], &afio::tests::trailer(0)].concat();
            afio::Reader::new(Arc::new(set), None, Tools::default())
        };
        let m = |ino, mode, name: &str, data: &[u8]| {
            afio::tests::old([1, ino, mode, 0, 0, 4, 1, 5], name.as_bytes(), data)
        };
        let (f, l) = (0o100_644, 0o120_777);
        let set = [
            m(5, f, "x", b"five"),
            m(5, f, "x", b""), // the same file twice is no other one
            m(5, f, "x2", b""),
            m(6, f, "x", b"six"),
            m(5, f, "y", b""),
            m(6, f, "w", b""),
            // No other name is left: the data are still in the set.
            m(7, f, "z", b"seven"),
            m(8, f, "z", b"eight"),
            m(7, f, "z1", b""),
            m(7, f, "z2", b""),
            // A link's target isn't read again.
            m(9, l, "s", b"to"),
            m(10, l, "s", b"other"),
            m(9, l, "s2", b""),
        ];
        // `check`, which writes nothing, says the same.
        let checked = |reader: &mut dyn SetReader| {
            let mut r = Report::default();
            check::members(reader, 0, None, &mut r, None, &mut |_| {}).unwrap();
            items(r.incomplete_list())
        };
        let lost = members_of(&mut run, &mut afio(&set));
        assert_eq!(lost, checked(&mut afio(&set)));
        assert_eq!(lost, own(&[(Code::LinkTarget, "s2")]));
        assert_eq!((read("x"), read("w")), (b"six".into(), b"six".into()));
        assert_eq!((read("x2"), read("y")), (b"five".into(), b"five".into()));
        assert_eq!((read("z"), read("z1")), (b"eight".into(), b"seven".into()));
        assert!(ino("x") == ino("w") && ino("y") == ino("x2") && ino("z1") == ino("z2"));
        assert!(!there("s2"));

        let star = |set: &[Vec<u8>]| {
            let tar = [&set.concat()[..], &star::tests::end()].concat();
            star::Reader::new(star::Input::Plain(Box::new(io::Cursor::new(tar))))
        };
        let m = |kind: u8, name: &str, data: &[u8], mtime| {
            star::tests::dated(kind, name.as_bytes(), data, mtime)
        };
        let set = [
            m(b'0', "sx", b"five", 5),
            m(b'1', "sx", b"sx", 5),
            m(b'0', "sx", b"six", 6),
            // All its names have gone to the other, so its data have too.
            m(b'1', "sy", b"sx", 5),
            m(b'1', "sw", b"sx", 6),
            // Which of the two it is can't be told.
            m(b'0', "sz", b"seven", 5),
            m(b'0', "sz", b"eight", 5),
            m(b'1', "sz1", b"sz", 5),
            // What the set gives no file for, or doesn't have at all, isn't
            // what an earlier set had there.
            m(b'M', "x", b"part", 5),
            m(b'1', "x3", b"x", 5),
            m(b'1', "w2", b"w", 5),
            // A new file with the inode of a removed one: star takes it for
            // another name of that.
            m(b'0', "old", b"old", 5),
            m(b'1', "new", b"old", 6),
            m(b'1', "new2", b"new", 6),
        ];
        let lost = members_of(&mut run, &mut star(&set));
        assert_eq!(lost, checked(&mut star(&set)));
        let want = own(&[
            (Code::LinkTarget, "sy"),
            (Code::LinkTarget, "sz1"),
            (Code::Unsupported, "x"),
            (Code::LinkTarget, "x3"),
            (Code::LinkTarget, "w2"),
            (Code::LinkTarget, "new"),
            (Code::LinkTarget, "new2"),
        ]);
        assert_eq!(lost, want);
        assert_eq!((read("sx"), ino("sx")), (b"six".into(), ino("sw")));
        assert!(
            !["sy", "sz1", "x3", "w2", "new", "new2"]
                .into_iter()
                .any(there)
        );
    }

    // ---- Whole runs ----

    /// One medium at DISC with these FILES.
    fn medium(disc: &Path, files: &[(&str, &[u8])]) -> Media {
        // autorewritten
        fs::create_dir(disc).unwrap();
        for (name, data) in files {
            fs::write(disc.join(name), data).unwrap();
        }
        Media {
            discs: vec![Medium {
                number: 1,
                dir: disc.into(),
            }],
            ..no_media()
        }
    }

    fn place(rel: &str) -> Place {
        Place {
            medium: 0,
            rel: rel.into(),
        }
    }

    /// The set in the medium's file NUMBER, without any list.
    fn set(number: u32, format: Format) -> SetFile {
        // autorewritten
        SetFile {
            number,
            format,
            codec: None,
            place: place(&number.to_string()),
            size: 1,
            filelist: None,
            xattrs: None,
            acls: None,
        }
    }

    /// An afio set of these members, each with another name elsewhere: inode, mode, name, data.
    fn afio_set(members: &[(u32, u32, &str, &[u8])]) -> Vec<u8> {
        let one = |&(ino, mode, name, data): &(u32, u32, &str, &[u8])| {
            afio::tests::old([1, ino, mode, 0, 0, 2, 1, 5], name.as_bytes(), data)
        };
        let mut set: Vec<u8> = members.iter().flat_map(one).collect();
        set.extend(afio::tests::trailer(0));
        set
    }

    /// The set, code and path of each item.
    fn with_sets(l: &List) -> Vec<(Option<u32>, Code, String)> {
        let one = |i: &Item| (i.set, i.code, path_of(i));
        l.items().iter().map(one).collect()
    }

    /// Three afio sets, each path of whose lists shows something of the order, and an
    /// image and two big files, as a medium in DISC.
    fn three_sets(disc: &Path) -> Media {
        // autorewritten
        let (file, dir) = (0o100_644, 0o040_755);
        let first = afio_set(&[
            (5, file, "small", b"small"),
            (6, dir, "d", b""),
            (7, file, "x", b"0"),
        ]);
        let second = afio_set(&[(5, file, "d/late", b"late"), (6, file, "x", b"1")]);
        let xattrs = |paths: &[&str]| {
            let block = |p: &&str| format!("# file: {p}\nuser.x=0x01\n\n");
            pack(paths.iter().map(block).collect::<String>().as_bytes())
        };
        let inherited = pack(
            b"# file: d\n# owner: root\n# group: root\nuser::rwx\ngroup::r-x\nother::r-x\n\
              default:user::rwx\ndefault:user:7:rwx\ndefault:group::r-x\ndefault:mask::rwx\n\
              default:other::r-x\n\n",
        );
        let mut media = medium(
            disc,
            &[
                ("0", &first),
                ("2", &second),
                ("names", b"/d/late\n/x\n/gone\n/dev/gone\nhalf\n"),
                ("acl", &inherited),
                ("xattr0", &xattrs(&["nowhere"])),
                // Of what isn't in the set that is said already, but for the half name.
                ("xattr2", &xattrs(&["gone", "dev/gone", "half", "d/late"])),
                ("xattr.big", &xattrs(&["no-big", "d/big"])),
                ("slice", b"big"),
            ],
        );
        // The one between can't be opened.
        media.sets = [0, 1, 2].map(|n| set(n, Format::Afio)).into();
        (media.sets[0].xattrs, media.sets[0].acls) = (Some(place("xattr0")), Some(place("acl")));
        media.sets[1].filelist = Some(place("not-there"));
        (media.sets[2].xattrs, media.sets[2].filelist) =
            (Some(place("xattr2")), Some(place("names")));
        media.big_xattrs = Some(place("xattr.big"));
        media.bigs = ["/dev/sda", "/d/big", "/x"]
            .map(|n| big_file(n, 9, 3))
            .into();
        let mut md5 = Md5::new();
        md5.update(b"big");
        media.bigs[1].info.md5 = Some(md5.finish());
        media.bigs[2].info.md5 = None;
        for b in &mut media.bigs {
            b.parts = vec![Part {
                medium: 0,
                rel: "slice".into(),
                codec: None,
                size: 3,
            }];
        }
        media
    }

    #[test]
    fn sets_then_big_files_then_lists_and_each_item_has_its_set() {
        // autorewritten
        let Some(tmp) = inside("sets_then_big_files_then_lists_and_each_item_has_its_set") else {
            return;
        };
        let media = three_sets(&tmp.0.join("disc"));
        let mut target = target(&tmp);
        let top = target.path.clone();
        let mut progress = Progress::new("test", media.total());
        let end = run(&media, &Tools::default(), &mut target, &mut progress);
        assert_eq!(end.stopped, None);
        let lost = end.report.incomplete_list();
        let want = [
            (None, Code::PartitionImage, "dev/sda"),
            (Some(1), Code::ListDamaged, "-"), // it should have attribute lists
            (Some(1), Code::ListDamaged, "-"),
            (Some(1), Code::SetDamaged, "-"),
            (Some(2), Code::NotInSet, "gone"),
            (Some(2), Code::NewlineName, "half"),
            (Some(0), Code::NoSuchPath, "nowhere"),
            (Some(2), Code::NoSuchPath, "half"),
            (None, Code::NoSuchPath, "no-big"),
        ];
        assert_eq!(with_sets(lost), want.map(|(s, c, p)| (s, c, p.to_owned())));
        let text = |i: usize| &lost.items()[i].text;
        assert!(text(2).starts_with("its file list can't be read: "));
        assert!(text(3).starts_with("at byte 0: can't be opened: "));
        assert!(text(3).ends_with("; what follows is lost"));
        // Not a word of sockets, which only star can't store.
        assert!(text(4).ends_with(": gone or unreadable at the time"));
        let notes = with_sets(end.report.note_list());
        for (set, code, path) in [
            (Some(0), Code::SplitLink, "small"),
            (Some(2), Code::DeviceGone, "dev/gone"),
            (None, Code::Records, "x"),
            (None, Code::SplitLink, "d/big"),
            (None, Code::SplitLink, "x"),
        ] {
            assert!(notes.contains(&(set, code, path.into())), "{notes:?}");
        }
        let last = notes.last().unwrap();
        assert_eq!((last.0, last.1), (None, Code::NoChecksum));
        let c = end.report.counts;
        assert_eq!((c.sets, c.files, c.big_files, c.dirs), (2, 4, 2, 1));

        assert!(!top.join("dev").exists());
        // The last of a path wins.  A set and the big files number their files anew: `d/big`
        // is no other name of `d/late`, though each is the first.
        let read = |n: &str| fs::read(top.join(n)).unwrap();
        assert_eq!(
            (read("small"), read("d/late")),
            (b"small".into(), b"late".into())
        );
        assert_eq!((read("x"), read("d/big")), (b"big".into(), b"big".into()));
        // The default ACL came after all the files, which would have inherited it.
        let up = fs::File::open(&top).unwrap();
        let down = fs::File::open(top.join("d")).unwrap();
        let has =
            |dir, name: &[u8], attr: &[u8]| sys::get_xattr(dir, name, attr).unwrap().is_some();
        assert!(has(&up, b"d", acl::DEFAULT));
        for name in [&b"late"[..], b"big"] {
            assert!(!has(&down, name, acl::ACCESS));
            assert!(has(&down, name, b"user.x"));
        }
        assert_eq!(fs::metadata(top.join("d")).unwrap().mtime(), 5);
    }

    #[test]
    fn a_full_disk_stops_the_run_where_it_is() {
        // autorewritten
        let Some(tmp) = inside("a_full_disk_stops_the_run_where_it_is") else {
            return;
        };
        let long = vec![b'x'; 200 << 10];
        let file = 0o100_644;
        let first = afio_set(&[(5, file, "a", b"a"), (6, file, "long", &long)]);
        let second = afio_set(&[(5, file, "b", b"b")]);
        let mut media = medium(
            &tmp.0.join("disc"),
            &[
                ("0", &first),
                ("1", &second),
                ("names", b"/a\n/long\n/gone\n"),
            ],
        );
        media.sets = [0, 1].map(|n| set(n, Format::Afio)).into();
        media.sets[0].filelist = Some(place("names"));

        let top = tmp.0.join("t");
        mount_tmpfs(&top, "size=64k,mode=755");
        let mut target = Target::open(&top, &[]).unwrap();
        let mut progress = Progress::new("test", media.total());
        let end = run(&media, &Tools::default(), &mut target, &mut progress);
        let Stopped(why) = end.stopped.unwrap();
        assert!(why.starts_with("/long: "), "{why}");
        assert_eq!(fs::read(top.join("a")).unwrap(), b"a");
        assert!(!top.join("b").exists());
        // Nobody knows what else the set has, so nothing is said to be missing.
        let lost = items(end.report.incomplete_list());
        assert!(!lost.iter().any(|(c, _)| *c == Code::NotInSet), "{lost:?}");
        assert_eq!(end.report.counts.sets, 0);
        // What is said of the whole backup is in no set.
        let notes = with_sets(end.report.note_list());
        let last = notes.last().unwrap();
        assert_eq!((last.0, last.1), (None, Code::NoChecksum));
    }

    #[test]
    fn what_did_not_reach_the_disk_stops_the_run() {
        // autorewritten
        let Some(tmp) = inside("what_did_not_reach_the_disk_stops_the_run") else {
            return;
        };
        let mut target = target(&tmp);
        // This one can't be synced.
        target.mounts[0].dir = sys::open_path(target.root(), b"").unwrap();
        let mut progress = Progress::new("test", 0);
        let end = run(&no_media(), &Tools::default(), &mut target, &mut progress);
        let Stopped(why) = end.stopped.unwrap();
        let start = "not all is on the disk: the file system at /: ";
        assert!(why.starts_with(start), "{why}");
    }

    /// afio's and star's own archives and getfattr's and getfacl's lists, as
    /// a medium in DISC.
    fn fixtures(disc: &Path) -> Media {
        // autorewritten
        let from = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
        let read = |file: &str| fs::read(from.join(file)).unwrap();
        // The lists are of another tree: one path of theirs becomes one of
        // this.
        let list = |file: &str| {
            let mut out = Vec::new();
            for l in read(file).split_inclusive(|&b| b == b'\n') {
                match l.strip_prefix(b"# file: mnt/t/l/plain") {
                    Some(rest) => out.extend([b"# file: a/small", rest].concat()),
                    None => out.extend(l),
                }
            }
            pack(&out)
        };
        let mut media = medium(
            disc,
            &[
                ("0", &read("afio/tree.afio.gz")),
                ("1", &read("star/tree.star.gz")),
                ("names", &read("star/tree.list")),
                ("acl.gz", &list("lists/acl")),
                ("xattr.gz", &list("lists/xattr")),
            ],
        );
        media.sets = vec![set(0, Format::Afio), set(1, Format::Star)];
        for s in &mut media.sets {
            s.codec = Some(Codec::Gzip);
        }
        media.sets[0].xattrs = Some(place("xattr.gz"));
        media.sets[0].acls = Some(place("acl.gz"));
        media.sets[1].filelist = Some(place("names"));
        media
    }

    #[test]
    fn a_whole_backup_from_the_real_programs_output() {
        // autorewritten
        let Some(tmp) = inside("a_whole_backup_from_the_real_programs_output") else {
            return;
        };
        let media = fixtures(&tmp.0.join("disc"));
        let tools = Tools::find(&crate::codec::TOOL_DIRS.map(Path::new));
        if tools.bzip2.is_none() {
            eprintln!("skipped: no bzip2 here, which the star set needs");
            return;
        }
        let mut target = target(&tmp);
        let top = target.path.clone();
        let mut progress = Progress::new("test", media.total());
        let end = run(&media, &tools, &mut target, &mut progress);
        assert_eq!(end.stopped, None);
        let lost = items(end.report.incomplete_list());
        let of = |code| lost.iter().filter(|(c, _)| *c == code).count();
        // Set 1 has no lists where set 0 does.  Of the lists' other paths, a
        // file and a directory have something to set, each in both lists.
        assert_eq!(of(Code::ListDamaged), 1, "{lost:?}");
        assert_eq!(of(Code::NoSuchPath), 4, "{lost:?}");
        assert_eq!(lost.len(), 5, "{lost:?}");
        // The star set's paths have parents it doesn't hold.
        let notes = items(end.report.note_list());
        for p in ["mnt", "mnt/t"] {
            assert!(notes.contains(&(Code::ParentMade, p.into())), "{notes:?}");
        }
        afio_tree(&top);
        star_tree(&top.join("mnt/t/s"));
    }

    fn afio_tree(top: &Path) {
        // autorewritten
        let meta = |n: &str| top.join(n).symlink_metadata().unwrap();
        assert_eq!(fs::read(top.join("a/small")).unwrap(), b"hello\n");
        assert_eq!(fs::read(top.join("a/x.z")).unwrap().len(), 29);
        assert_eq!(meta("a/h1").ino(), meta("a/h2").ino());
        assert_eq!(meta("a/s1").ino(), meta("a/s2").ino());
        let m = meta("a/setuid");
        assert_eq!((m.uid(), m.gid(), m.mode()), (1, 4, 0o104_755));
        assert!(meta("a/1960").mtime() < 0);
        assert_eq!(meta("a/dir").mode() & 0o7777, 0o1777);
        for dir in ["a", "a/dir"] {
            assert_eq!(meta(dir).mtime(), 1_580_702_706);
        }
        let to = fs::read_link(top.join("a/abs")).unwrap();
        assert_eq!(to, Path::new("/nonexistent/x"));
        let dir = fs::File::open(top.join("a")).unwrap();
        let empty = sys::get_xattr(&dir, b"small", b"user.empty").unwrap();
        assert_eq!(empty.as_deref(), Some(&b""[..]));
    }

    fn star_tree(top: &Path) {
        // autorewritten
        let meta = |n: &str| fs::metadata(top.join(n)).unwrap();
        let hole = meta("all-hole");
        assert_eq!((hole.len(), hole.blocks()), (5_000_000, 0));
        let both = fs::read(top.join("hole-both")).unwrap();
        assert_eq!(both.len(), 1 << 20);
        assert_eq!(&both[73 * 4096..][..4], b"data");
        assert_eq!(meta("hole-both").blocks(), 8);
        let old = meta("old");
        assert_eq!((old.mtime(), old.mtime_nsec()), (-2, 500_000_000));
        let dir = fs::File::open(top).unwrap();
        let has = |n: &[u8], attr: &[u8]| sys::get_xattr(&dir, n, attr).unwrap().is_some();
        // The ACLs name users and groups that no passwd here has; star's
        // own numbers did it.
        assert!(has(b"acl", acl::ACCESS) && has(b"dir", acl::DEFAULT));
        assert!(!has(b"small", acl::ACCESS));
    }
}
