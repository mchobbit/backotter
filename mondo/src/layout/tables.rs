//! The tables of a system: fstab and its like, and what the log has of
//! `mount`, `df` and `/proc`.

use super::NotUnderstood;

/// Rows of a mountlist, an fstab, or any other table: some are compared with
/// each other, row by row.
pub(super) const ROWS_MAX: usize = 4096;

/// ROWS, if they aren't too many.
fn few<T>(what: &str, rows: Vec<T>) -> Result<Vec<T>, NotUnderstood> {
    if rows.len() > ROWS_MAX {
        return Err(bad(what, 0, format!("it has more than {ROWS_MAX} rows")));
    }
    Ok(rows)
}

/// Unescaped.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FstabLine {
    pub spec: String,
    /// `none` or `swap`, or a path without slashes it doesn't need.
    pub file: String,
    pub fstype: String,
    pub options: String,
    pub freq: u32,
    pub passno: u32,
    pub line: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mounted {
    pub source: String,
    pub target: String,
    pub fstype: String,
    pub options: String,
}

/// `df`, in KiB.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DfRow {
    pub device: String,
    /// The file system: `ext4`.
    pub kind: String,
    pub target: String,
    pub total: u64,
    pub used: u64,
    pub available: u64,
}

/// `df -i`: a device, all its inodes and those in use, where these are known.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InodeRow {
    pub device: String,
    pub target: String,
    pub all: u64,
    pub used: Option<u64>,
}

/// `/proc/swaps`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Swap {
    pub path: String,
    /// `partition` or `file`.
    pub kind: String,
    pub kib: u64,
}

/// `BOOTLOADER.MBR`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Mbr {
    /// Bytes 440 to 443, the lowest first.
    pub signature: u32,
    /// Byte 0x5c on: the sector GRUB's core starts at.  Only with `grub`.
    pub core_sector: u64,
    /// `GRUB` is in it.
    pub grub: bool,
}

/// Line N of WHAT, which isn't as it should be.
pub(super) fn bad(what: &str, n: u32, line: impl AsRef<[u8]>) -> NotUnderstood {
    // Enough to find it by; a hostile line can have megabytes.
    let line = line.as_ref();
    let start = &line[..line.len().min(200)];
    NotUnderstood {
        what: what.into(),
        line: n,
        text: String::from_utf8_lossy(start).into_owned(),
    }
}

/// Whether TEXT has nothing in it that could do harm later: every string of
/// a layout may be printed, or be an argument.
pub(super) fn plain(text: &str) -> bool {
    !text.contains(|c: char| c.is_control() && c != '\t')
}

/// The lines of TEXT, numbered from 1.
pub(super) fn lines<'a>(
    what: &'a str,
    text: &'a [u8],
) -> impl Iterator<Item = Result<(u32, &'a str), NotUnderstood>> {
    numbered(text).map(move |(n, line)| Ok((n, checked(what, n, line)?)))
}

/// As `lines`, but trimmed, and without blank ones and comments.  A comment
/// can have any bytes: people write their names there.
pub(super) fn rows<'a>(
    what: &'a str,
    text: &'a [u8],
) -> impl Iterator<Item = Result<(u32, &'a str), NotUnderstood>> {
    let of_use = |line: &[u8]| !matches!(line.trim_ascii_start().first(), None | Some(b'#'));
    numbered(text)
        .filter(move |(_, line)| of_use(line))
        .map(move |(n, line)| Ok((n, checked(what, n, line)?.trim_ascii())))
}

/// Line N of WHAT as text, if it is `plain`.
// Every line of every table goes through it.
#[inline]
fn checked<'a>(what: &str, n: u32, line: &'a [u8]) -> Result<&'a str, NotUnderstood> {
    match std::str::from_utf8(line) {
        Ok(text) if plain(text) => Ok(text),
        _ => Err(bad(what, n, line)),
    }
}

/// The lines of TEXT as they are, without their ends (`\n` or `\r\n`).
fn numbered(text: &[u8]) -> impl Iterator<Item = (u32, &[u8])> {
    let text = text.strip_suffix(b"\n").unwrap_or(text);
    // `split` would find a line in an empty text too.
    let text = Some(text).filter(|t| !t.is_empty());
    let lines = text.into_iter().flat_map(|t| t.split(|&b| b == b'\n'));
    (1..).zip(lines.map(|l| l.strip_suffix(b"\r").unwrap_or(l)))
}

/// Whether a file system of KIND from SOURCE is a share of another machine's:
/// by its kind, or by a source like `box:/srv` or `//box/srv`.
pub(super) fn share(source: &str, kind: &str) -> bool {
    // autorewritten
    #[rustfmt::skip]
    const KINDS: [&str; 34] = [
        "9p", "afp", "afs", "beegfs", "boostfs", "ceph", "ceph-fuse", "cephfs", "cifs", "coda",
        "curlftpfs", "davfs", "gcsfuse", "glusterfs", "gpfs", "lustre", "mvfs", "ncp", "ncpfs",
        "nfs", "nfs3", "nfs4", "orangefs", "pvfs2", "rclone", "s3fs", "smb3", "smbfs", "smbnetfs",
        "sshfs", "vboxsf", "virtiofs", "vmhgfs", "vmhgfs-fuse",
    ];
    let by_kind = KINDS.contains(&kind.strip_prefix("fuse.").unwrap_or(kind));
    let by_source = if source.starts_with('/') {
        source.starts_with("//")
    } else {
        source.contains(":/")
    };
    by_kind || by_source
}

/// TEXT without the octal escapes of the kernel and fstab (`\040`).  `None`
/// if what comes out isn't text.
pub(super) fn unescape(text: &str) -> Option<String> {
    // autorewritten
    let mut out = Vec::with_capacity(text.len());
    let mut rest = text.as_bytes();
    while let [first, after @ ..] = rest {
        match (first, after) {
            // `\377` is the last that is a byte.
            (b'\\', [x @ b'0'..=b'3', y @ b'0'..=b'7', z @ b'0'..=b'7', more @ ..]) => {
                out.push((x - b'0') * 64 + (y - b'0') * 8 + (z - b'0'));
                rest = more;
            }
            _ => {
                out.push(*first);
                rest = after;
            }
        }
    }
    String::from_utf8(out).ok().filter(|text| plain(text))
}

