//! The layout's own file: read, put in place, replaced.

use crate::entry::show;
use crate::sys;
use std::fs::{File, Metadata, Permissions};
use std::io::{self, Read as _, Write as _};
use std::os::unix::ffi::OsStrExt as _;
use std::os::unix::fs::{MetadataExt as _, PermissionsExt as _, fchown};
use std::path::Path;

/// Of a layout's file.  The biggest one with 4096 of everything is smaller.
pub const MAX: u64 = 16 << 20;

/// A name in a directory, which stays that directory whatever is renamed
/// meanwhile.
#[derive(Debug)]
pub struct Spot {
    dir: File,
    name: Vec<u8>,
    /// The path as the user gave it, escaped, for the texts.
    shown: String,
}

impl Spot {
    /// # Errors
    ///
    /// PATH has no file name, or its directory isn't there.
    pub fn find(path: &Path) -> Result<Self, String> {
        // autorewritten
        let shown = show(path.as_os_str().as_bytes());
        let Some(name) = path.file_name() else {
            return Err(format!("{shown} isn't the name of a file"));
        };
        // A bare name's parent is empty, and no directory has that name.
        let dir = path.parent().filter(|p| !p.as_os_str().is_empty());
        let dir = sys::open_top(dir.unwrap_or(Path::new(".")))
            .map_err(|e| format!("the directory of {shown}: {e}"))?;
        Ok(Self {
            dir,
            name: name.as_bytes().to_vec(),
            shown,
        })
    }

    /// # Errors
    ///
    /// Something has the name, be it a link to nothing.
    pub fn free(&self) -> Result<(), String> {
        match sys::open_path(&self.dir, &self.name) {
            Ok(_) => Err(self.taken()),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(format!("{}: {e}", self.shown)),
        }
    }

    fn taken(&self) -> String {
        format!("{} exists already, and nothing is replaced", self.shown)
    }

    /// Whether it is a symbolic link: replacing one would leave the file
    /// itself as it was.
    pub fn is_link(&self) -> bool {
        self.metadata().is_ok_and(|m| m.is_symlink())
    }

    /// Of what has the name itself: a link isn't followed.
    fn metadata(&self) -> io::Result<Metadata> {
        sys::open_path(&self.dir, &self.name)?.metadata()
    }

    /// # Errors
    ///
    /// It isn't there, isn't a regular file, or is longer than `MAX`.
    pub fn read(&self) -> Result<Vec<u8>, String> {
        // autorewritten
        let mut data = Vec::new();
        // One byte more than it may have shows that it is too long.
        sys::open_read(&self.dir, &self.name)
            .and_then(|f| f.take(MAX + 1).read_to_end(&mut data))
            .map_err(|e| format!("{}: {e}", self.shown))?;
        if data.len() as u64 > MAX {
            return Err(format!("{} is longer than {} MiB", self.shown, MAX >> 20));
        }
        Ok(data)
    }

    /// A new file with DATA under the name, whole or not at all.
    ///
    /// # Errors
    ///
    /// Something has the name by now, or what the file system gives.
    pub fn place(&self, data: &[u8]) -> Result<(), String> {
        // autorewritten
        self.with_temp(|file, temp| {
            file.write_all(data)?;
            file.sync_all()?;
            sys::rename_new(&self.dir, temp, &self.name)
        })
        .map_err(|e| match e.kind() {
            io::ErrorKind::AlreadyExists => self.taken(),
            _ => self.unwritten(&e),
        })
    }

    /// DATA in place of the file, with its owner, group and permissions (not
    /// the set-id and sticky bits).  Where it can't have both that owner and
    /// that group, it is ours and 0600.
    ///
    /// # Errors
    ///
    /// What the file system gives; the file is then as it was.
    pub fn replace(&self, data: &[u8]) -> Result<(), String> {
        self.with_temp(|file, temp| {
            file.write_all(data)?;
            self.copy_owner_and_mode(file)?;
            file.sync_all()?;
            sys::rename(&self.dir, temp, &self.name)
        })
        .map_err(|e| self.unwritten(&e))
    }

    fn unwritten(&self, e: &io::Error) -> String {
        format!("{} can't be written: {e}", self.shown)
    }

