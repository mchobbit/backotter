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
    use std::os::unix::fs::symlink;
    use std::path::PathBuf;

    struct Tmp(PathBuf);

    impl Tmp {
        fn new(name: &str) -> Self {
            let dir = format!("bko-mondo-file-{name}-{}", std::process::id());
            let p = std::env::temp_dir().join(dir);
            fs::create_dir(&p).unwrap();
            Self(p)
        }
    }

    impl Drop for Tmp {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn mode(p: &Path) -> u32 {
        fs::metadata(p).unwrap().permissions().mode() & 0o7777
    }

    #[test]
    fn a_new_file_takes_nothings_place() {
        let tmp = Tmp::new("place");
        let path = tmp.0.join("a.json");
        let spot = Spot::find(&path).unwrap();
        spot.free().unwrap();
        spot.place(b"one").unwrap();
        assert_eq!(
            (spot.read().unwrap().as_slice(), mode(&path)),
            (&b"one"[..], 0o600)
        );
        assert!(spot.free().unwrap_err().contains("exists already"));
        // It came between the look and the writing.
        assert!(spot.place(b"two").unwrap_err().contains("exists already"));
        assert_eq!(spot.read().unwrap(), b"one");

        let link = tmp.0.join("link");
        symlink("nowhere", &link).unwrap();
        let spot = Spot::find(&link).unwrap();
        assert!(spot.free().is_err() && spot.is_link());
        assert!(spot.place(b"x").is_err() && spot.read().is_err());
        assert_eq!(
            fs::read_dir(&tmp.0).unwrap().count(),
            2,
            "nothing is left over"
        );
    }

    #[test]
    fn a_replaced_file_keeps_its_mode() {
        let tmp = Tmp::new("replace");
        let path = tmp.0.join("a.json");
        fs::write(&path, "one").unwrap();
        fs::set_permissions(&path, Permissions::from_mode(0o640)).unwrap();
        let spot = Spot::find(&path).unwrap();
        spot.replace(b"two").unwrap();
        assert_eq!(
            (spot.read().unwrap().as_slice(), mode(&path)),
            (&b"two"[..], 0o640)
        );
        assert_eq!(fs::read_dir(&tmp.0).unwrap().count(), 1);
        fs::remove_file(&path).unwrap();
        assert!(spot.replace(b"x").is_err());
        assert_eq!(fs::read_dir(&tmp.0).unwrap().count(), 0);
    }

    #[test]
    fn what_is_no_file_of_ours() {
        let tmp = Tmp::new("odd");
        for no in ["/", "..", "", "/nonexistent/a"] {
            assert!(Spot::find(Path::new(no)).is_err(), "{no}");
        }
        assert!(Spot::find(Path::new("a")).is_ok());
        assert!(Spot::find(&tmp.0).unwrap().read().is_err());
        let long = tmp.0.join("long");
        fs::write(&long, vec![b' '; (MAX + 1).try_into().unwrap()]).unwrap();
        let why = Spot::find(&long).unwrap().read().unwrap_err();
        assert!(why.contains("longer than 16 MiB"), "{why}");
    }
}