/// A mount point, escaped as in fstab, without a slash at its end or doubled
/// ones: `/boot/` and `/boot` are one place.  `None` if it isn't absolute or
/// has a `..`.
pub(super) fn mount_point(text: &str) -> Option<String> {
    // autorewritten
    let path = unescape(text)?;
    let mut out = String::new();
    for part in path.strip_prefix('/')?.split('/') {
        match part {
            "" | "." => {}
            ".." => return None,
            _ => {
                out.push('/');
                out.push_str(part);
            }
        }
    }
    if out.is_empty() {
        out.push('/');
    }
    Some(out)
}

/// # Errors
///
/// As every parser here: a line that isn't understood.
pub fn fstab(text: &[u8]) -> Result<Vec<FstabLine>, NotUnderstood> {
    // autorewritten
    const WHAT: &str = "/etc/fstab";
    let mut out = Vec::new();
    for row in rows(WHAT, text) {
        let (n, line) = row?;
        match fstab_line(n, line) {
            Some(entry) if out.len() < ROWS_MAX => out.push(entry),
            _ => return Err(bad(WHAT, n, line)),
        }
    }
    Ok(out)
}

/// `SPEC FILE FSTYPE [OPTIONS [FREQ [PASSNO [# COMMENT]]]]`, line N.
fn fstab_line(n: u32, line: &str) -> Option<FstabLine> {
    // autorewritten
    let mut words = line.split_ascii_whitespace();
    let (spec, file, fstype) = (words.next()?, words.next()?, words.next()?);
    let options = words.next().unwrap_or("defaults");
    let freq = words.next().unwrap_or("0").parse().ok()?;
    let passno = words.next().unwrap_or("0").parse().ok()?;
    // mount ignores what comes after; only a comment is no mistake.
    if words.next().is_some_and(|w| !w.starts_with('#')) {
        return None;
    }
    let file = match file {
        "none" | "swap" => file.into(),
        // Nothing reads the mount point of swap.
        _ if fstype == "swap" && !file.starts_with('/') => "none".into(),
        _ => mount_point(file)?,
    };
    Some(FstabLine {
        spec: unescape(spec)?,
        file,
        fstype: fstype.into(),
        options: options.into(),
        freq,
        passno,
        line: n,
    })
}

/// The names of its containers.
///
/// # Errors
///
/// As `fstab`.
pub fn crypttab(text: &[u8]) -> Result<Vec<String>, NotUnderstood> {
    let mut out = Vec::new();
    for row in rows("/etc/crypttab", text) {
        let (_, line) = row?;
        let name = line.split_ascii_whitespace().next();
        out.push(name.unwrap_or_default().into());
    }
    Ok(out)
}

/// The arrays in mdadm.conf.
///
/// # Errors
///
/// As `fstab`.
pub fn mdadm(text: &[u8]) -> Result<Vec<String>, NotUnderstood> {
    // autorewritten
    let mut out = Vec::new();
    for row in rows("mdadm.conf", text) {
        let (_, line) = row?;
        let mut words = line.split_ascii_whitespace();
        let key = words.next().unwrap_or_default().to_ascii_lowercase();
        // mdadm itself takes any three letters or more of a keyword.
        if key.len() >= 3 && "array".starts_with(&key) {
            out.push(words.next().unwrap_or_default().into());
        }
    }
    Ok(out)
}

/// The lines of `/etc/raidtab` that aren't comments.
///
/// # Errors
///
/// As `fstab`.
pub fn raidtab(text: &[u8]) -> Result<Vec<String>, NotUnderstood> {
    rows("/etc/raidtab", text)
        .map(|row| row.map(|(_, line)| line.into()))
        .collect()
}

/// The arrays in `/proc/mdstat`.
///
/// # Errors
///
/// As `fstab`.
pub fn mdstat(text: &[u8]) -> Result<Vec<String>, NotUnderstood> {
    // autorewritten
    const WHAT: &str = "the log's mdstat section";
    let mut out = Vec::new();
    for row in lines(WHAT, text) {
        let (n, line) = row?;
        // An array's own lines are indented.
        if line.starts_with([' ', '\t']) || line.trim().is_empty() {
            continue;
        }
        match line.split_once(':').map(|(key, _)| key.trim_end()) {
            Some("Personalities" | "unused devices") => {}
            Some(name) if name.starts_with("md") => out.push(name.into()),
            _ => return Err(bad(WHAT, n, line)),
        }
    }
    few(WHAT, out)
}

/// # Errors
///
/// As `fstab`.
pub fn mounts(text: &[u8]) -> Result<Vec<Mounted>, NotUnderstood> {
    const WHAT: &str = "the log's mount section";
    let mut out = Vec::new();
    for row in lines(WHAT, text) {
        let (n, line) = row?;
        out.push(mounted(line).ok_or_else(|| bad(WHAT, n, line))?);
    }
    few(WHAT, out)
}

/// `SPEC on DIR type TYPE (OPTIONS)`.  DIR can have any of these words in it,
/// so the end is taken off from the right, and SPEC goes up to the first
/// ` on /`: no name of a device has that.
fn mounted(line: &str) -> Option<Mounted> {
    // autorewritten
    let (rest, options) = line.strip_suffix(')')?.rsplit_once(" (")?;
    let (rest, fstype) = rest.rsplit_once(" type ")?;
    let (source, _) = rest.split_once(" on /")?;
    let target = &rest[source.len() + " on ".len()..];
    if source.is_empty() || fstype.is_empty() || fstype.contains([' ', '\t']) {
        return None;
    }
    Some(Mounted {
        source: source.into(),
        target: target.into(),
        fstype: fstype.into(),
        options: options.into(),
    })
}

/// The numbers of a row of `df`: all, used, available, and the percentage;
/// `None` is a `-`.
type Numbers = [Option<u64>; 4];

/// A row of `df`: what is before its numbers, the numbers, and the mount
/// point.  Both ends can have spaces.  The numbers are the first four
/// words in a row that are some, the last with a `%`, and have a path after
/// them.
fn df_row(line: &str) -> Option<(&str, Numbers, &str)> {
    // autorewritten
    // Each word, and where it starts.
    let mut words = Vec::new();
    let mut at = 0;
    // `[' ']` is quicker than `' '`, whose search takes long to start: words are short.
    for word in line.split([' ']) {
        if !word.is_empty() {
            words.push((at, word));
        }
        at += word.len() + 1;
    }
    let number = |word: &str, unit: &str| match word {
        "-" => Some(None),
        _ => word.strip_suffix(unit)?.parse().ok().map(Some),
    };
    // The first word is the device's.
    words.windows(5).skip(1).find_map(|five| {
        let &[(start, all), (_, used), (_, free), (_, percent), (end, _)] = five else {
            return None;
        };
        let numbers = [
            number(all, "")?,
            number(used, "")?,
            number(free, "")?,
            number(percent, "%")?,
        ];
        let (head, target) = (line[..start].trim_end(), &line[end..]);
        target.starts_with('/').then_some((head, numbers, target))
    })
}