    /// Has FILL write a new file and move it to the name; if that fails, the
    /// new file goes again.  FILL gets the file and the name it has till then.
    fn with_temp(&self, fill: impl FnOnce(&mut File, &[u8]) -> io::Result<()>) -> io::Result<()> {
        // autorewritten
        let (mut file, temp) = self.create_temp()?;
        let done = fill(&mut file, &temp);
        if done.is_ok() {
            // It is in place; not every file system can sync a directory.
            let _ = sys::reopen_dir(&self.dir).and_then(|dir| dir.sync_all());
        } else {
            // What stopped it is what counts.
            let _ = sys::remove(&self.dir, &temp, false);
        }
        done
    }

    /// A new file in the directory, for us alone, and its name.
    fn create_temp(&self) -> io::Result<(File, Vec<u8>)> {
        // autorewritten
        let mut n = 0;
        loop {
            let temp = format!(".bko-mondo-layout.{}.{n}", std::process::id()).into_bytes();
            match sys::create_file(&self.dir, &temp) {
                // One may be left from a run that was killed under the same number.
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists && n < 100 => n += 1,
                made => return Ok((made?, temp)),
            }
        }
    }

    /// FILE gets the owner, group and permissions of what has the name now.
    fn copy_owner_and_mode(&self, file: &File) -> io::Result<()> {
        let old = self.metadata()?;
        let new = file.metadata()?;
        let same_owner = (old.uid(), old.gid()) == (new.uid(), new.gid());
        if !same_owner && fchown(file, Some(old.uid()), Some(old.gid())).is_err() {
            // It can't be given away: then it is ours, for us alone.
            return Ok(());
        }
        file.set_permissions(Permissions::from_mode(old.mode() & 0o777))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::os::unix::ffi::OsStringExt as _;
    use std::os::unix::fs::{chown, symlink};
    use std::path::PathBuf;
    use std::process::Command;

    const ENOENT: i32 = 2;
    const EISDIR: i32 = 21;
    const EFBIG: i32 = 27;
    const ENAMETOOLONG: i32 = 36;

    /// A directory of the test's own.
    struct Tmp(PathBuf);

    impl Tmp {
        fn new(name: &str) -> Self {
            let dir = format!("bko-mondo-file-{name}-{}", std::process::id());
            let p = std::env::temp_dir().join(dir);
            fs::create_dir(&p).unwrap();
            Self(p)
        }

        fn path(&self, name: &str) -> PathBuf {
            self.0.join(name)
        }

        /// The path of a new file with TEXT in it.
        fn file(&self, name: &str, text: &str) -> PathBuf {
            let path = self.path(name);
            fs::write(&path, text).unwrap();
            path
        }

        fn spot(&self, name: &str) -> Spot {
            Spot::find(&self.path(name)).unwrap()
        }

        /// What is in it, sorted.
        fn names(&self) -> Vec<String> {
            let entries = fs::read_dir(&self.0).unwrap();
            let mut names: Vec<_> = entries
                .map(|e| show(e.unwrap().file_name().as_bytes()))
                .collect();
            names.sort();
            names
        }

        /// Makes the files that killed runs would have left; their names,
        /// sorted.
        fn leave_temps(&self, numbers: impl IntoIterator<Item = u32>) -> Vec<String> {
            // autorewritten
            let pid = std::process::id();
            let mut temps = Vec::new();
            for n in numbers {
                let temp = format!(".bko-mondo-layout.{pid}.{n}");
                self.file(&temp, "left");
                temps.push(temp);
            }
            temps.sort();
            temps
        }
    }

    impl Drop for Tmp {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    /// A name longer than a path may be, so that no file system is even asked.
    fn too_long() -> String {
        "n".repeat(4096)
    }

    /// P as the texts have it.
    fn shown(p: &Path) -> String {
        show(p.as_os_str().as_bytes())
    }

    fn mode(p: &Path) -> u32 {
        fs::symlink_metadata(p).unwrap().mode() & 0o7777
    }

    fn set_mode(p: &Path, mode: u32) {
        fs::set_permissions(p, Permissions::from_mode(mode)).unwrap();
    }

    fn os(code: i32) -> io::Error {
        io::Error::from_raw_os_error(code)
    }

    fn taken(p: &Path) -> Result<(), String> {
        let p = shown(p);
        Err(format!("{p} exists already, and nothing is replaced"))
    }

    fn unwritten(p: &Path, code: i32) -> Result<(), String> {
        Err(format!("{} can't be written: {}", shown(p), os(code)))
    }

    #[test]
    fn a_path_without_a_file_name_or_directory_is_refused() {
        // autorewritten
        let tmp = Tmp::new("refused");
        let why = |path: &Path| Spot::find(path).unwrap_err();
        for no in ["", "/", ".", "..", "a/.."] {
            let text = format!("{no} isn't the name of a file");
            assert_eq!(why(Path::new(no)), text);
        }
        let file = tmp.file("file", "");
        for (dir, code) in [(tmp.path("none"), ENOENT), (file, sys::ENOTDIR)] {
            let path = dir.join("a\n");
            let text = format!("the directory of {}: {}", shown(&path), os(code));
            assert_eq!(why(&path), text);
        }
    }

    #[test]
    fn a_path_is_a_directory_and_a_name() {
        // autorewritten
        for (path, dir) in [
            ("a", "."),
            ("../a", ".."),
            ("/a", "/"),
            ("/a/", "/"),
            ("/a/.", "/"),
        ] {
            let spot = Spot::find(Path::new(path)).unwrap();
            let (is, should) = (spot.dir.metadata().unwrap(), fs::metadata(dir).unwrap());
            assert_eq!((is.dev(), is.ino()), (should.dev(), should.ino()), "{path}");
            assert_eq!((&spot.name[..], &spot.shown[..]), (&b"a"[..], path));
        }
    }

    #[test]
    fn an_odd_name_is_kept_and_shown_escaped() {
        // autorewritten
        let tmp = Tmp::new("odd");
        let path = tmp.0.join(std::ffi::OsString::from_vec(b"\xff\n".to_vec()));
        let spot = Spot::find(&path).unwrap();
        spot.place(b"one").unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"one");
        let text = format!(
            r"{}/\377\012 exists already, and nothing is replaced",
            shown(&tmp.0)
        );
        assert_eq!(spot.free(), Err(text));
    }

    #[test]
    fn the_directory_stays_the_same_when_renamed() {
        // autorewritten
        let tmp = Tmp::new("renamed");
        let (dir, moved) = (tmp.path("dir"), tmp.path("moved"));
        fs::create_dir(&dir).unwrap();
        let spot = tmp.spot("dir/a");
        fs::rename(&dir, &moved).unwrap();
        fs::create_dir(&dir).unwrap();
        spot.place(b"one").unwrap();
        assert_eq!(fs::read(moved.join("a")).unwrap(), b"one");
        spot.replace(b"two").unwrap();
        assert_eq!(fs::read(moved.join("a")).unwrap(), b"two");
        assert_eq!(spot.read().unwrap(), b"two");
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 0);
        symlink("none", dir.join("a")).unwrap();
        assert!(!spot.is_link());
    }

