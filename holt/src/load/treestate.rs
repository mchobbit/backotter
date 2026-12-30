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
    use std::os::unix::fs::PermissionsExt;

    /// Whatever a copy does to a tree shows; reading it doesn't.
    #[test]
    fn every_change_shows() {
        let t = Tree::new("load-treestate");
        let now = || of(&t.p("/mnt"));
        assert_eq!(now(), Some((0, 0)));
        t.file("/mnt/etc/fstab", "one")
            .symlink("/mnt/bin", "usr/bin")
            .symlink("/mnt/gone", "/nowhere");
        let mut was = now();
        assert_eq!(was.map(|w| w.0), Some(5));
        assert_eq!(std::fs::read(t.p("/mnt/etc/fstab")).unwrap(), b"one");
        assert!(still(&t.p("/mnt"), was.unwrap()));
        assert_eq!(up_to(&t.p("/mnt"), 4), None);
        let private = || std::fs::Permissions::from_mode(0o700);
        let changes: [&dyn Fn() -> std::io::Result<()>; 6] = [
            &|| std::fs::write(t.p("/mnt/etc/fstab"), "two"),
            &|| std::fs::set_permissions(t.p("/mnt/etc"), private()),
            &|| std::fs::hard_link(t.p("/mnt/etc/fstab"), t.p("/mnt/x")),
            &|| std::fs::create_dir(t.p("/mnt/var")),
            &|| std::fs::rename(t.p("/mnt/var"), t.p("/mnt/srv")),
            &|| std::fs::remove_file(t.p("/mnt/etc/fstab")),
        ];
        for (i, change) in changes.iter().enumerate() {
            // Past the last change's tick of the kernel's clock.
            std::thread::sleep(std::time::Duration::from_millis(20));
            change().unwrap();
            assert!(!still(&t.p("/mnt"), was.unwrap()), "{i}");
            was = now();
        }
    }
}
