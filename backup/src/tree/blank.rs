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
    use bko_holt::testutil::TempDir;

    const MIB_4: usize = 4_194_304;

    /// The first 4 MiB count, and no byte after them.
    #[test]
    fn heads() {
        // autorewritten
        let t = TempDir::new("bkob-blank");
        let dev = t.path().join("dev");
        let is = |len: usize, one_at: Option<usize>, byte: u8| {
            let mut bytes = vec![0; len];
            if let Some(at) = one_at {
                bytes[at] = byte;
            }
            std::fs::write(&dev, bytes).unwrap();
            zeros(&dev)
        };
        // How many bytes it has, and which of them is no zero.
        for (len, one_at, blank) in [
            (MIB_4 + 4096, None, true),
            (MIB_4, None, true),
            (512, None, true),
            // Data past the head: a wiped one's old files.
            (MIB_4 + 4096, Some(MIB_4), true),
            (MIB_4 + 4096, Some(MIB_4 - 1), false),
            (MIB_4, Some(0), false),
            (512, Some(511), false),
            (0, None, false),
        ] {
            for byte in [1, 0x80] {
                assert_eq!(is(len, one_at, byte), blank, "{len} {one_at:?} {byte}");
            }
        }
        assert!(!zeros(&t.path().join("none")) && !zeros(t.path()));
    }

    /// Only a device with nothing recognised on it, which nothing uses and
    /// which has a path, is asked about, once, in the layout's order; an
    /// earlier list goes.
    #[test]
    fn the_marked_ones() {
        // autorewritten
        let part = |name: &str, more: &str| {
            format!(
                r#"{{"name": "{name}", "path": "/dev/{name}", "type": "0x83", "content": null{more}}}"#
            )
        };
        let parts = [
            part("b", ""),
            part("a", ""),
            part("full", ""),
            part("mounted", r#", "mounted_at": ["/x"]"#),
            part("held", r#", "holders": ["dm-0"]"#),
            part("ext4", "").replace("null", r#"{"type": "ext4"}"#),
            part("pathless", "").replace("path\"", "x\""),
        ];
        let layout = format!(
            r#"{{"blank": ["old"], "storage": {{"disks": [{{"name": "sda", "partition_table": {{"type": "dos"}}, "partitions": [{}]}}]}}}}"#,
            parts.join(",")
        );
        let layout = bko_holt::json::parse(&layout).unwrap();
        let mut asked = Vec::new();
        let got = marked(layout.clone(), &mut |dev| {
            asked.push(dev.to_string());
            dev != "/dev/full"
        });
        assert_eq!(asked, ["/dev/b", "/dev/a", "/dev/full"]);
        let mut want = layout.clone();
        want.put("blank", vec![Value::from("b"), Value::from("a")]);
        assert_eq!(got, want);
        want.put("blank", Value::Arr(Vec::new()));
        assert_eq!(marked(layout, &mut |_| false), want);
    }
}