    #[test]
    fn whatever_has_the_name_takes_it_and_only_links_are_links() {
        // autorewritten
        let tmp = Tmp::new("taken");
        tmp.file("file", "one");
        fs::create_dir(tmp.path("dir")).unwrap();
        for (link, to) in [("to-file", "file"), ("to-dir", "dir"), ("to-none", "none")] {
            symlink(to, tmp.path(link)).unwrap();
        }
        let before = tmp.names();
        for name in &before {
            let (path, spot) = (tmp.path(name), tmp.spot(name));
            assert_eq!(spot.free(), taken(&path));
            assert_eq!(spot.is_link(), name.starts_with("to-"), "{name}");
            // As when it came between the look and the writing.
            assert_eq!(spot.place(b"two"), taken(&path));
        }
        assert_eq!(tmp.names(), before);
        assert_eq!(fs::read(tmp.path("file")).unwrap(), b"one");

        let none = tmp.spot("none");
        assert_eq!((none.free(), none.is_link()), (Ok(()), false));
        let (path, long) = (tmp.path(&too_long()), tmp.spot(&too_long()));
        let text = format!("{}: {}", shown(&path), os(ENAMETOOLONG));
        assert_eq!((long.free(), long.is_link()), (Err(text), false));
    }

    #[test]
    fn only_a_regular_file_is_read() {
        // autorewritten
        let tmp = Tmp::new("read");
        tmp.file("file", "one");
        tmp.file("empty", "");
        fs::create_dir(tmp.path("dir")).unwrap();
        symlink("file", tmp.path("link")).unwrap();
        assert_eq!(tmp.spot("file").read().unwrap(), b"one");
        assert_eq!(tmp.spot("empty").read().unwrap(), b"");
        let irregular = "not a regular file".to_string();
        for (name, why) in [
            ("dir", irregular.clone()),
            ("link", irregular),
            ("none", os(ENOENT).to_string()),
        ] {
            let text = format!("{}: {why}", shown(&tmp.path(name)));
            assert_eq!(tmp.spot(name).read(), Err(text));
        }
    }

