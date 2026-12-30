//! Whether a partition bko-holt recognises nothing on holds anything
//! (docs/design/bko-backup.md, Run step 4): one whose first 4 MiB are all
//! zeros was never formatted, or was wiped since, and is only said.  Every
//! format keeps its header, superblock or label there, but for those that
//! keep it at the partition's end (some md arrays, GELI, two of a ZFS
//! pool's four labels), which bko-holt looks for itself.

use super::coverage;
use bko_holt::json::Value;
use std::fs::File;
use std::io::Read;
use std::path::Path;

/// How much of a partition's start is read: what `bko-holt load` zeroes of
/// one it leaves empty.
pub const HEAD: u64 = 4 << 20;

/// Whether the first `HEAD` bytes of DEV are zeros (all of a smaller one).
/// No for one that has no bytes or can't be read.
pub fn zeros(dev: &Path) -> bool {
    let mut head = Vec::new();
    let read = File::open(dev).and_then(|f| f.take(HEAD).read_to_end(&mut head));
    read.is_ok_and(|len| len > 0) && head.iter().all(|byte| *byte == 0)
}

/// The key that `marked` adds, which no backup keeps.
pub(super) const MARK: &str = "blank";

/// LAYOUT with a list `blank` for `coverage` to read: the kernel names of
/// the devices that ZEROS, told a device's path, finds empty.  It is asked
/// only of those nothing is recognised on and nothing uses.
pub fn marked(mut layout: Value, zeros: &mut dyn FnMut(&str) -> bool) -> Value {
    let mut blank = coverage::devices(&layout);
    blank.retain(|d| {
        let unknown = d.unknown.is_some() && !d.mounted && d.holders.is_empty();
        unknown && d.path.as_deref().is_some_and(&mut *zeros)
    });
    let names = blank.into_iter().map(|d| Value::Str(d.name)).collect();
    layout.put(MARK, Value::Arr(names));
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
