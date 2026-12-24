//! OG2-OVERLAY: OtterGrind2's shims over holt's `pub(crate)` parsers
//! (docs/design/ottergrind2.md §4.1).  Never committed under holt/: og2's
//! `overlay/apply.sh` copies this file into a throwaway copy's src/ and
//! appends `#[doc(hidden)] pub mod fuzz_api; // OG2-OVERLAY` to its lib.rs.
//! Each shim takes bytes or text and returns what the parser made, as its
//! `Debug` text (the types are the crate's own), so og2-targets can run the
//! parser and compare its output without the type leaving the crate.

#![allow(missing_docs, unreachable_pub, clippy::pedantic)]

use crate::bytes::ByteSource;
use crate::json::Value;

fn dbg<T: std::fmt::Debug>(t: T) -> String {
    format!("{t:?}")
}

// ---- efi (the `efi` target) ----

pub fn efi_device_paths(b: &[u8]) -> String {
    dbg(crate::efi::parse_device_paths(b))
}

pub fn efi_load_option(b: &[u8]) -> Option<String> {
    crate::efi::parse_load_option(b).map(|lo| {
        format!(
            "{:?} {:?} {:?} {:?} {} {}",
            lo.text(),
            lo.file(),
            lo.hard_drive(),
            lo.description,
            lo.optional_data,
            lo.attributes
        )
    })
}

// ---- parttable and probe (as D9 reads them) ----

/// The boot code of a disk's first sector as dump reports it.
pub fn bootcode_json(src: &dyn ByteSource, ss: u64, first: Option<u64>) -> String {
    let bc = crate::bootcode::identify(&src.read_at(0, 512));
    bc.to_json(Some(src), ss, first).compact()
}

pub fn partition_boot_code(src: &dyn ByteSource) -> Option<String> {
    crate::bootcode::partition_boot_code(src).map(str::to_string)
}

pub fn luks_hdr_and_areas(v: &Value) -> Option<u64> {
    crate::luksheader::hdr_and_areas(v)
}

// ---- names (S2 P4) ----

pub fn udev_encode(s: &str) -> String {
    crate::report::udev_encode(s)
}

// ---- the `text` target's private parsers ----

pub fn udev(text: &str) -> String {
    dbg(crate::blockdev::parse_udev(text))
}

pub fn boot_shell_assignments(text: &str) -> String {
    dbg(crate::boot::parse_shell_assignments(text))
}

pub fn boot_grub_cfg(text: &str) -> String {
    dbg(crate::boot::parse_grub_cfg(text))
}

pub fn boot_grubenv(text: &str) -> String {
    dbg(crate::boot::parse_grubenv(text))
}

pub fn boot_flat_yaml(text: &str) -> String {
    dbg(crate::boot::parse_flat_yaml(text))
}

pub fn dpkg_status(text: &str) -> String {
    dbg(crate::boot::parse_dpkg_status(text))
}

pub fn apk_installed(text: &str) -> String {
    dbg(crate::boot::parse_apk_installed(text))
}

pub fn xbps_pkgdb(text: &str) -> String {
    dbg(crate::boot::parse_xbps_pkgdb(text))
}

pub fn debconf(text: &str) -> String {
    dbg(crate::boot::parse_debconf(text, &["grub-pc/", "grub-efi", "d-i "]))
}

pub fn slackware_lilo(text: &str) -> String {
    dbg(crate::boot::LiloConf::parse(text))
}

pub fn abroot_master(text: &str) -> String {
    dbg(crate::abroot::parse_master(text))
}

pub fn abroot_cfg(text: &str) -> String {
    dbg(crate::abroot::parse_abroot_cfg(text, "a"))
}

pub fn ostree_ini(text: &str) -> String {
    dbg(crate::ostree::parse_ini(text))
}

pub fn ostree_deployment(text: &str) -> String {
    dbg(crate::ostree::parse_deployment(text))
}

pub fn transactional_state(text: &str) -> String {
    dbg(crate::transactional::parse_state(text))
}

pub fn sysupdate_ini(text: &str) -> String {
    dbg(crate::sysupdate::parse_ini(text))
}

pub fn sysupdate_transfer(text: &str) -> String {
    dbg(crate::sysupdate::Transfer::parse("og2.transfer", "/etc/sysupdate.d/og2.transfer", text))
}

pub fn sysupdate_names(text: &str) -> String {
    let first = text.lines().next().unwrap_or("");
    format!(
        "{:?} {:?} {:?}",
        crate::sysupdate::resolve_specifiers(first, None, "x86-64"),
        crate::sysupdate::counter(first),
        crate::sysupdate::dps_type(first, "x86-64")
    )
}

pub fn steamos_conf(text: &str) -> String {
    dbg(crate::steamos::parse_conf(text))
}

pub fn steamos_grub_cfg(text: &str) -> String {
    dbg(crate::steamos::parse_grub_cfg(text))
}