    /// How many bytes this thread has read, where the kernel counts them.
    fn bytes_read() -> Option<u64> {
        let io = fs::read_to_string("/proc/thread-self/io").ok()?;
        let count = io.lines().find_map(|l| l.strip_prefix("rchar: "))?;
        Some(count.parse().unwrap())
    }

    #[test]
    fn a_file_is_read_up_to_16_mib() {
        // autorewritten
        assert_eq!(MAX, 16_777_216);
        let tmp = Tmp::new("long");
        let path = tmp.path("a");
        let spot = tmp.spot("a");
        // All of it holes.
        let file = File::create(&path).unwrap();
        let too_long = Err(format!("{} is longer than 16 MiB", shown(&path)));
        for (len, want) in [
            (MAX, Ok(MAX)),
            (MAX + 1, too_long.clone()),
            (MAX + (1 << 20), too_long),
        ] {
            file.set_len(len).unwrap();
            let before = bytes_read();
            let read = spot.read().map(|data| data.len() as u64);
            assert_eq!(read, want, "{len}");
            // What is past the limit stays unread; the count itself is read too.
            if let (Some(before), Some(after)) = (before, bytes_read()) {
                assert!(after - before < MAX + 10_000, "{len}: {before} to {after}");
            }
        }
    }

    #[test]
    fn a_placed_file_is_whole_and_ours_alone() {
        let tmp = Tmp::new("place");
        let data: Vec<u8> = (0..25_000_u32).flat_map(u32::to_le_bytes).collect();
        tmp.spot("a").place(&data).unwrap();
        assert!(fs::read(tmp.path("a")).unwrap() == data);
        tmp.spot("a").replace(&data[1..]).unwrap();
        assert!(fs::read(tmp.path("a")).unwrap() == data[1..]);
        assert_eq!(mode(&tmp.path("a")), 0o600);
        assert_eq!(tmp.names(), ["a"]);
    }

    #[test]
    fn a_replaced_file_is_another_with_the_same_mode() {
        // autorewritten
        let tmp = Tmp::new("replace");
        for (old, new) in [
            (0o600, 0o600),
            (0o640, 0o640),
            (0o777, 0o777),
            (0o000, 0o000),
            (0o7751, 0o751),
        ] {
            let path = tmp.file("a", "one");
            set_mode(&path, old);
            fs::hard_link(&path, tmp.path("b")).unwrap();
            let spot = tmp.spot("a");
            assert!(!spot.is_link(), "a second name isn't a link");
            spot.replace(b"two").unwrap();
            assert_eq!(mode(&path), new, "{old:o}");
            assert_eq!(tmp.names(), ["a", "b"]);
            set_mode(&path, 0o600);
            set_mode(&tmp.path("b"), 0o600);
            assert_eq!(fs::read(&path).unwrap(), b"two");
            assert_eq!(fs::read(tmp.path("b")).unwrap(), b"one");
            fs::remove_file(tmp.path("b")).unwrap();
        }
    }

