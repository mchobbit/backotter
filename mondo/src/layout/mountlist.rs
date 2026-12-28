//! `mountlist.txt`: device, mount point, format, size, id.

use super::NotUnderstood;
use super::tables::{ROWS_MAX, bad, lines, mount_point};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MountRow {
    pub device: String,
    /// Unescaped; `lvm`, `raid`, `swap`, `image` and `none` as they are.
    pub mount: String,
    /// The mount point in the file, where `fs::put_right` found that to be
    /// another device's.
    pub listed: Option<String>,
    pub format: String,
    pub size: RowSize,
    /// A UUID, a PV's id or a label: which, only fstab says.
    pub id: Option<String>,
    pub line: u32,
    /// The line, if nothing can be made from this row.  The row is only kept
    /// to tell what was there, so that the refusal can name RAID or ZFS, and
    /// not the line.
    pub odd: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowSize {
    Kib(u64),
    Lvm,
    Raid,
    /// `-1`, Mindi's own sign that it found none: for an array, that its
    /// partitions aren't of RAID's type; for any other device, that fdisk
    /// isn't installed or the disk isn't there.  `refuse::no_size` tells which.
    Unknown,
}

impl MountRow {
    /// Whether Mindi took the size as that of a swap: one that isn't in use
    /// gets a made-up one.
    pub(super) fn swap_size(&self) -> bool {
        // It went by the mount point it wrote, right or not.
        self.listed.as_ref().unwrap_or(&self.mount) == "swap"
    }

    /// What is said of an odd one for which there is nothing better to say.
    pub(super) fn not_understood(&self) -> NotUnderstood {
        bad(WHAT, self.line, self.odd.as_deref().unwrap_or_default())
    }
}

/// The first row that nothing can be made from, if ROWS have one.
pub(super) fn odd(rows: &[MountRow]) -> Option<&MountRow> {
    rows.iter().find(|r| r.odd.is_some())
}

pub(super) const WHAT: &str = "mountlist.txt";

/// # Errors
///
/// A line that isn't a row.
pub fn parse(text: &[u8]) -> Result<Vec<MountRow>, NotUnderstood> {
    // autorewritten
    let mut rows = Vec::new();
    let mut lines = lines(WHAT, text);
    while let Some(first) = lines.next() {
        let (n, line) = first?;
        // A RAID member's row ends in spaces, and so does one without an id.
        let mut words: Vec<_> = line.split_ascii_whitespace().collect();
        if words.is_empty() {
            continue;
        }
        let repeated = undo_printf(&mut words, &mut lines)?;
        let row = row(&words, n).filter(|_| rows.len() < ROWS_MAX);
        let mut row = row.ok_or_else(|| bad(WHAT, n, line))?;
        // Of a btrfs all is there, with the size and the id: one file system,
        // however often fstab mounts it.
        let whole = !repeated || row.format == "btrfs" && row.id.is_some();
        if !whole || row.size == RowSize::Unknown {
            row.odd = Some(line.into());
        }
        rows.push(row);
    }
    Ok(rows)
}

/// Makes WORDS, the first line of a row, the whole row with its format once.
/// What is missing comes from LINES.  Returns whether the format was repeated.
///
/// Where fstab has a device N times, as with N subvolumes of a btrfs, Mindi
/// takes the format from each of these lines.  Its `printf` has five places,
/// so the rest goes on the next line, and it does all of that N times.
fn undo_printf<'a>(
    words: &mut Vec<&'a str>,
    lines: &mut impl Iterator<Item = Result<(u32, &'a str), NotUnderstood>>,
) -> Result<bool, NotUnderstood> {
    // autorewritten
    let format = match words.get(2) {
        // `lvm` and `raid` aren't from fstab, and are sizes as well.
        None | Some(&("lvm" | "raid")) => return Ok(false),
        Some(&format) => format,
    };
    let mut formats = 0;
    for read in 1.. {
        let unseen = words[2 + formats..].iter();
        formats += unseen.take_while(|w| **w == format).count();
        // The count is right once another word follows.
        let counted = words.len() > 2 + formats;
        // The others are the device, the mount point, the size and the id.  An
        // empty id has a place too, so it's the places that tell, not the words.
        let printed = read * 5 >= 4 + formats;
        if formats == 1 || counted && printed {
            break;
        }
        let Some(next) = lines.next() else { break };
        words.extend(next?.1.split_ascii_whitespace());
    }
    words.drain(3..2 + formats);
    Ok(formats > 1)
}

fn row(words: &[&str], line: u32) -> Option<MountRow> {
    // autoreviewed: original kept
    let (device, mount, format, size, id) = match *words {
        [d, m, f, s] => (d, m, f, s, None),
        [d, m, f, s, id] => (d, m, f, s, Some(id.into())),
        _ => return None,
    };
    // `/dev/vda1`, `/dev/mapper/vg-root`: Mindi has followed every link.
    let path = device.strip_prefix("/dev/")?;
    if path.split('/').any(|p| matches!(p, "" | "." | "..")) {
        return None;
    }
    let mount = match mount {
        // `none` is from the line of a swap that isn't this device.
        "lvm" | "raid" | "swap" | "image" | "none" => mount.into(),
        _ => mount_point(mount)?,
    };
    let size = match size {
        "lvm" => RowSize::Lvm,
        "raid" => RowSize::Raid,
        "-1" => RowSize::Unknown,
        _ if size.bytes().all(|b| b.is_ascii_digit()) => RowSize::Kib(size.parse().ok()?),
        _ => return None,
    };
    Some(MountRow {
        device: device.into(),
        mount,
        listed: None,
        format: format.into(),
        size,
        id,
        line,
        odd: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const RLVM: &[u8] =
        include_bytes!("../../tests/fixtures/layout/rlvm/records/tmp/mountlist.txt");

    fn one(row: &str) -> MountRow {
        let rows = parse(row.as_bytes());
        rows.unwrap_or_else(|e| panic!("{row}: {e:?}")).remove(0)
    }

    #[test]
    fn the_real_rows() {
        // autoreviewed: original kept
        let rows = parse(RLVM).unwrap();
        let of = |r: &MountRow| {
            let id = r.id.clone().unwrap();
            (
                r.device.clone(),
                r.mount.clone(),
                r.format.clone(),
                r.size,
                id,
            )
        };
        let row = |d: &str, m: &str, f: &str, s, id: &str| {
            (d.to_owned(), m.to_owned(), f.to_owned(), s, id.to_owned())
        };
        let (root, swap) = (
            "ed2eba30-f65c-4d0c-a038-a32055e08142",
            "b045d99f-7cde-44c8-a429-cfdb710efa38",
        );
        let (pv, boot) = (
            "Opv0gf-8lPn-3dRy-HpWI-y9p3-oQj1-dNIkb9",
            "b9bbcd69-0048-4f7c-88f7-078ffceaf78e",
        );
        assert_eq!(
            rows.iter().map(of).collect::<Vec<_>>(),
            [
                row("/dev/vda3", "lvm", "lvm", RowSize::Kib(15_725_568), pv),
                row(
                    "/dev/mapper/rl_rocky10--lvm-root",
                    "/",
                    "xfs",
                    RowSize::Lvm,
                    root
                ),
                row("/dev/vda2", "/boot", "xfs", RowSize::Kib(1_048_576), boot),
                row(
                    "/dev/mapper/rl_rocky10--lvm-swap",
                    "swap",
                    "swap",
                    RowSize::Lvm,
                    swap
                ),
            ]
        );
        assert_eq!(rows[3].line, 4);
    }

    #[test]
    fn rows_mindi_can_write() {
        // autoreviewed: original kept
        // As its source prints them: `gaps.md` and `mondo.md` of the trial.
        let r = one("/dev/sdz8 raid raid 1048576 12341234-aaaa-bbbb-cccc-1234567890ab \n");
        assert_eq!((&r.mount[..], &r.format[..]), ("raid", "raid"));
        assert_eq!(one("/dev/sdy8 raid raid 1048576  \n").id, None);
        assert_eq!(one("/dev/md1 raid raid raid\n").size, RowSize::Raid);
        assert_eq!(one("/dev/sdz5 /srv ext4 1048576 home").id.unwrap(), "home");
        assert_eq!(one("/dev/sda7 image 13.1G 8 x").mount, "image");
        assert_eq!(one("/dev/mapper/vg-data none ext4 lvm x").mount, "none");
        assert_eq!(
            one("/dev/vda4 /mnt/my\\040disk/ xfs 8").mount,
            "/mnt/my disk"
        );
        assert_eq!(parse(b"").unwrap(), []);
        assert_eq!(parse(b"\r\n\n").unwrap(), []);
    }

    #[test]
    fn a_device_that_fstab_has_more_than_once() {
        // autoreviewed: original kept
        // `printf '%s %s %s %s %s\n'` with too many words, for N subvolumes.
        let printed = |n: usize| {
            let mut words = vec!["/dev/vda3", "/"];
            words.extend(vec!["btrfs"; n]);
            words.extend(["13630464", "3e6b"]);
            let mut text = String::new();
            for l in words.chunks(5) {
                let mut l = l.to_vec();
                l.resize(5, "");
                text += &l.join(" ");
                text.push('\n');
            }
            text.repeat(n)
        };
        assert_eq!(
            printed(2),
            "/dev/vda3 / btrfs btrfs 13630464\n3e6b    \n".repeat(2)
        );
        for n in 2..12 {
            let text = format!("{}/dev/vda1 /boot ext4 5 x\n", printed(n));
            let rows = parse(text.as_bytes()).unwrap();
            assert_eq!(rows.len(), n + 1, "{text}");
            for r in &rows[..n] {
                assert_eq!((&r.mount[..], &r.format[..]), ("/", "btrfs"));
                assert_eq!(r.size, RowSize::Kib(13_630_464));
                assert_eq!(r.id.as_deref(), Some("3e6b"));
                assert_eq!(r.odd, None);
            }
            assert_eq!((&rows[n].mount[..], &rows[n].odd), ("/boot", &None));
        }
        // Of no other type: for them Mindi prints one.
        let text = "/dev/vda3 / ext4 ext4 13630464\n3e6b    \n".repeat(2);
        assert!(parse(text.as_bytes()).is_ok_and(|r| odd(&r).is_some()));
        // Cut off in the middle.
        for text in [
            "/dev/vda3 / btrfs btrfs 5",
            "/dev/vda3 / btrfs btrfs btrfs",
            "/dev/vda3 / btrfs btrfs",
        ] {
            let rows = parse(text.as_bytes());
            assert!(rows.is_ok_and(|r| odd(&r).is_some()) || parse(text.as_bytes()).is_err());
        }
    }

    #[test]
    fn a_row_without_a_size() {
        let r = one("/dev/md0 lvm lvm -1 bkoLVM-0000-0000-0000-0000-0000-000001\n");
        assert_eq!((r.size, r.odd.is_some()), (RowSize::Unknown, true));
        assert_eq!(odd(&[one("/dev/vda1 / ext4 5 x")]), None);
    }

    /// See tests/fixtures/mondo-test/README.
    #[test]
    fn the_samples_of_mondos_own_tests() {
        // autoreviewed: original kept
        let simple = include_bytes!("../../tests/fixtures/mondo-test/mountlist-simple.txt");
        let md = include_bytes!("../../tests/fixtures/mondo-test/mountlist-md.txt");
        let mpath = include_bytes!("../../tests/fixtures/mondo-test/mountlist-mpath.txt");
        let count = |t: &[u8]| {
            let rows = parse(t).unwrap();
            assert_eq!(odd(&rows), None);
            let of = |f: &str| rows.iter().filter(|r| r.format == f).count();
            (rows.len(), of("lvm"), of("raid"))
        };
        assert_eq!(count(simple), (5, 0, 0));
        assert_eq!(count(md), (14, 1, 4));
        assert_eq!(count(mpath), (41, 29, 0));
        // The last column can be a label, too.
        let rows = parse(mpath).unwrap();
        let boot = rows.iter().find(|r| r.mount == "/boot").unwrap();
        assert_eq!(boot.id.as_deref(), Some("/boot"));
    }

    #[test]
    fn what_is_not_a_row_is_shown() {
        // autoreviewed: original kept
        for bad in [
            "/dev/vda1",
            "/dev/vda1 / ext4",
            "vda1 / ext4 5 x",
            "/dev/../etc/passwd / ext4 5 x",
            "/dev/ / ext4 5 x",
            "/dev/vda1 boot ext4 5 x",
            "/dev/vda1 /a/../b ext4 5 x",
            "/dev/vda1 /a\\012b ext4 5 x",
            "/dev/vda1 / ext4 -2 x",
            "/dev/vda1 / ext4 +5 x",
            "/dev/vda1 / ext4 5K x",
            "/dev/vda1 / ext4 99999999999999999999 x",
            // blkid's whole line, where a file system has no UUID.
            "/dev/sdz7 /opt xfs 1048576 /dev/sdz7: PARTUUID=\"cccccccc-07\"",
            "/dev/vda1 / ext4 5 \u{1b}[2J",
            "/dev/vda1 / ext4 5 x\0",
        ] {
            let text = format!("/dev/vda9 /ok xfs 1\n{bad}\n");
            let e = parse(text.as_bytes()).unwrap_err();
            assert_eq!((&e.what[..], e.line), ("mountlist.txt", 2), "{bad:?}");
            assert_eq!(e.text, bad);
        }
        assert_eq!(parse(b"/dev/vda1 / ext4 5 \xff").unwrap_err().line, 1);
        let many = "/dev/vda1 / ext4 5\n".repeat(ROWS_MAX + 1);
        assert_eq!(parse(many.as_bytes()).unwrap_err().line, 4097);
    }
}
