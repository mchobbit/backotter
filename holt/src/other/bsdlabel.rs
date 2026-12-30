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

    #[test]
    fn openbsd_label() {
        let t = "# /dev/rsd0c:\ntype: SCSI\nduid: 1a4a1728e6a303a2\nbytes/sector: 512\ntotal sectors: 33554432\nboundstart: 64\n\n16 partitions:\n#                size           offset  fstype [fsize bsize   cpg]\n  a:         29360064               64  4.2BSD   2048 16384 12960 # /\n  b:          4194304         29360128    swap                    # none\n  c:         33554432                0  unused                    \n";
        let l = parse(t);
        assert_eq!(l.duid.as_deref(), Some("1a4a1728e6a303a2"));
        assert_eq!(l.total_sectors, 33_554_432);
        assert_eq!(l.parts.len(), 3);
        assert_eq!(
            l.parts[0],
            LabelPart {
                letter: 'a',
                size: 29_360_064,
                offset: 64,
                fstype: "4.2BSD".into()
            }
        );
        assert_eq!(l.parts[1].fstype, "swap");
    }

    #[test]
    fn mount_lines() {
        assert_eq!(
            parse_mount_line("/dev/sd0a (1a4a1728e6a303a2.a) on / type ffs (rw, local, wxallowed, ctime=Thu Nov  5 21:11:54 2026)").unwrap(),
            ("/dev/sd0a".into(), "/".into(), "ffs".into(), "rw,local,wxallowed,ctime=Thu Nov  5 21:11:54 2026".into())
        );
        assert_eq!(
            parse_mount_line("/dev/ld0a on / type ffs (log, local)")
                .unwrap()
                .3,
            "log,local"
        );
        assert_eq!(
            parse_mount_line("tmpfs on /var/shm type tmpfs (local)")
                .unwrap()
                .1,
            "/var/shm"
        );
    }
}
