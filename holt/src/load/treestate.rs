//! What a tree holds, to tell whether a copy that failed wrote anything into
//! it: its paths and what lstat says of each, counted and summed.  Two sums
//! that differ are two trees; reading one leaves its sum as it was (no atimes
//! in it).

use std::fs::Metadata;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::ErrorKind;
use std::os::unix::fs::MetadataExt;
use std::path::Path;

/// How many paths the tree at TOP has (0: it isn't there), and the sum of a
/// hash of each, in whatever order they are read.  None where part of it
/// can't be read.
pub(crate) fn of(top: &Path) -> Option<(u64, u64)> {
    up_to(top, u64::MAX)
}

/// Whether the tree at TOP is still what `of` said, HELD.
pub(crate) fn still(top: &Path, held: (u64, u64)) -> bool {
    up_to(top, held.0) == Some(held)
}

/// `of`, but None as soon as there are more than MOST paths: a copy stopped
/// part way can have written a whole system, and a stop isn't to wait while
/// all of it is read.
fn up_to(top: &Path, most: u64) -> Option<(u64, u64)> {
    // autorewritten
    let (mut count, mut sum) = (0, 0u64);
    let mut todo = vec![top.to_path_buf()];
    while let Some(path) = todo.pop() {
        let meta = match path.symlink_metadata() {
            Ok(meta) => meta,
            // TOP alone may be missing: any other path was there a moment ago.
            Err(e) if count == 0 && e.kind() == ErrorKind::NotFound => return Some((0, 0)),
            Err(_) => return None,
        };
        count += 1;
        if count > most {
            return None;
        }
        sum = sum.wrapping_add(hash(&path, &meta));
        if meta.is_dir() {
            for entry in path.read_dir().ok()? {
                todo.push(entry.ok()?.path());
            }
        }
    }
    Some((count, sum))
}

/// A hash of PATH and of the fields of META, lstat's answer, that show a
/// change.  Not the atime: reading moves that.
fn hash(path: &Path, meta: &Metadata) -> u64 {
    let mut h = DefaultHasher::new();
    (meta.dev(), meta.ino(), meta.mode()).hash(&mut h);
    (meta.uid(), meta.gid(), meta.size()).hash(&mut h);
    (meta.mtime(), meta.mtime_nsec()).hash(&mut h);
    (meta.ctime(), meta.ctime_nsec()).hash(&mut h);
    path.hash(&mut h);
    h.finish()
}

#[cfg(test)]
mod tests {
    use super::{of, still, up_to};
    use crate::testutil::Tree;
    use std::fs::{self, Permissions};
    use std::io::{self, Write as _};
    use std::os::unix::fs::{PermissionsExt, symlink};
    use std::path::Path;
    use std::time::{Duration, SystemTime};

    fn chmod(path: &Path, mode: u32) -> io::Result<()> {
        fs::set_permissions(path, Permissions::from_mode(mode))
    }

    #[test]
    fn every_path_counts_and_no_link_is_followed() {
        // autorewritten
        let t = Tree::new("load-treestate");
        let count = || of(&t.p("/mnt")).map(|held| held.0);
        assert_eq!(of(&t.p("/mnt")), Some((0, 0)));
        t.dir("/mnt");
        assert_eq!(count(), Some(1));
        t.file("/mnt/etc/fstab", "one").file("/outside/file", "");
        assert_eq!(count(), Some(3));
        t.symlink("/mnt/gone", "/nowhere")
            .symlink("/mnt/loop", ".")
            .symlink("/mnt/out", "../outside");
        assert_eq!(count(), Some(6));
        // Nor is TOP, where it is one.
        assert_eq!(of(&t.p("/mnt/out")).map(|held| held.0), Some(1));
    }

    #[test]
    fn it_stops_past_the_most() {
        let t = Tree::new("load-treestate");
        t.file("/mnt/etc/fstab", "one");
        let (top, all) = (t.p("/mnt"), of(&t.p("/mnt")));
        assert_eq!(all.map(|held| held.0), Some(3));
        assert_eq!([0, 1, 2].map(|most| up_to(&top, most)), [None; 3]);
        assert_eq!([3, 4].map(|most| up_to(&top, most)), [all; 2]);
        // A tree that isn't there has no path too many.
        assert_eq!(up_to(&t.p("/none"), 0), Some((0, 0)));
    }