/// The rows of either `df`, as F takes them: `None` is an error, `Some(None)`
/// a row to leave out.  The header is in the language of whoever made the
/// backup, so it is told by not being a row; HEADER looks for what it has in
/// any language.
fn df_rows<T>(
    what: &str,
    text: &[u8],
    header: impl Fn(&str) -> bool,
    f: impl Fn(&str, Numbers, &str) -> Option<Option<T>>,
) -> Result<Vec<T>, NotUnderstood> {
    // autorewritten
    // What it couldn't look at (a FUSE mount of a user's).
    let complaint = |line: &str| line.starts_with("df: ");
    let mut rows = lines(what, text).filter(|row| !matches!(row, Ok((_, line)) if complaint(line)));
    if let Some(first) = rows.next() {
        let (n, line) = first?;
        if df_row(line).is_some() || !header(line) {
            return Err(bad(what, n, line));
        }
    }
    let mut out = Vec::new();
    for row in rows {
        let (n, line) = row?;
        let row = df_row(line).and_then(|(head, numbers, target)| f(head, numbers, target));
        out.extend(row.ok_or_else(|| bad(what, n, line))?);
    }
    few(what, out)
}

/// Whether the numbers of a row of `df` go together: what is used is PERCENT
/// of it and what is available, rounded up.  EXACT: nothing is kept from the
/// users, so the two are the whole, but for so many KiB.
fn adds_up([total, used, available, percent]: [u64; 4], exact: Option<u64>) -> bool {
    // autorewritten
    let both = used.saturating_add(available);
    // Of nothing, 0 % is used.
    let whole = both.max(1);
    let hundredfold = used.saturating_mul(100);
    let rounded = hundredfold.div_ceil(whole);
    // `df` counts in the file system's own blocks, which are whole KiB everywhere but in
    // a FAT.  The one of the uutils works with fractions, and can round a whole number up.
    let percent_fits = match exact {
        Some(1) => percent.abs_diff(rounded) <= 1,
        _ => percent == rounded || percent == rounded + 1 && hundredfold % whole == 0,
    };
    let total_fits = match exact {
        Some(off) => both.abs_diff(total) <= off,
        None => both <= total,
    };
    percent_fits && total_fits
}

/// Rows without numbers aren't in it (`-`, as systemd's automounts), nor those
/// whose numbers contradict each other: one of them is damaged.  A variable such
/// as `BLOCK_SIZE` makes `df` count in other units than KiB, which the header
/// shows: that isn't read.
///
/// # Errors
///
/// As `fstab`.
pub fn df(text: &[u8]) -> Result<Vec<DfRow>, NotUnderstood> {
    // autorewritten
    let what = "the log's df section";
    let in_kib = |header: &str| header.contains("1K") || header.contains("1024");
    df_rows(what, text, in_kib, |head, numbers, target| {
        let (device, kind) = head.rsplit_once(' ')?;
        let [Some(total), Some(used), Some(available), Some(percent)] = numbers else {
            return Some(None);
        };
        let exact = match kind {
            "xfs" => Some(0),
            // Clusters can be of 512 bytes, and `df` rounds each number up.
            "vfat" => Some(1),
            _ => None,
        };
        let row = || DfRow {
            device: device.trim_end().into(),
            kind: kind.into(),
            target: target.into(),
            total,
            used,
            available,
        };
        Some(adds_up([total, used, available, percent], exact).then(row))
    })
}

/// Each device and all its inodes; 0 where the file system has no count.
/// Without those whose numbers contradict each other.
///
/// # Errors
///
/// As `fstab`.
pub fn df_inodes(text: &[u8]) -> Result<Vec<InodeRow>, NotUnderstood> {
    // autorewritten
    let what = "the log's df -i section";
    let any = |_: &str| true;
    df_rows(what, text, any, |device, [all, used, free, _], target| {
        let fits = |all: &u64| match (used, free) {
            (Some(used), Some(free)) => used.checked_add(free) == Some(*all),
            _ => true,
        };
        Some(all.filter(fits).map(|all| InodeRow {
            device: device.into(),
            target: target.into(),
            all,
            // Without the free ones there is nothing to check it by.
            used: free.and(used),
        }))
    })
}

/// `/proc/partitions`: names without `/dev/`, and KiB.
///
/// # Errors
///
/// As `fstab`.
pub fn partitions(text: &[u8]) -> Result<Vec<(String, u64)>, NotUnderstood> {
    let what = "the log's partitions section";
    let header = ["major", "minor", "#blocks", "name"];
    proc_rows(what, text, header, |[major, minor, kib, name]| {
        let numbered = major.parse::<u32>().is_ok() && minor.parse::<u32>().is_ok();
        let kib = kib.parse().ok()?;
        numbered.then(|| (name.into(), kib))
    })
}

/// # Errors
///
/// As `fstab`.
pub fn swaps(text: &[u8]) -> Result<Vec<Swap>, NotUnderstood> {
    // autorewritten
    let what = "the log's swaps section";
    let header = ["Filename", "Type", "Size", "Used", "Priority"];
    let all = proc_rows(what, text, header, |[path, kind, kib, _used, _priority]| {
        if !matches!(kind, "partition" | "file") {
            return None;
        }
        Some(Swap {
            path: unescape(path)?,
            kind: kind.into(),
            kib: kib.parse().ok()?,
        })
    })?;
    // The kernel has each once.
    let mut out = Vec::new();
    for swap in all {
        if !out.contains(&swap) {
            out.push(swap);
        }
    }
    Ok(out)
}

