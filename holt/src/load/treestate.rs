//! What a tree holds, to tell whether a copy that failed wrote anything into
//! it: its paths and what lstat says of each, counted and summed.  Two sums
//! that differ are two trees; reading one leaves its sum as it was (no atimes
//! in it).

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
    let (mut n, mut sum) = (0, 0u64);
    let mut todo = vec![top.to_path_buf()];
    while let Some(p) = todo.pop() {
        let m = match std::fs::symlink_metadata(&p) {
            Ok(m) => m,
            Err(e) if n == 0 && e.kind() == ErrorKind::NotFound => break,
            Err(_) => return None,
        };
        let mut h = DefaultHasher::new();
        (m.dev(), m.ino(), m.mode(), m.uid(), m.gid(), m.size()).hash(&mut h);
        (m.mtime(), m.mtime_nsec(), m.ctime(), m.ctime_nsec()).hash(&mut h);
        p.hash(&mut h);
        sum = sum.wrapping_add(h.finish());
        n += 1;
        if n > most {
            return None;
        }
        if m.is_dir() {
            for e in std::fs::read_dir(&p).ok()? {
                todo.push(e.ok()?.path());
            }
        }
    }
    Some((n, sum))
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