    /// Whatever a copy does to a tree shows; reading it doesn't.
    #[test]
    fn every_change_shows() {
        // autorewritten
        type Change = fn(&Path) -> io::Result<()>;
        let changes: [(&str, Change); 13] = [
            ("written", |p| fs::write(p.join("etc/fstab"), "two")),
            ("longer", |p| fs::write(p.join("etc/fstab"), "three")),
            ("mode", |p| chmod(&p.join("etc"), 0o700)),
            ("top's mode", |p| chmod(p, 0o700)),
            ("time", |p| {
                fs::File::open(p.join("etc/fstab"))?.set_modified(SystemTime::UNIX_EPOCH)
            }),
            ("written, its time put back", |p| {
                let file = fs::File::options().write(true).open(p.join("etc/fstab"))?;
                let time = file.metadata()?.modified()?;
                (&file).write_all(b"two")?;
                file.set_modified(time)
            }),
            ("hard link", |p| {
                fs::hard_link(p.join("etc/fstab"), p.join("x"))
            }),
            ("new directory", |p| fs::create_dir(p.join("var"))),
            ("new link", |p| symlink("etc", p.join("x"))),
            ("renamed", |p| fs::rename(p.join("srv"), p.join("opt"))),
            ("replaced", |p| {
                fs::write(p.join("x"), "one")?;
                fs::rename(p.join("x"), p.join("etc/fstab"))
            }),
            ("removed", |p| fs::remove_file(p.join("etc/fstab"))),
            ("all of it gone", |p| fs::remove_dir_all(p)),
        ];
        let t = Tree::new("load-treestate");
        let trees: Vec<_> = (0..changes.len())
            .map(|i| {
                t.file(&format!("/{i}/etc/fstab"), "one")
                    .dir(&format!("/{i}/srv"));
                let top = t.p(&format!("/{i}"));
                let held = of(&top).unwrap();
                (top, held)
            })
            .collect();
        // Past the tick of the kernel's clock in which they were made: a file
        // changed twice within one can have the same times.
        std::thread::sleep(Duration::from_millis(20));
        for ((what, change), (top, held)) in changes.iter().zip(&trees) {
            assert_eq!(fs::read(top.join("etc/fstab")).unwrap(), b"one");
            assert!(still(top, *held), "{what}: before it");
            change(top).unwrap();
            assert!(!still(top, *held), "{what}");
        }
    }

    #[test]
    fn a_tree_that_appears_is_a_change() {
        let t = Tree::new("load-treestate");
        assert!(still(&t.p("/mnt"), (0, 0)));
        t.dir("/mnt");
        assert!(!still(&t.p("/mnt"), (0, 0)));
    }

    /// The same files by way of a link: lstat says the same of each.
    #[test]
    fn the_paths_are_in_the_sum() {
        let t = Tree::new("load-treestate");
        t.file("/mnt/etc/fstab", "one").symlink("/link", ".");
        let (held, other) = (of(&t.p("/mnt")).unwrap(), of(&t.p("/link/mnt")).unwrap());
        assert_eq!(held.0, other.0);
        assert_ne!(held.1, other.1);
    }

    #[test]
    fn what_cant_be_read_is_none() {
        // autorewritten
        let t = Tree::new("load-treestate");
        t.file("/mnt/etc/fstab", "one");
        // A file's child: an error, but not that it isn't there.
        assert_eq!(of(&t.p("/mnt/etc/fstab/x")), None);
        let etc = t.p("/mnt/etc");
        // Not to be listed, or its names listed and nothing told of them.
        for mode in [0o300, 0o400] {
            chmod(&etc, mode).unwrap();
            let is_root = etc.read_dir().is_ok() && etc.join("fstab").exists();
            let held = of(&t.p("/mnt"));
            chmod(&etc, 0o755).unwrap();
            if is_root {
                crate::skip::skip("root can read every directory");
                return;
            }
            assert_eq!(held, None, "{mode:o}");
        }
    }
}