/// The rows below HEADER, as F takes their words: as many as HEADER has.
fn proc_rows<T, const N: usize>(
    what: &str,
    text: &[u8],
    header: [&str; N],
    f: impl Fn([&str; N]) -> Option<T>,
) -> Result<Vec<T>, NotUnderstood> {
    // autorewritten
    let blank = |line: &str| line.trim_ascii_start().is_empty();
    let mut rows = lines(what, text).filter(|row| !matches!(row, Ok((_, l)) if blank(l)));
    if let Some((n, first)) = rows.next().transpose()? {
        if words(first) != Some(header) {
            return Err(bad(what, n, first));
        }
    }
    let mut out = Vec::new();
    for row in rows {
        let (n, line) = row?;
        let row = words(line).and_then(&f);
        out.push(row.ok_or_else(|| bad(what, n, line))?);
    }
    few(what, out)
}

/// The words of LINE, if there are N.
fn words<const N: usize>(line: &str) -> Option<[&str; N]> {
    let mut words = line.split_ascii_whitespace();
    let mut out = [""; N];
    for word in &mut out {
        *word = words.next()?;
    }
    words.next().is_none().then_some(out)
}

/// # Errors
///
/// It is too short to be one.
pub fn mbr(bytes: &[u8]) -> Result<Mbr, NotUnderstood> {
    // autorewritten
    let signature = bytes.get(440..).and_then(<[u8]>::first_chunk);
    let core_sector = bytes.get(0x5c..).and_then(<[u8]>::first_chunk);
    let (Some(signature), Some(core_sector)) = (signature, core_sector) else {
        let text = format!("it has {} bytes", bytes.len());
        return Err(bad("BOOTLOADER.MBR", 0, text));
    };
    Ok(Mbr {
        signature: u32::from_le_bytes(*signature),
        core_sector: u64::from_le_bytes(*core_sector),
        grub: bytes.windows(4).any(|w| w == b"GRUB"),
    })
}

