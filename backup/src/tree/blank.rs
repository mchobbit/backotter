//! Whether a partition bko-holt recognises nothing on holds anything
//! (docs/design/bko-backup.md, Run step 4): one whose first 4 MiB are all
//! zeros was never formatted, or was wiped since, and is only said.  Every
//! format keeps its header, superblock or label there, but for those that
//! keep it at the partition's end (some md arrays, GELI, two of a ZFS
//! pool's four labels), which bko-holt looks for itself.

use super::coverage;
use bko_holt::json::Value;
use std::io::Read;
use std::path::Path;

/// How much of a partition's start is read: what `bko-holt load` zeroes of
/// one it leaves empty.
pub const HEAD: u64 = 4 << 20;

/// Whether the first `HEAD` bytes of DEV are zeros (all of a smaller one).
/// One that can't be read isn't said to be.
pub fn zeros(dev: &Path) -> bool {
    let mut b = Vec::new();
    std::fs::File::open(dev).is_ok_and(|f| f.take(HEAD).read_to_end(&mut b).is_ok())
        && !b.is_empty()
        && b.iter().all(|x| *x == 0)
}

/// The key that `marked` adds, which no backup keeps.
pub(super) const MARK: &str = "blank";

/// LAYOUT with a list `blank` for `coverage` to read: the kernel names of
/// the devices nothing is recognised on that ZEROS, told a device's path,
/// finds empty.
pub fn marked(mut layout: Value, zeros: &mut dyn FnMut(&str) -> bool) -> Value {
    let blank: Vec<Value> = coverage::devices(&layout)
        .into_iter()
        .filter(|d| d.unknown.is_some() && !d.mounted && d.holders.is_empty())
        .filter(|d| d.path.as_deref().is_some_and(&mut *zeros))
        .map(|d| Value::Str(d.name))
        .collect();
    layout.put(MARK, Value::Arr(blank));
    layout
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn heads() {
        let t = bko_holt::testutil::TempDir::new("bkob-blank");
        let p = t.path().join("dev");
        let head = usize::try_from(HEAD).unwrap();
        let with = |len: usize, at: Option<usize>| {
            let mut b = vec![0u8; len];
            if let Some(at) = at {
                b[at] = 1;
            }
            std::fs::write(&p, b).unwrap();
            zeros(&p)
        };
        assert!(with(head + 4096, None) && with(512, None));
        // Data past the head: a wiped one's old files.
        assert!(with(head + 4096, Some(head)));
        assert!(!with(head + 4096, Some(head - 1)) && !with(512, Some(0)));
        assert!(!with(0, None) && !zeros(&t.path().join("none")));
    }
}