pub fn steamos_partsets(text: &str) -> String {
    dbg(crate::steamos::parse_partsets(text))
}

pub fn steamos_compsize(text: &str) -> String {
    dbg(crate::steamos::parse_compsize(text))
}

pub fn steamos_bytes(b: &[u8]) -> String {
    let t = String::from_utf8_lossy(b);
    format!(
        "{} {:?} {:?}",
        crate::steamos::efi_program(b),
        crate::steamos::embedded_search(b),
        crate::steamos::loader_path(&t)
    )
}

pub fn store_sexps(text: &str) -> String {
    dbg(crate::store::parse_sexps(text))
}

pub fn store_manifest(text: &str) -> String {
    dbg(crate::store::parse_manifest(text))
}

pub fn store_parameters(text: &str) -> String {
    format!(
        "{:?} {:?}",
        crate::store::parameters_json(text).map(|o| o.build().compact()),
        crate::store::grub_cfg_searches(text)
    )
}

pub fn qubes_xml(text: &str) -> String {
    crate::qubes::parse_xml(text).compact()
}

pub fn qubes_status(text: &str) -> String {
    let first = text.lines().next().unwrap_or("");
    format!(
        "{:?} {:?} {:?} {:?}",
        crate::qubes::parse_pool_status(first),
        crate::qubes::parse_thin_status(first),
        crate::qubes::default_grub_var(text, "GRUB_CMDLINE_XEN_DEFAULT"),
        crate::qubes::xen_entries(text).iter().map(Value::compact).collect::<Vec<_>>()
    )
}

pub fn zfs_be_list(v: &Value) -> String {
    dbg(crate::zfs_be::list(v))
}

pub fn zfsbootmenu_pe(b: &[u8]) -> String {
    let t = String::from_utf8_lossy(b);
    format!(
        "{:?} {:?}",
        crate::zfsbootmenu::pe_sections(b),
        crate::zfsbootmenu::sdmagic(&t)
    )
}

pub fn arch_parse(text: &str) -> String {
    dbg(crate::arch::Arch::parse(text))
}

pub fn keyboard_to_xkb(text: &str) -> String {
    use crate::other::Family;
    let mut out = dbg(crate::keyboard::to_xkb(None, text));
    for f in [Family::FreeBsd, Family::OpenBsd, Family::NetBsd, Family::Illumos] {
        out.push_str(&dbg(crate::keyboard::to_xkb(Some(f), text)));
    }
    out
}

// ---- tz (S2 P5 as well) ----

pub fn tz_parse_utc(s: &str) -> Option<i64> {
    crate::tz::parse_utc(s)
}

/// A POSIX TZ rule: whether it parses, and its offset and abbreviation at
/// each instant asked.
pub fn tz_rule(s: &str, at: &[i64]) -> Option<Vec<(i32, String)>> {
    let r = crate::tz::Rule::parse(s)?;
    Some(at.iter().map(|&t| {
        let (o, a) = r.at(t);
        (o, a.to_string())
    }).collect())
}

// ---- private fns, through the one-line shims overlay/APPEND adds to
// their own modules (a private fn is reachable only from inside its
// module) ----

/// keyboard.rs's desktop settings readers: a dconf (GVariant) database
/// and COSMIC's xkb_config, on the same bytes.
pub fn keyboard_desktop_files(b: &[u8]) -> String {
    crate::keyboard::og2_desktop_files(b)
}

pub fn qubes_all_status(text: &str) -> String {
    crate::qubes::og2_parse_all_status(text)
}

pub fn sys_df_pk(text: &str) -> Option<(u64, u64, u64)> {
    crate::sys::og2_parse_df_pk(text)
}

/// load's reading of the archiver's `ls` output (rustic's JSON array,
/// restic's JSON lines).
pub fn rawlist_parse(text: &str) -> String {
    crate::load::rawlist::og2_listing_parse(text)
}

/// load/rewrite.rs's `Raw`: whether B, read as text and written back
/// unedited, is B again (true too when it refuses B).
pub fn rewrite_raw_keeps(b: &[u8]) -> bool {
    crate::load::rewrite::og2_raw_keeps(b)
}

/// boot/ugrd.rs's config.toml `cryptsetup` reader (`ugrd` is private to
/// boot, so the shim sits in boot.rs).
pub fn ugrd_cryptsetup(text: &str) -> String {
    crate::boot::og2_ugrd_cryptsetup(text)
}

/// stick.rs's settings.json reader, on the file's bytes.
pub fn stick_settings(b: &[u8]) -> String {
    crate::stick::og2_parse_settings(b)
}

/// ovlorigin.rs's reading of the dump's pairs (a JSON array).
pub fn ovlorigin_pairs(text: &str) -> String {
    crate::ovlorigin::og2_read_pairs(text)
}