/// holt's own reader, to compare with.
#[cfg(test)]
#[allow(clippy::pedantic, unreachable_pub, dead_code)]
// Not this crate's file to format: `cargo fmt` would follow the path.
#[rustfmt::skip]
#[path = "../../../holt/src/mounts.rs"]
mod mounts_of_holt;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::gather::fixture;
    use crate::layout::{Found, Small};

    fn record(name: &str, path: &str) -> Vec<u8> {
        match &fixture::load(name).records[path] {
            Small::Bytes(b) => b.clone(),
            other => panic!("{path}: {other:?}"),
        }
    }

    fn section(s: &Found<Vec<u8>>) -> &[u8] {
        s.here().unwrap()
    }

    fn fault(what: &str, line: u32, text: &str) -> NotUnderstood {
        NotUnderstood {
            what: what.into(),
            line,
            text: text.into(),
        }
    }

    #[test]
    fn lines_end_as_unix_or_dos_has_it() {
        // autorewritten
        let all = |text: &str| -> Vec<_> {
            let all = lines("x", text.as_bytes()).map(|l| l.map(|(n, l)| (n, l.to_owned())));
            all.collect()
        };
        let good = |n, line: &str| Ok((n, line.to_owned()));
        assert_eq!(all(""), []);
        assert_eq!(all("\n"), []);
        assert_eq!(all("\n\n"), [good(1, ""), good(2, "")]);
        assert_eq!(all(" a \r\n#b\r"), [good(1, " a "), good(2, "#b")]);
        // What can't be read is a fault of its line only.
        assert_eq!(
            all("a\r\r\nb\tc\nd\u{85}\ne"),
            [
                Err(fault("x", 1, "a\r")),
                good(2, "b\tc"),
                Err(fault("x", 3, "d\u{85}")),
                good(4, "e"),
            ]
        );
    }

    #[test]
    fn rows_are_neither_blank_nor_comments() {
        // autorewritten
        let text = b"\n# caf\xe9 \x1b\n \t\r\n\x0c\n  a b\t\r\n\t#\n\xc2\xa0\n";
        let all: Result<Vec<_>, _> = rows("x", text).collect();
        assert_eq!(all.unwrap(), [(5, "a b"), (7, "\u{a0}")]);
        for bad in [" a\u{7} ", "\u{c} a", "\u{b}", "a\u{7f}"] {
            let text = format!("\n{bad}\nb");
            let mut all = rows("x", text.as_bytes());
            assert_eq!(all.next().unwrap().unwrap_err(), fault("x", 2, bad));
            assert_eq!(all.next().unwrap().unwrap(), (3, "b"));
            assert!(all.next().is_none());
        }
    }

    #[test]
    fn what_is_shown_of_a_line_has_a_limit() {
        assert_eq!(bad("x", 7, b"a\xff"), fault("x", 7, "a\u{fffd}"));
        let long = format!("UUID=a {}", "x".repeat(1 << 20));
        assert_eq!(fstab(long.as_bytes()).unwrap_err().text, long[..200]);
        // It can be in the middle of a character.
        let text = bad("x", 1, format!("a{}", "\u{e9}".repeat(200))).text;
        assert_eq!(text, format!("a{}\u{fffd}", "\u{e9}".repeat(99)));
    }

    #[test]
    fn a_table_has_a_limit() {
        // autorewritten
        fn check<T>(
            parse: fn(&[u8]) -> Result<Vec<T>, NotUnderstood>,
            what: &str,
            head: &str,
            row: &str,
        ) {
            // autorewritten
            let text = |n| format!("{head}{}", row.repeat(n));
            assert!(parse(text(ROWS_MAX).as_bytes()).is_ok(), "{what}");
            let many = text(ROWS_MAX + 1);
            let error = |text: &str| parse(text.as_bytes()).err().unwrap();
            assert_eq!(error(&many), fault(what, 0, "it has more than 4096 rows"));
            // Every line is read before the rows are counted.
            let line = u32::try_from(many.lines().count()).unwrap() + 1;
            assert_eq!(error(&format!("{many}\0")), fault(what, line, "\0"));
        }
        let (df_head, inodes_head) = ("Filesystem 1K\n", "Filesystem Inodes\n");
        let row = "/dev/vda1 ext4 9 5 4 56% /\n";
        let inodes_row = "/dev/vda1 9 5 4 56% /\n";
        check(mdstat, "the log's mdstat section", "", "md0 : active\n");
        check(
            mounts,
            "the log's mount section",
            "",
            "/dev/vda1 on / type ext4 (rw)\n",
        );
        check(df, "the log's df section", df_head, row);
        check(
            df_inodes,
            "the log's df -i section",
            inodes_head,
            inodes_row,
        );
        check(
            partitions,
            "the log's partitions section",
            "major minor  #blocks  name\n",
            " 8 0 5 vda\n",
        );
        // Also where all of them are one.
        check(
            swaps,
            "the log's swaps section",
            "Filename Type Size Used Priority\n",
            "/a file 5 0 -2\n",
        );

        // Rows that are left out don't count.
        let left_out = "/dev/vda1 ext4 9 5 4 99% /\n";
        let text = [df_head, &row.repeat(ROWS_MAX), left_out].concat();
        assert_eq!(df(text.as_bytes()).unwrap().len(), ROWS_MAX);

        // fstab stops at the first row too many.
        let row = "UUID=a / ext4\n";
        let full = format!("# x\n{}", row.repeat(ROWS_MAX));
        assert_eq!(
            fstab(format!("{full}\n# x\n").as_bytes()).unwrap().len(),
            ROWS_MAX
        );
        let many = format!("{full}{row}\0");
        assert_eq!(
            fstab(many.as_bytes()).unwrap_err(),
            fault("/etc/fstab", 4098, "UUID=a / ext4")
        );
        for parse in [crypttab, mdadm, raidtab] {
            let many = "ARRAY x\n".repeat(ROWS_MAX + 1);
            assert_eq!(parse(many.as_bytes()).unwrap().len(), ROWS_MAX + 1);
        }
    }

    #[test]
    fn shares_are_told_by_kind_or_source() {
        // autorewritten
        for (source, kind) in [
            ("x", "9p"),
            ("x", "nfs4"),
            ("/x", "vmhgfs-fuse"),
            ("x", "fuse.sshfs"),
            ("box:/srv", "ext4"),
            ("//box/srv", "ext4"),
            (":/x", "ext4"),
            ("LABEL=a:/", "ext4"),
        ] {
            assert!(share(source, kind), "{source} {kind}");
        }
        for (source, kind) in [
            ("/dev/sda1", "ext4"),
            ("/a:/b", "ext4"),
            ("/a//b", "ext4"),
            ("box:srv", "ext4"),
            ("x", "NFS"),
            ("x", "nfs5"),
            ("x", "fuse.fuse.sshfs"),
            ("x", "fuseblk"),
            ("", ""),
        ] {
            assert!(!share(source, kind), "{source} {kind}");
        }
    }

    #[test]
    fn escapes_are_three_octal_digits() {
        // autorewritten
        for (text, want) in [
            ("a\\040b\\011\\134", "a b\t\\"),
            ("\\303\\251", "\u{e9}"),
            // Once, from the left.
            ("\\134040", "\\040"),
            ("\\\\040", "\\ "),
            ("\\0401", " 1"),
        ] {
            assert_eq!(unescape(text).unwrap(), want, "{text}");
        }
        for same in ["", "\u{e9}", "\\400", "\\080", "\\008", "\\04", "\\"] {
            assert_eq!(unescape(same).unwrap(), same);
        }
        for bad in ["\\377", "\\303", "\\012", "\\000", "\\302\\205", "a\u{7f}"] {
            assert_eq!(unescape(bad), None, "{bad}");
        }
    }

    #[test]
    fn a_mount_point_has_one_name() {
        // autorewritten
        for (text, want) in [
            ("/", "/"),
            ("//.", "/"),
            ("/boot/", "/boot"),
            ("//srv//x/./", "/srv/x"),
            ("/a\\057b\\040c", "/a/b c"),
            ("\\057a", "/a"),
            ("/.../..a/.b", "/.../..a/.b"),
        ] {
            assert_eq!(mount_point(text).unwrap(), want, "{text}");
        }
        for bad in ["", "a", "./a", "/..", "/a/../b", "/a/\\056\\056", "/\\377"] {
            assert_eq!(mount_point(bad), None, "{bad}");
        }
    }

    #[test]
    fn fstab_reads_as_holts_does() {
        // autorewritten
        let mut texts: Vec<_> = fixture::ALL
            .iter()
            .map(|n| record(n, "etc/fstab"))
            .collect();
        let lines = [
            "UUID=a / ext4",
            "  UUID=a\t/srv  xfs   ro,noatime 1 2  ",
            "/dev/sda1 /mnt/my\\040disk ext4 defaults 0 0\r",
            "LABEL=a\\011b\\134 /x ext4 defaults 0",
            "UUID=\"a\" /y ext4 defaults 0 0",
            "//srv/x\\777 /z cifs a=\\054 0 0",
            "none /proc proc defaults 0 0",
            "/swap.img none swap sw 0 0",
            "# UUID=a / ext4",
            "",
        ];
        texts.push(lines.join("\n").into_bytes());
        for text in texts {
            let ours = fstab(&text).unwrap();
            let theirs = mounts_of_holt::parse_fstab(std::str::from_utf8(&text).unwrap());
            assert_eq!(ours.len(), theirs.len());
            for (o, t) in ours.iter().zip(theirs) {
                assert_eq!(
                    (&o.spec, &o.file, &o.fstype),
                    (&t.spec, &t.file, &t.vfstype)
                );
                assert_eq!(
                    (&o.options, o.freq, o.passno),
                    (&t.options, t.freq, t.passno)
                );
            }
        }
    }

    #[test]
    fn fstab_is_stricter_where_holt_passes_over_a_line() {
        // autorewritten
        for bad in [
            "UUID=a",
            "UUID=a /",
            "UUID=a /a/../b ext4",
            "UUID=a a/b ext4",
            "UUID=a /a\\012b ext4",
            "UUID=a\\033 /a ext4",
            "UUID=a /a\\377 ext4",
            "UUID=a / ext4 defaults 0 0 0",
            "UUID=a / ext4 defaults yes 0",
            "UUID=a / ext4 defaults 0 -1",
            "UUID=a / ext4 defaults 0 4294967296",
            // Too early for a comment.
            "UUID=a / ext4 defaults # c",
            "UUID=a /a/../b swap",
            "UUID=a / ext4\0",
        ] {
            let text = format!("# x\n{bad}\nUUID=b");
            let error = fstab(text.as_bytes()).unwrap_err();
            assert_eq!(error, fault("/etc/fstab", 2, bad));
        }
        // Without the blanks around it, if it is text.
        let error = fstab(b" UUID=a \r\n").unwrap_err();
        assert_eq!(error, fault("/etc/fstab", 1, "UUID=a"));
        let error = fstab(b" UUID=a /caf\xe9 ext4\n").unwrap_err();
        assert_eq!(error, fault("/etc/fstab", 1, " UUID=a /caf\u{fffd} ext4"));
    }

    #[test]
    fn a_line_of_fstab() {
        // autorewritten
        let one = |l: &str| fstab(l.as_bytes()).unwrap().remove(0);
        assert_eq!(
            one("\n# x\nLABEL=a\\040b /c\\040d ext4 ro\\040 +1 4294967295 # the root"),
            FstabLine {
                spec: "LABEL=a b".into(),
                file: "/c d".into(),
                fstype: "ext4".into(),
                options: "ro\\040".into(),
                freq: 1,
                passno: u32::MAX,
                line: 3,
            }
        );
        let short = one("UUID=a / ext4");
        assert_eq!(
            (&short.options[..], short.freq, short.passno),
            ("defaults", 0, 0)
        );
        assert_eq!(one("UUID=a / ext4 #").options, "#");

        for (line, file) in [
            ("UUID=a / ext4", "/"),
            ("UUID=a /boot/ ext4", "/boot"),
            ("UUID=a //srv//x/./ ext4", "/srv/x"),
            ("UUID=a none ext4", "none"),
            ("UUID=a swap ext4", "swap"),
            ("UUID=a swap swap", "swap"),
            ("UUID=a - swap", "none"),
            ("UUID=a \\377 swap", "none"),
            ("UUID=a /a/ swap", "/a"),
        ] {
            assert_eq!(one(line).file, file, "{line}");
        }
    }

    #[test]
    fn encryption_and_raid_are_seen() {
        // autorewritten
        let none = b"# <target name>\t<source device>\n\n";
        assert_eq!(crypttab(none).unwrap(), [""; 0]);
        let two = b"\n luks-1 UUID=x none\nmy\\040luks\n";
        assert_eq!(crypttab(two).unwrap(), ["luks-1", "my\\040luks"]);

        let stock = b"HOMEHOST <system>\n# ARRAY of none\nMAILADDR root\n";
        assert_eq!(mdadm(stock).unwrap(), [""; 0]);
        let some = b"ARRAY /dev/md/0 metadata=1.2\narr /dev/md1\nArra x\nARRAY\narrays x\nar x\n";
        assert_eq!(mdadm(some).unwrap(), ["/dev/md/0", "/dev/md1", "x", ""]);

        let raid = b"# x\n\n raiddev  /dev/md0 \n";
        assert_eq!(raidtab(raid).unwrap(), ["raiddev  /dev/md0"]);

        for (parse, what) in [
            (crypttab as fn(&[u8]) -> _, "/etc/crypttab"),
            (mdadm, "mdadm.conf"),
            (raidtab, "/etc/raidtab"),
        ] {
            assert_eq!(parse(b"x\n \0").unwrap_err(), fault(what, 2, " \0"));
        }
    }

    #[test]
    fn arrays_that_ran() {
        // autorewritten
        let none = b"Personalities : [raid1] [linear] \nunused devices: <none>\n";
        assert_eq!(mdstat(none).unwrap(), [""; 0]);
        let some = b"Personalities : [raid1] \nmd127 : active raid1 vdb1[1] vda1[0]\n      \
            1046528 blocks super 1.2 [2/2] [UU]\n      \n\tx\n\xc2\xa0\n\
            md_d0 : inactive sda[0](S)\nunused devices: <none>\n";
        assert_eq!(mdstat(some).unwrap(), ["md127", "md_d0"]);
        for bad in [
            "bash: no such file",
            "md0 active",
            "Personalities",
            "unused: md0",
            "      \u{7}",
        ] {
            let error = mdstat(format!("md0:\n{bad}\nx").as_bytes()).unwrap_err();
            assert_eq!(error, fault("the log's mdstat section", 2, bad));
        }
    }

    /// See tests/fixtures/mondo-test/README.
    #[test]
    fn raid_in_the_samples_of_mondos_own_tests() {
        // autorewritten
        let raid = include_bytes!("../../tests/fixtures/mondo-test/raidtab-md.txt");
        let lines = raidtab(raid).unwrap();
        let of = |l: &&String| l.starts_with("raiddev ");
        assert_eq!(
            lines.iter().filter(of).collect::<Vec<_>>(),
            ["raiddev /dev/md0", "raiddev /dev/md1"]
        );
        // A terminal's text: two commands, and what each wrote.
        let text = include_str!("../../tests/fixtures/mondo-test/mdstat.txt");
        let mut parts = text.split("# ").skip(1);
        let stat = parts.next().unwrap();
        let (command, stat) = stat.split_once('\n').unwrap();
        assert_eq!(command.trim(), "cat /proc/mdstat");
        assert_eq!(mdstat(stat.as_bytes()).unwrap(), ["md0"]);
        assert!(mdstat(parts.next().unwrap().as_bytes()).is_err());
    }

    #[test]
    fn mounts_are_split_from_the_right() {
        // autorewritten
        let log = fixture::load("rlvm").log;
        let all = mounts(section(&log.mounts)).unwrap();
        let root = all.iter().find(|m| m.target == "/").unwrap();
        assert_eq!(root.source, "/dev/mapper/rl_rocky10--lvm-root");
        assert_eq!((&root.fstype[..], &root.options[..3]), ("xfs", "rw,"));

        for (line, [source, target, fstype, options]) in [
            (
                "/dev/sdb1 on /mnt/a type b (c) on /d type vfat (rw,x=(y))",
                ["/dev/sdb1", "/mnt/a type b (c) on /d", "vfat", "rw,x=(y)"],
            ),
            (
                "//srv/my share on /mnt type cifs (rw)",
                ["//srv/my share", "/mnt", "cifs", "rw"],
            ),
            // As it is written.
            ("  on //a\\040/ type c ()", [" ", "//a\\040/", "c", ""]),
        ] {
            let want = Mounted {
                source: source.into(),
                target: target.into(),
                fstype: fstype.into(),
                options: options.into(),
            };
            assert_eq!(mounts(line.as_bytes()).unwrap(), [want]);
        }
        for bad in [
            "x",
            "",
            "a on /b type c",
            "a on /b type c (rw) ",
            "a on b type c (rw)",
            " on /b type c (rw)",
            "a on /b type  (rw)",
            "a on /b type c d (rw)",
            "a on /b type c\td (rw)",
        ] {
            let error = mounts(format!("a on /b type c (rw)\n{bad}\nz").as_bytes()).unwrap_err();
            assert_eq!(error, fault("the log's mount section", 2, bad));
        }
    }

    fn space_row(device: &str, kind: &str, target: &str, numbers: [u64; 3]) -> DfRow {
        // autorewritten
        let [total, used, available] = numbers;
        DfRow {
            device: device.into(),
            kind: kind.into(),
            target: target.into(),
            total,
            used,
            available,
        }
    }

    fn inode_row(device: &str, target: &str, all: u64, used: Option<u64>) -> InodeRow {
        InodeRow {
            device: device.into(),
            target: target.into(),
            all,
            used,
        }
    }

    #[test]
    fn df_in_a_real_log() {
        // autorewritten
        let log = fixture::load("deb").log;
        let all = df(section(&log.df)).unwrap();
        for (device, target, numbers) in [
            ("/dev/vda3", "/", [13_453_016, 1_932_948, 10_814_892]),
            ("/dev/vda1", "/boot", [964_900, 93_608, 804_940]),
        ] {
            assert!(all.contains(&space_row(device, "ext4", target, numbers)));
        }
        // `-` for every number.
        assert!(!all.iter().any(|r| r.device == "systemd-1"));
        let inodes = df_inodes(section(&log.df_inodes)).unwrap();
        for all in [("/dev/vda3", 861_568), ("/dev/vda1", 62464)] {
            let own = |i: &InodeRow| (&i.device[..], i.all) == all && i.used.is_some();
            assert!(inodes.iter().any(own), "{all:?}");
        }
    }

    #[test]
    fn df_goes_by_place() {
        // autorewritten
        let german = "df: /root/x: Keine Berechtigung\n\
                      Dateisystem Typ 1K-Blöcke Benutzt Verfügbar Verw% Eingehängt auf\n\
                      df: /run/user/1000/doc: Operation not permitted\n\
                      //srv/my share cifs 10 4 6 40% /mnt/12 3 4 5% /x\n\
                      /dev/sdb1   vfat  10 4 6 40% /mnt/my 1 2 3 4% disk \n \
                      ext4 10 4 6 40% /\n\
                      a - 1 2 ext4 10 +4 6 +40% /b\n\
                      systemd-1 autofs - - - - /c\n\
                      5 ext4 10 4 6 - /d\n";
        let numbers = [10, 4, 6];
        assert_eq!(
            df(german.as_bytes()).unwrap(),
            [
                space_row("//srv/my share", "cifs", "/mnt/12 3 4 5% /x", numbers),
                space_row("/dev/sdb1", "vfat", "/mnt/my 1 2 3 4% disk ", numbers),
                space_row("", "ext4", "/", numbers),
                space_row("a - 1 2", "ext4", "/b", numbers),
            ]
        );
        assert_eq!(df(b"").unwrap(), []);
        assert_eq!(df(b"df: x\n").unwrap(), []);

        for bad in [
            "/dev/sda1 ext4 10 4 6 40%",
            "/dev/sda1 ext4 10 4 6 40 /",
            "/dev/sda1 ext4 10 4 6 40% x",
            "/dev/sda1 ext4 10 4 -6 40% /",
            "/dev/sda1 ext4 10 4\t6 40% /",
            "/dev/sda1 ext4 99999999999999999999 4 6 40% /",
            // No kind, whatever the numbers are.
            "/dev/sda1 10 4 6 40% /",
            "/dev/sda1 - - - - /",
            "10 4 6 40% /",
            "",
            "df:x",
            "df: \u{7}",
        ] {
            let text = format!("Filesystem Type 1K-blocks\n{bad}\nx");
            let error = df(text.as_bytes()).unwrap_err();
            assert_eq!(error, fault("the log's df section", 2, bad));
        }
    }

    #[test]
    fn df_counts_in_kib_or_isnt_read() {
        // autorewritten
        // LC_ALL, BLOCK_SIZE and POSIXLY_CORRECT are root's own.
        for (header, good) in [
            ("Filesystem Type 1K-blocks", true),
            ("Sys. de fichiers Type blocs de 1K", true),
            ("Filesystem Type 1024-blocks", true),
            ("Filesystem Type 1M-blocks", false),
            ("Filesystem Type 512B-blocks", false),
            ("Filesystem Type Size", false),
            ("", false),
            // A row, so there is no header.
            ("/dev/sda1 ext4 10 4 6 40% /", false),
            ("/dev/sda1 ext4 10 4 6 40% /1K", false),
        ] {
            let text = format!("{header}\n/dev/sda1 ext4 10 4 6 40% /\n");
            let got = df(text.as_bytes()).map(|rows| rows.len());
            let want = Err(fault("the log's df section", 1, header));
            assert_eq!(got, if good { Ok(1) } else { want });
        }
    }

    #[test]
    fn inodes() {
        // autorewritten
        let text = "Filesystem Inodes\n\
                    /dev/a 10 4 6 40% /\n\
                    /dev/b 10 4 5 40% /b\n \
                    my share 10 4 6 99% /c d\n\
                    /dev/e 0 0 0 - /e\n\
                    /dev/f 10 - 6 40% /f\n\
                    /dev/g 10 4 - - /g\n\
                    /dev/h - 4 6 40% /h\n\
                    /dev/i - - - - /i\n\
                    /dev/j 0 18446744073709551615 1 40% /j\n";
        assert_eq!(
            df_inodes(text.as_bytes()).unwrap(),
            [
                inode_row("/dev/a", "/", 10, Some(4)),
                inode_row(" my share", "/c d", 10, Some(4)),
                inode_row("/dev/e", "/e", 0, Some(0)),
                inode_row("/dev/f", "/f", 10, None),
                inode_row("/dev/g", "/g", 10, None),
            ]
        );
        let row = "/dev/a 10 4 6 40% /";
        for (text, line, bad) in [
            (format!("{row}\n{row}"), 1, row),
            ("Filesystem Inodes\n/dev/a\n".into(), 2, "/dev/a"),
            // No device.
            (
                "Filesystem Inodes\n10 4 6 40% /\n".into(),
                2,
                "10 4 6 40% /",
            ),
        ] {
            let error = df_inodes(text.as_bytes()).unwrap_err();
            assert_eq!(error, fault("the log's df -i section", line, bad));
        }
    }

    /// A digit that is wrong would be a size nobody can check else.
    #[test]
    fn rows_of_df_that_contradict_themselves_are_left_out() {
        // autorewritten
        for (row, good) in [
            ("ext4 100 40 50 45%", true),
            ("ext4 100 0 0 0%", true),
            ("xfs 100 40 60 40%", true),
            ("vfat 100 40 61 40%", true),
            ("ext4 100 40 70 37%", false),
            ("ext4 100 40 50 55%", false),
            ("xfs 100 40 59 41%", false),
            ("vfat 100 40 58 41%", false),
            // Not a FAT by its name.
            ("VFAT 100 40 61 40%", false),
        ] {
            let text = format!("Filesystem Type 1K-blocks\n/dev/a {row} /\n");
            assert_eq!(df(text.as_bytes()).unwrap().len() == 1, good, "{row}");
        }
    }

    /// A percentage that is off by one is a damaged digit, but for what a `df` does.
    #[test]
    fn the_percentage_is_rounded_as_df_rounds_it() {
        // autorewritten
        // 10.4 % of it.
        let boot = |percent| [999_320, 93_608, 804_940, percent];
        let half = |percent| [1000, 500, 500, percent];
        for (row, exact, want) in [
            (boot(11), None, true),
            (boot(10), None, false),
            (boot(12), None, false),
            (boot(11), Some(4), false),
            (half(50), None, true),
            (half(51), None, true),
            (half(49), None, false),
            (half(52), None, false),
            (half(50), Some(4), true),
            // A FAT's numbers are rounded before.
            (half(49), Some(1), true),
            (half(51), Some(1), true),
            (half(52), Some(1), false),
            (half(48), Some(1), false),
            // An empty one.
            ([0, 0, 0, 0], None, true),
            ([0, 0, 0, 1], None, true),
            ([0, 0, 0, 2], None, false),
            // The most it can be off.
            ([1004, 500, 500, 50], Some(4), true),
            ([996, 500, 500, 50], Some(4), true),
            ([1005, 500, 500, 50], Some(4), false),
            ([999, 500, 500, 50], None, false),
            ([1, 1, 0, 100], None, true),
            // Damaged numbers can be any; what is too much for an u64 is its highest.
            ([u64::MAX, u64::MAX, u64::MAX, 1], None, true),
            ([1 << 60, 1 << 60, 0, 16], None, true),
        ] {
            assert_eq!(adds_up(row, exact), want, "{row:?} {exact:?}");
        }
    }

    #[test]
    fn partitions_of_the_kernel() {
        // autorewritten
        let log = fixture::load("rlvm").log;
        let all = partitions(section(&log.partitions)).unwrap();
        for (name, kib) in [
            ("vda3", 15_725_568),
            ("dm-0", 14_045_184),
            ("dm-1", 1_679_360),
        ] {
            assert!(all.contains(&(name.into(), kib)));
        }
        let head = "major minor  #blocks  name";
        assert_eq!(
            partitions(format!("\n{head}\n\n 8 0 5 a\\040\n \t\n").as_bytes()).unwrap(),
            [("a\\040".into(), 5)]
        );
        assert_eq!(partitions(b" \n\n").unwrap(), []);
        for bad in [
            " 8 0 5 sda x",
            " 8 0 5",
            " x 0 5 sda",
            " 8 -1 5 sda",
            " 4294967296 0 5 sda",
            " 8 0 18446744073709551616 sda",
            // Once is enough.
            head,
        ] {
            let error = partitions(format!("{head}\n\n{bad}\nx").as_bytes()).unwrap_err();
            assert_eq!(error, fault("the log's partitions section", 3, bad));
        }
        for bad in [
            " 8 0 5 sda",
            "major minor #blocks",
            "major minor #blocks name x",
        ] {
            let error = partitions(format!("\n{bad}\n{head}").as_bytes()).unwrap_err();
            assert_eq!(error, fault("the log's partitions section", 2, bad));
        }
    }

    #[test]
    fn swaps_of_the_kernel() {
        // autorewritten
        let swap = |path: &str, kind: &str, kib| Swap {
            path: path.into(),
            kind: kind.into(),
            kib,
        };
        let log = fixture::load("rlvm").log;
        assert_eq!(
            swaps(section(&log.swaps)).unwrap(),
            [swap("/dev/dm-1", "partition", 1_679_356)]
        );
        let below =
            |rows: &str| swaps(format!("Filename Type Size Used Priority\n{rows}").as_bytes());
        // Each once, in the order of the first ones.
        let rows = "/my\\040swap file 8 0 -2\n/a file 8 0 -3\n\n/my\\040swap\tfile 8 zz zz\n\
                    /a partition 8 0 -2\n/a file 9 0 -2\n/a file 8 0 -2\n";
        assert_eq!(
            below(rows).unwrap(),
            [
                swap("/my swap", "file", 8),
                swap("/a", "file", 8),
                swap("/a", "partition", 8),
                swap("/a", "file", 9),
            ]
        );
        for bad in [
            "/x file 8 0",
            "/x disk 8 0 -2",
            "/x file -8 0 -2",
            "/x\\040(deleted) file 8 0 -2 3",
            " /x\\012 file 8 0 -2",
        ] {
            let error = below(bad).unwrap_err();
            assert_eq!(error, fault("the log's swaps section", 2, bad));
        }
        assert!(swaps(b"/x file 8 0 -2").is_err());
    }

    #[test]
    fn the_boot_sector() {
        // autorewritten
        for (name, signature, core_sector) in [("deb", 0x6fbf_c5db, 1), ("rlvm", 0, 2048)] {
            let want = Mbr {
                signature,
                core_sector,
                grub: true,
            };
            assert_eq!(mbr(&record(name, "BOOTLOADER.MBR")).unwrap(), want);
        }
        // Each byte in its place, without GRUB too.
        let bytes: Vec<u8> = (0..=250).cycle().take(444).collect();
        let mut want = Mbr {
            signature: 0xc0bf_bebd,
            core_sector: 0x6362_6160_5f5e_5d5c,
            grub: false,
        };
        assert_eq!(mbr(&bytes).unwrap(), want);
        want.grub = true;
        assert_eq!(
            mbr(&[&bytes[..], &[0; 100], b"GRUB"].concat()).unwrap(),
            want
        );
        for n in [0, 0x5c, 443] {
            let text = format!("it has {n} bytes");
            assert_eq!(
                mbr(&vec![0; n]).unwrap_err(),
                fault("BOOTLOADER.MBR", 0, &text)
            );
        }
    }
}
