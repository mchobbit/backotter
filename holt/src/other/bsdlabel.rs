//! A BSD disklabel as NetBSD's and OpenBSD's disklabel(8) prints it (and
//! takes it back with -R), and the mount(8) output of those systems.

// This reads what a disk's label says: here a panic is a damaged disk crashing a restore (RA3).
#![warn(
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::cast_possible_truncation,
    clippy::unwrap_used
)]

/// One disklabel partition: its letter, sectors, offset (from the disk's
/// start), and fstype as disklabel names it.
#[derive(Debug, Clone, PartialEq)]
pub struct LabelPart {
    pub letter: char,
    pub size: u64,
    pub offset: u64,
    pub fstype: String,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Label {
    /// 0 if the text has no such line, 512 if the line has no plain number.
    pub bytes_per_sector: u64,
    /// 0 if the text has no plain number for it.
    pub total_sectors: u64,
    /// OpenBSD's disklabel UID.
    pub duid: Option<String>,
    pub parts: Vec<LabelPart>,
}

/// `disklabel DISK`'s text.  Sizes and offsets are in sectors (OpenBSD may
/// print them with a unit when asked; this reads the plain form).
pub fn parse(text: &str) -> Label {
    // autorewritten
    let mut label = Label::default();
    let mut in_parts = false;
    for line in text.lines().map(str::trim) {
        if let Some(bytes) = line.strip_prefix("bytes/sector:") {
            label.bytes_per_sector = bytes.trim().parse().unwrap_or(512);
        } else if let Some(sectors) = line.strip_prefix("total sectors:") {
            label.total_sectors = sectors.trim().parse().unwrap_or(0);
        } else if let Some(duid) = line.strip_prefix("duid:") {
            // All zeros, or nothing, stands for no DUID.
            let duid = duid.trim();
            if duid.bytes().any(|b| b != b'0') {
                label.duid = Some(duid.to_string());
            }
        } else if line.ends_with("partitions:") {
            in_parts = true;
        } else if in_parts {
            label.parts.extend(partition(line));
        }
    }
    label
}

/// The partition on LINE, "a:  29360064  64  4.2BSD  2048 16384 12960 # /";
/// None for any other line, such as the columns' heading, and for a size or
/// offset that is no plain number ("14.0G").
fn partition(line: &str) -> Option<LabelPart> {
    // autorewritten
    let (name, rest) = line.split_once(':')?;
    // A `char` parses from a single character only.
    let letter = name.parse::<char>().ok().filter(char::is_ascii_lowercase)?;
    let mut fields = rest.split_whitespace();
    Some(LabelPart {
        letter,
        size: fields.next()?.parse().ok()?,
        offset: fields.next()?.parse().ok()?,
        fstype: fields.next()?.to_string(),
    })
}

/// A mount(8) line of NetBSD or OpenBSD: "SPEC on MP type FS (opts)",
/// OpenBSD's SPEC followed by "(DUID.x)".  As (spec, mount point, type,
/// options): the spec without the DUID, the options as fstab has them,
/// "rw,local".
pub fn parse_mount_line(line: &str) -> Option<(String, String, String, String)> {
    // autorewritten
    // Cut at the first " on " and the last " type ": a mount point may have either in its name.
    let (spec, rest) = line.split_once(" on ")?;
    let (mount_point, rest) = rest.rsplit_once(" type ")?;
    let (spec, _duid) = spec.split_once(" (").unwrap_or((spec, ""));
    let (fstype, options) = rest.split_once(" (").unwrap_or((rest, ""));
    Some((
        spec.trim().to_string(),
        mount_point.to_string(),
        fstype.trim().to_string(),
        options.trim_end_matches(')').replace(", ", ","),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The label's numbers and DUID.
    fn head(label: &Label) -> (u64, u64, Option<&str>) {
        let duid = label.duid.as_deref();
        (label.bytes_per_sector, label.total_sectors, duid)
    }

    /// Each partition as "letter size offset fstype".
    fn parts(label: &Label) -> Vec<String> {
        let fields = |p: &LabelPart| format!("{} {} {} {}", p.letter, p.size, p.offset, p.fstype);
        label.parts.iter().map(fields).collect()
    }

    #[test]
    fn openbsd_label() {
        let text = "\
# /dev/rsd0c:
type: SCSI
duid: 1a4a1728e6a303a2
bytes/sector: 512
total sectors: 33554432
boundstart: 64

16 partitions:
#                size           offset  fstype [fsize bsize   cpg]
  a:         29360064               64  4.2BSD   2048 16384 12960 # /
  b:          4194304         29360128    swap                    # none
  c:         33554432                0  unused
";
        let label = parse(text);
        assert_eq!(head(&label), (512, 33_554_432, Some("1a4a1728e6a303a2")));
        let wanted = [
            "a 29360064 64 4.2BSD",
            "b 4194304 29360128 swap",
            "c 33554432 0 unused",
        ];
        assert_eq!(parts(&label), wanted);
    }

    #[test]
    fn numbers_and_duid() {
        for (text, wanted) in [
            ("", (0, 0, None)),
            ("bytes/sector: 4k\ntotal sectors: 16.0G", (512, 0, None)),
            ("bytes/sector:\ntotal sectors:\nduid:", (512, 0, None)),
            ("\tbytes/sector:\t4096 \r\n", (4096, 0, None)),
            ("total sectors:\t6000000000", (0, 6_000_000_000, None)), // over 2 TiB
            ("total sectors: 18446744073709551616", (0, 0, None)),    // over 64 bits
            ("4 partitions:\ntotal sectors: 7", (0, 7, None)),
            ("duid: 0000000000000000", (0, 0, None)),
            ("duid: 0000000000000010", (0, 0, Some("0000000000000010"))),
            ("duid: 0a\nduid: 0b", (0, 0, Some("0b"))),
        ] {
            assert_eq!(head(&parse(text)), wanted, "{text:?}");
        }
    }

    #[test]
    fn partitions_below_the_heading_in_the_texts_order() {
        let lines = [
            "# 8 partitions: a comment",
            "a: 1 1 above",
            "\t8 partitions: ",
            " e:  29358080      2048     4.2BSD      0     0     0  # (Cyl.      2*-  29127*)",
            "z:\t5000000000\t6000000000\t4.2BSD", // over 2 TiB
            "8 partitions:",
            "e: 64 128 4.2BSD 2048 16384 1 # /a:b",
        ];
        let wanted = [
            "e 29358080 2048 4.2BSD",
            "z 5000000000 6000000000 4.2BSD",
            "e 64 128 4.2BSD",
        ];
        assert_eq!(parts(&parse(&lines.join("\n"))), wanted);
    }

    #[test]
    fn a_line_that_is_no_partition_is_passed_over() {
        for line in [
            "a 8 1 swap",
            "a: 8 1",
            "a: 14.0G 1 swap",
            "a: 8* 1 swap",
            "a: 8 0.1G swap",
            "a: 8 -1 swap",
            "a: 18446744073709551616 1 swap", // over 64 bits
            "A: 8 1 swap",
            "\u{e9}: 8 1 swap",
            "ab: 8 1 swap",
            "a : 8 1 swap",
            ": 8 1 swap",
        ] {
            let label = parse(&format!("8 partitions:\n{line}\nb: 8 9 swap"));
            assert_eq!(parts(&label), ["b 8 9 swap"], "{line:?}");
        }
    }

    #[test]
    fn mount_lines() {
        for (line, wanted) in [
            (
                "/dev/sd0a (1a4a1728e6a303a2.a) on / type ffs (rw, local, wxallowed, ctime=Thu Nov  5 21:11:54 2026)",
                "/dev/sd0a|/|ffs|rw,local,wxallowed,ctime=Thu Nov  5 21:11:54 2026",
            ),
            (
                "/dev/ld0a on / type ffs (log, local)",
                "/dev/ld0a|/|ffs|log,local",
            ),
            (" ld0a  on /z type  ffs  (log)", "ld0a|/z|ffs|log"),
            ("ld0a on /z type ffs ", "ld0a|/z|ffs|"),
            ("a on /b on c type d (e) type f", "a|/b on c type d (e)|f|"),
            ("ld0a on  /z  type ffs", "ld0a| /z |ffs|"),
            ("NAME=a(b) on /z type ffs", "NAME=a(b)|/z|ffs|"),
            ("a on /z type b (c (d), rw)", "a|/z|b|c (d),rw"),
        ] {
            let (spec, mount_point, fstype, options) = parse_mount_line(line).expect(line);
            let fields = [spec, mount_point, fstype, options].join("|");
            assert_eq!(fields, wanted, "{line:?}");
        }
        for line in ["", "sd0a / type ffs", "sd0a on / ffs", "a type ffs on /"] {
            assert_eq!(parse_mount_line(line), None, "{line:?}");
        }
    }
}
