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

    #[test]
    fn fstab_reads_as_holts_does() {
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
        let one = |l: &str| fstab(l.as_bytes()).map(|mut v| v.remove(0));
        let file = |l: &str| one(l).unwrap().file;
        assert_eq!(file("UUID=a /boot/ ext4"), "/boot");
        assert_eq!(file("UUID=a //srv//x/./ ext4"), "/srv/x");
        assert_eq!(file("UUID=a / ext4"), "/");
        assert_eq!(file("UUID=a swap swap"), "swap");
        assert_eq!(file("UUID=a - swap"), "none");
        assert_eq!(
            one("UUID=a / ext4 defaults 0 1 # the root").unwrap().passno,
            1
        );
        assert_eq!(one("\n# x\nUUID=a / ext4").unwrap().line, 3);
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
            "UUID=a / ext4\0",
        ] {
            let e = one(&format!("# x\n{bad}")).unwrap_err();
            assert_eq!((&e.what[..], e.line, &e.text[..]), ("/etc/fstab", 2, bad));
        }
        assert!(fstab(b"# caf\xe9\nUUID=a / ext4\n").is_ok());
        assert!(fstab(b"UUID=a /caf\xe9 ext4\n").is_err());
        let rows = |head: &str, row: &str, n| format!("{head}\n{}", row.repeat(n)).into_bytes();
        for n in [ROWS_MAX, ROWS_MAX + 1] {
            let ok = n == ROWS_MAX;
            let mount = "/dev/vda1 on / type ext4 (rw)\n".repeat(n);
            assert_eq!(mounts(mount.as_bytes()).is_ok(), ok);
            let text = rows("Filesystem 1K", "/dev/vda1 ext4 9 5 4 56% /\n", n);
            assert_eq!(df(&text).is_ok(), ok);
            let text = rows("major minor  #blocks  name", " 8 0 5 vda\n", n);
            assert_eq!(partitions(&text).is_ok(), ok);
            let text = rows("Filename Type Size Used Priority", "/a file 5 0 -2\n", n);
            assert_eq!(swaps(&text).is_ok(), ok);
            assert_eq!(mdstat("md0 : active\n".repeat(n).as_bytes()).is_ok(), ok);
        }
        let many = "UUID=a / ext4\n".repeat(ROWS_MAX + 1);
        assert_eq!(fstab(many.as_bytes()).unwrap_err().line, 4097);
        // What is shown of a line has a limit too.
        let long = format!("UUID=a {}", "x".repeat(1 << 20));
        assert_eq!(fstab(long.as_bytes()).unwrap_err().text.len(), 200);
    }

    #[test]
    fn encryption_and_raid_are_seen() {
        assert_eq!(
            crypttab(b"# <target name>\t<source device>\n\n").unwrap(),
            [""; 0]
        );
        assert_eq!(crypttab(b"\n luks-1 UUID=x none\n").unwrap(), ["luks-1"]);
        let stock = b"HOMEHOST <system>\n# ARRAY of none\nMAILADDR root\n";
        assert_eq!(mdadm(stock).unwrap(), [""; 0]);
        let two = b"ARRAY /dev/md/0 metadata=1.2\narr /dev/md1\narrays x\nar x\n";
        assert_eq!(mdadm(two).unwrap(), ["/dev/md/0", "/dev/md1"]);
        assert_eq!(
            raidtab(b"# x\n\nraiddev /dev/md0\n").unwrap(),
            ["raiddev /dev/md0"]
        );

        let none = b"Personalities : [raid1] [linear] \nunused devices: <none>\n";
        assert_eq!(mdstat(none).unwrap(), [""; 0]);
        let some = b"Personalities : [raid1] \nmd127 : active raid1 vdb1[1] vda1[0]\n      \
            1046528 blocks super 1.2 [2/2] [UU]\n      \n\
            md_d0 : inactive sda[0](S)\nunused devices: <none>\n";
        assert_eq!(mdstat(some).unwrap(), ["md127", "md_d0"]);
        assert_eq!(mdstat(b"bash: no such file").unwrap_err().line, 1);
    }

    /// See tests/fixtures/mondo-test/README.
    #[test]
    fn raid_in_the_samples_of_mondos_own_tests() {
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
        let log = fixture::load("rlvm").log;
        let all = mounts(section(&log.mounts)).unwrap();
        let root = all.iter().find(|m| m.target == "/").unwrap();
        assert_eq!(root.source, "/dev/mapper/rl_rocky10--lvm-root");
        assert_eq!((&root.fstype[..], &root.options[..3]), ("xfs", "rw,"));

        let one = |l: &str| mounts(l.as_bytes()).map(|mut v| v.remove(0));
        let m = one("/dev/sdb1 on /mnt/a type b (c) on /d type vfat (rw,x=(y))").unwrap();
        assert_eq!(m.target, "/mnt/a type b (c) on /d");
        assert_eq!((&m.fstype[..], &m.options[..]), ("vfat", "rw,x=(y)"));
        let m = one("//srv/my share on /mnt type cifs (rw)").unwrap();
        assert_eq!((&m.source[..], &m.target[..]), ("//srv/my share", "/mnt"));
        for bad in [
            "x",
            "",
            "a on /b type c",
            "a on b type c (rw)",
            " on /b type c (rw)",
            "a on /b type  (rw)",
        ] {
            assert!(one(&format!("{bad}\nz")).is_err(), "{bad}");
        }
    }

    #[test]
    fn df_goes_by_place() {
        let log = fixture::load("deb").log;
        let all = df(section(&log.df)).unwrap();
        let row = |device: &str, target: &str, total, used, available| DfRow {
            device: device.into(),
            kind: if device.starts_with("//") {
                "cifs"
            } else {
                "ext4"
            }
            .into(),
            target: target.into(),
            total,
            used,
            available,
        };
        assert!(all.contains(&row("/dev/vda3", "/", 13_453_016, 1_932_948, 10_814_892)));
        assert!(all.contains(&row("/dev/vda1", "/boot", 964_900, 93_608, 804_940)));
        // `-` for every number.
        assert!(!all.iter().any(|r| r.device == "systemd-1"));
        let inodes = df_inodes(section(&log.df_inodes)).unwrap();
        for all in [("/dev/vda3", 861_568), ("/dev/vda1", 62464)] {
            let own = |i: &InodeRow| (&i.device[..], i.all) == all && i.used.is_some();
            assert!(inodes.iter().any(own), "{all:?}");
        }

        let german = "Dateisystem Typ 1K-Blöcke Benutzt Verfügbar Verw% Eingehängt auf\n\
                      df: /run/user/1000/doc: Operation not permitted\n\
                      //srv/my share cifs 10 4 6 40% /mnt/12 3 4 5% /x\n\
                      /dev/sdb1 vfat 10 4 6 40% /mnt/my 1 2 3 4% disk\n";
        let rows = df(german.as_bytes()).unwrap();
        assert_eq!(
            rows[0],
            row("//srv/my share", "/mnt/12 3 4 5% /x", 10, 4, 6)
        );
        assert_eq!(rows[1].target, "/mnt/my 1 2 3 4% disk");
        for bad in [
            "/dev/sda1 ext4 10 4 6 40% /\n",
            "Filesystem Type 1K-blocks\n/dev/sda1 ext4 10 4 6 40%\n",
            "Filesystem Type 1K-blocks\n/dev/sda1 ext4 10 4 6 40 /\n",
            "Filesystem Type 1K-blocks\n/dev/sda1 ext4 10 4 -6 40% /\n",
            "Filesystem Type 1K-blocks\n/dev/sda1 10 4 6 40% /\n",
            "Filesystem Type 1K-blocks\n/dev/sda1 ext4 99999999999999999999 4 6 40% /\n",
        ] {
            assert!(df(bad.as_bytes()).is_err(), "{bad}");
        }
        assert_eq!(df(b"").unwrap(), []);
    }

    #[test]
    fn df_counts_in_kib_or_isnt_read() {
        // LC_ALL, BLOCK_SIZE and POSIXLY_CORRECT are root's own.
        for (header, good) in [
            ("Filesystem Type 1K-blocks", true),
            ("Sys. de fichiers Type blocs de 1K", true),
            ("Filesystem Type 1024-blocks", true),
            ("Filesystem Type 1M-blocks", false),
            ("Filesystem Type 512B-blocks", false),
            ("Filesystem Type Size", false),
        ] {
            let text = format!("{header}\n/dev/sda1 ext4 10 4 6 40% /\n");
            assert_eq!(df(text.as_bytes()).is_ok(), good, "{header}");
        }
        assert!(df_inodes(b"Filesystem Inodes\n/dev/sda1 10 4 6 40% /\n").is_ok());
    }

    /// A digit that is wrong would be a size nobody can check else.
    #[test]
    fn rows_of_df_that_contradict_themselves_are_left_out() {
        let there = |row: &str| {
            let text = format!("Filesystem Type 1K-blocks\n/dev/a {row} /\n");
            df(text.as_bytes()).unwrap().len() == 1
        };
        for good in [
            "ext4 100 40 50 45%",
            "ext4 100 0 0 0%",
            "xfs 100 40 60 40%",
            "vfat 100 40 61 40%",
        ] {
            assert!(there(good), "{good}");
        }
        for bad in [
            "ext4 100 40 70 37%",
            "ext4 100 40 50 55%",
            "xfs 100 40 59 41%",
            "vfat 100 40 58 41%",
        ] {
            assert!(!there(bad), "{bad}");
        }
        let text = b"Filesystem Inodes\n/dev/a 10 4 6 40% /\n/dev/b 10 4 5 40% /b\n";
        let one = InodeRow {
            device: "/dev/a".into(),
            target: "/".into(),
            all: 10,
            used: Some(4),
        };
        assert_eq!(df_inodes(text).unwrap(), [one]);
    }

    #[test]
    fn what_proc_says() {
        let log = fixture::load("rlvm").log;
        let of = partitions(section(&log.partitions)).unwrap();
        for p in [
            ("vda3", 15_725_568),
            ("dm-0", 14_045_184),
            ("dm-1", 1_679_360),
        ] {
            assert!(of.contains(&(p.0.into(), p.1)));
        }
        let swap = |path: &str, kind: &str, kib| Swap {
            path: path.into(),
            kind: kind.into(),
            kib,
        };
        let real = swaps(section(&log.swaps)).unwrap();
        assert_eq!(real, [swap("/dev/dm-1", "partition", 1_679_356)]);
        let head = "Filename Type Size Used Priority\n";
        let one = |row: &str| swaps(format!("{head}{row}").as_bytes());
        assert_eq!(
            one("/my\\040swap file 8 0 -2").unwrap(),
            [swap("/my swap", "file", 8)]
        );
        for bad in [
            "/x file 8 0",
            "/x disk 8 0 -2",
            "/x file -8 0 -2",
            "/x\\040(deleted) file 8 0 -2 3",
        ] {
            assert_eq!(one(bad).unwrap_err().line, 2, "{bad}");
        }
        assert!(swaps(b"/x file 8 0 -2").is_err());
        assert!(partitions(b"major minor  #blocks  name\n\n 8 0 5 sda x\n").is_err());
    }

    #[test]
    fn the_boot_sector() {
        let deb = mbr(&record("deb", "BOOTLOADER.MBR")).unwrap();
        assert_eq!(
            (deb.signature, deb.core_sector, deb.grub),
            (0x6fbf_c5db, 1, true)
        );
        let rlvm = mbr(&record("rlvm", "BOOTLOADER.MBR")).unwrap();
        assert_eq!(
            (rlvm.signature, rlvm.core_sector, rlvm.grub),
            (0, 2048, true)
        );
        let empty = mbr(&[0; 446]).unwrap();
        assert_eq!((empty.signature, empty.grub), (0, false));
        for n in [0, 0x5c, 443] {
            assert!(mbr(&vec![0; n]).is_err(), "{n}");
        }
    }

    /// A percentage that is off by one is a damaged digit, but for what a `df` does.
    #[test]
    fn the_percentage_is_rounded_as_df_rounds_it() {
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
        ] {
            assert_eq!(adds_up(row, exact), want, "{row:?} {exact:?}");
        }
    }
}
