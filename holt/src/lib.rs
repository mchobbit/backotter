//! bko-holt: records a system's disk layout and boot setup
//! (disks, partition tables, RAID, LVM, LUKS, ZFS, btrfs, filesystems,
//! mounts, firmware, boot loader, kernels) as JSON (`dump`), and rebuilds the
//! disks from that JSON in stages (`load`), for `BackOtter` to record with each
//! backup and to rebuild the machine from.  Both sides share the on-disk
//! parsers: `load` checks every stage by reading the disks back with them.

#![cfg_attr(not(test), warn(clippy::unwrap_used, clippy::expect_used))]

pub(crate) mod abroot;
pub(crate) mod arch;
pub(crate) mod blockdev;
pub(crate) mod boot;
pub(crate) mod bootcode;
pub mod bugreport;
pub mod bytes;
// D9 (RustAudit1): the parsers fed truncated and bit-flipped samples.
#[cfg(test)]
mod d9;
pub(crate) mod efi;
pub mod fatfs;
pub mod json;
pub mod load;
pub mod luksfetch;
pub mod luksheader;
pub mod lzma;
pub mod mdsb;
pub mod mounts;
pub mod osrel;
pub(crate) mod ostree;
pub mod other;
pub mod parttable;
pub mod probe;
pub(crate) mod qubes;
pub mod rawpart;
pub mod recovery;
pub mod recoverycmd;
pub mod redact;
pub mod report;
#[cfg(test)]
mod scenarios;
pub mod snapcore;
pub mod snaplayout;
pub(crate) mod steamos;
pub mod stick;
pub(crate) mod store;
pub mod sys;
pub(crate) mod sysupdate;
#[doc(hidden)]
pub mod testutil;
pub(crate) mod transactional;
pub(crate) mod truenas;
pub(crate) mod zfs_be;
pub(crate) mod zfsbootmenu;

use std::time::{SystemTime, UNIX_EPOCH};

/// The largest layout (a dump's JSON) bko-holt writes, and so the largest
/// load, write-table, rewrite and report-bug read.  What makes a layout big
/// is its unmounted ESPs' images (`other::ESP_IMAGE_MAX` of raw bytes each,
/// about 1.4 times that as base64 in JSON chunks) and boot areas (2 MiB
/// each): this holds ten such ESPs with room to spare, and a dump that
/// would be bigger fails rather than writing what load would refuse.
pub const LAYOUT_MAX: u64 = 1 << 30;

/// The report's timestamp: now, or `SOURCE_DATE_EPOCH` when set (for
/// reproducible output).
pub fn timestamp() -> String {
    let secs = std::env::var("SOURCE_DATE_EPOCH")
        .ok()
        .and_then(|s| s.trim().parse::<u64>().ok())
        .unwrap_or_else(|| {
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or(0)
        });
    report::rfc3339(secs)
}

/// `bko-holt dump`: the report for `sys`, after checking it's a supported system.
pub fn dump(sys: &sys::Sys) -> Result<json::Value, String> {
    dump_only(sys, &[])
}

/// `bko-holt dump --only-disk`: as `dump`, leaving out every whole disk not
/// in `only` (none left out when it's empty).
pub fn dump_only(sys: &sys::Sys, only: &[String]) -> Result<json::Value, String> {
    dump_with(sys, only, &luksheader::Options::default())
}

/// `bko-holt dump` with --keep-luks-header and --luks-header-dir
/// (`crate::luksheader`).
pub fn dump_with(
    sys: &sys::Sys,
    only: &[String],
    luks: &luksheader::Options,
) -> Result<json::Value, String> {
    if let Some(fam) = other::Family::current() {
        if !only.is_empty() && fam != other::Family::FreeBsd {
            return Err("--only-disk works on Linux and FreeBSD only".to_string());
        }
        return other::dump(sys, fam, &timestamp(), only);
    }
    let os = osrel::read(sys);
    osrel::check_supported(os.as_ref())?;
    osrel::check_slackware_current_machine(os.as_ref(), &arch::machine(sys))?;
    let v = report::build_with(sys, os.as_ref(), &timestamp(), only, luks);
    // What the report found that a backup can't follow (Solus's ESP, not
    // mounted: report::refusal).
    match snapcore::refusal(&v)
        .or_else(|| sysupdate::refusal(&v))
        .or_else(|| report::refusal(&v))
    {
        Some(e) => Err(e),
        None => Ok(v),
    }
}