    #[test]
    fn a_replaced_file_keeps_its_group() {
        // autorewritten
        let tmp = Tmp::new("group");
        let path = tmp.file("a", "one");
        set_mode(&path, 0o640);
        let ours = fs::metadata(&path).unwrap().gid();
        let status = fs::read_to_string("/proc/self/status").unwrap();
        let groups = status.lines().find_map(|l| l.strip_prefix("Groups:"));
        let mut groups = groups
            .unwrap()
            .split_whitespace()
            .map(|g| g.parse().unwrap());
        let Some(other) = groups.find(|&g| g != ours && chown(&path, None, Some(g)).is_ok()) else {
            println!("not tested: this user is in one group only");
            return;
        };
        tmp.spot("a").replace(b"two").unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"two");
        assert_eq!(fs::metadata(&path).unwrap().gid(), other);
        assert_eq!(mode(&path), 0o640);
    }

    #[test]
    fn a_replaced_link_leaves_its_file_as_it_was() {
        let tmp = Tmp::new("link");
        let file = tmp.file("file", "one");
        symlink("file", tmp.path("link")).unwrap();
        let spot = tmp.spot("link");
        spot.replace(b"two").unwrap();
        assert!(!spot.is_link());
        assert_eq!(spot.read().unwrap(), b"two");
        assert_eq!(fs::read(file).unwrap(), b"one");
    }

    #[test]
    fn what_cannot_be_put_in_place_leaves_nothing() {
        // autorewritten
        let tmp = Tmp::new("failed");
        let (dir, none, long) = (tmp.path("dir"), tmp.path("none"), tmp.path(&too_long()));
        fs::create_dir(&dir).unwrap();
        let spot = tmp.spot(&too_long());
        assert_eq!(spot.place(b"x"), unwritten(&long, ENAMETOOLONG));
        assert_eq!(tmp.spot("dir").replace(b"x"), unwritten(&dir, EISDIR));
        assert_eq!(tmp.spot("none").replace(b"x"), unwritten(&none, ENOENT));
        assert_eq!(tmp.names(), ["dir"]);

        // And here it can't even be made.
        let (path, spot) = (tmp.path("dir/a"), tmp.spot("dir/a"));
        fs::remove_dir(&dir).unwrap();
        assert_eq!(spot.place(b"x"), unwritten(&path, ENOENT));
        assert_eq!(spot.replace(b"x"), unwritten(&path, ENOENT));
    }

    /// In a process of its own, whose files can't grow past a block.
    #[test]
    fn what_cannot_be_written_whole_leaves_nothing() {
        // autorewritten
        const LIMITED: &str = "BKO_MONDO_FILE_TEST_LIMITED";
        if std::env::var_os(LIMITED).is_none() {
            let (_, module) = module_path!().split_once("::").unwrap();
            let run = Command::new("sh")
                .args(["-c", r#"trap "" XFSZ; ulimit -f 1; exec "$0" "$@""#])
                .arg(std::env::current_exe().unwrap())
                .arg(format!(
                    "{module}::what_cannot_be_written_whole_leaves_nothing"
                ))
                .arg("--exact")
                .env(LIMITED, "1")
                .output()
                .unwrap();
            let said = String::from_utf8_lossy(&run.stdout);
            let ok = run.status.success() && said.contains("1 passed");
            let errors = String::from_utf8_lossy(&run.stderr);
            assert!(ok, "{}\n{said}\n{errors}", run.status);
            return;
        }
        let tmp = Tmp::new("limited");
        let (path, new) = (tmp.file("a", "one"), tmp.path("new"));
        let data = [b'x'; 10_000];
        assert_eq!(tmp.spot("new").place(&data), unwritten(&new, EFBIG));
        assert_eq!(tmp.spot("a").replace(&data), unwritten(&path, EFBIG));
        assert_eq!(fs::read(&path).unwrap(), b"one");
        assert_eq!(tmp.names(), ["a"]);
    }

    #[test]
    fn a_directory_that_cannot_be_synced_is_no_error() {
        let tmp = Tmp::new("unsynced");
        let spot = tmp.spot("a");
        // Not to be opened for reading, but by root.
        set_mode(&tmp.0, 0o300);
        let done = (spot.place(b"one"), spot.replace(b"two"));
        set_mode(&tmp.0, 0o700);
        assert_eq!(done, (Ok(()), Ok(())));
        assert_eq!(spot.read().unwrap(), b"two");
    }

    #[test]
    fn what_killed_runs_left_is_passed_over() {
        // autorewritten
        for free in [0, 1, 100] {
            let tmp = Tmp::new(&format!("left-{free}"));
            let mut names = tmp.leave_temps((0..=100).filter(|&n| n != free));
            tmp.spot("a").place(b"one").unwrap();
            tmp.spot("a").replace(b"two").unwrap();
            for temp in &names {
                assert_eq!(fs::read(tmp.path(temp)).unwrap(), b"left");
            }
            names.push("a".to_string());
            assert_eq!(tmp.names(), names);
            assert_eq!(fs::read(tmp.path("a")).unwrap(), b"two");
        }
    }

    #[test]
    fn past_101_names_it_gives_up() {
        // autorewritten
        let tmp = Tmp::new("all");
        let mut names = tmp.leave_temps(0..=100);
        let (new, old) = (tmp.path("new"), tmp.file("old", "one"));
        // It says so of the name itself, though that is free.
        assert_eq!(tmp.spot("new").place(b"x"), taken(&new));
        assert_eq!(tmp.spot("old").replace(b"x"), unwritten(&old, sys::EEXIST));
        names.push("old".to_string());
        assert_eq!(tmp.names(), names);
        assert_eq!(fs::read(&old).unwrap(), b"one");
    }
}
