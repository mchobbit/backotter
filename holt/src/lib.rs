//! bko-holt: records a system's disk layout and boot setup
//! (disks, partition tables, RAID, LVM, LUKS, ZFS, btrfs, filesystems,
//! mounts, firmware, boot loader, kernels) as JSON (`dump`), and rebuilds the
//! disks from that JSON in stages (`load`), for `BackOtter` to record with each
//! backup and to rebuild the machine from.  Both sides share the on-disk
//! parsers: `load` checks every stage by reading the disks back with them.

#![cfg_attr(not(test), warn(clippy::unwrap_used, clippy::expect_used))]

// First: its macros stand in for std's in every module after it.
#[macro_use]
pub mod print;

pub(crate) mod abroot;
pub(crate) mod arch;
pub(crate) mod blockdev;
pub(crate) mod boot;
pub(crate) mod bootcode;
pub(crate) mod btrfs_sizes;
pub mod bugreport;
pub mod bytes;
pub(crate) mod covered;
// D9 (RustAudit1): the parsers fed truncated and bit-flipped samples.
#[cfg(test)]
mod d9;
pub(crate) mod deepin;
pub mod disksel;
pub mod easyos;
pub(crate) mod efi;
pub mod fatfs;
pub mod fsprofiles;
pub mod json;
pub(crate) mod keyboard;
pub mod keylink;
pub mod load;
pub(crate) mod lukscopy;
pub mod luksfetch;
pub mod luksheader;
pub(crate) mod lukskeys;
// A parser of on-disk bytes: here a panic is a damaged disk crashing a restore
// (RA3).  Said here, for mondo/ compiles the file too, with its own lints.
#[warn(
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::cast_possible_truncation,
    clippy::unwrap_used
)]
pub(crate) mod lvmtext;
pub mod lzma;
pub mod mdsb;
pub(crate) mod minios;
pub mod mounts;
pub(crate) mod nitrux;
pub mod osrel;
pub(crate) mod ostree;
pub mod other;
pub mod ovlorigin;
pub mod parttable;
pub mod probe;
pub mod puppy;
pub(crate) mod qubes;
pub mod rawpart;
pub mod recovery;
pub mod recoverycmd;
pub mod redact;
pub mod repofile;
pub mod report;
pub mod rolog;
#[cfg(test)]
mod scenarios;
#[cfg(test)]
#[path = "../tests/common/skip.rs"]
mod skip;
pub mod snapcore;
pub mod snaplayout;
pub mod source;
pub mod sftp;
pub(crate) mod steamos;
pub mod stick;
pub(crate) mod store;
pub mod sys;
pub(crate) mod sysupdate;
#[doc(hidden)]
pub mod testutil;
pub mod tinyhat;
pub(crate) mod transactional;
pub(crate) mod truenas;
pub(crate) mod tz;
pub(crate) mod wholedisk;
pub mod xfslog;
pub(crate) mod zfs_be;
pub(crate) mod zfs_text;
pub(crate) mod zfsbootmenu;
pub mod zimaos;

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
    // autorewritten
    let now = || {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_secs())
    };
    let fixed = std::env::var("SOURCE_DATE_EPOCH")
        .ok()
        .and_then(|s| s.trim().parse().ok());
    report::rfc3339(fixed.unwrap_or_else(now))
}

/// `bko-holt dump`: the report for `sys`, after checking it's a supported system.
pub fn dump(sys: &sys::Sys) -> Result<json::Value, String> {
    dump_only(sys, &[])
}

/// `bko-holt dump --only-disk`: as `dump`, leaving out every whole disk not
/// in `only` (none left out when it's empty).
pub fn dump_only(sys: &sys::Sys, only: &[String]) -> Result<json::Value, String> {
    let disks = DiskChoice {
        only: only.to_vec(),
        exclude: Vec::new(),
    };
    dump_with(sys, &disks, &luksheader::Options::default())
}

/// The disks `bko-holt dump` keeps (`choose_disks`): `only`, the whole
/// disks kept (empty: every disk), and `exclude`, --exclude-disk's own, as
/// kernel names.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct DiskChoice {
    pub only: Vec<String>,
    pub exclude: Vec<String>,
}

/// `bko-holt dump --only-disk ONLY --exclude-disk EXCLUDE`: the disks the
/// dump keeps, as `dump_with` takes them (`DiskChoice`), every form of a
/// disk's name resolved to its kernel name (`disksel`).  Err: the exit
/// status (2, bad arguments: a name that is no whole disk here, a
/// partition, a disk the system needs; 3 off Linux and FreeBSD, as
/// `dump_with` refuses --only-disk) and why.
///
/// # Errors
///
/// As above: the exit status and the message.
pub fn choose_disks(
    sys: &sys::Sys,
    only: &[String],
    exclude: &[String],
) -> Result<DiskChoice, (u8, String)> {
    // autorewritten
    if only.is_empty() && exclude.is_empty() {
        return Ok(DiskChoice::default());
    }
    let chosen = match other::Family::current() {
        None => report::choose_disks(sys, only, exclude),
        Some(other::Family::FreeBsd) => other::freebsd::choose_disks(sys, only, exclude),
        Some(_) => {
            let why = "--only-disk and --exclude-disk work on Linux and FreeBSD only";
            return Err((3, why.to_string()));
        }
    };
    let (only, exclude) = chosen.map_err(|why| (2, why))?;
    Ok(DiskChoice { only, exclude })
}

/// `bko-holt dump` of DISKS (`choose_disks`), with --keep-luks-header and
/// --luks-header-dir (`crate::luksheader`).
///
/// # Errors
///
/// Why the system can't be dumped: --only-disk off Linux and FreeBSD, an
/// unsupported system, what the report found a backup can't follow, or the
/// stop signal that ended it (`report::build_with`), which the caller ends
/// by (`sys::end_if_stopped`).
pub fn dump_with(
    sys: &sys::Sys,
    disks: &DiskChoice,
    luks: &luksheader::Options,
) -> Result<json::Value, String> {
    // autorewritten
    let only = disks.only.as_slice();
    if let Some(fam) = other::Family::current() {
        if !only.is_empty() && fam != other::Family::FreeBsd {
            return Err("--only-disk works on Linux and FreeBSD only".to_string());
        }
        return other::dump(sys, fam, &timestamp(), only);
    }
    // EasyOS (crate::easyos): told by DISTRO_SPECS first, as easy.sfs has
    // Puppy's PUPSTATE and Devuan 6's os-release; its own made from
    // DISTRO_SPECS.  Puppy Linux (crate::puppy): told by
    // /etc/rc.d/PUPSTATE, before its os-release (bdrv's ID=debian) is
    // read; its own made from DISTRO_SPECS.
    let os = easyos::live_os(sys)
        .or_else(|| puppy::live_os(sys))
        .or_else(|| osrel::read(sys));
    let id = os.as_ref().and_then(|o| o.get("ID"));
    // Tiny Hat 1.0.6 and older have no os-release of their own (the
    // squashfs's usr/lib/os-release is archlinux32's, ID=arch32; a 64-bit
    // one could say arch): refused by their markers, never taken for Arch
    // (docs/design/tinyhat.md, decision 4).
    if id != Some(tinyhat::OS_ID) && tinyhat::looks_like_tinyhat(sys) {
        return Err(format!(
            "this is Tiny Hat without an os-release of its own (ID={}): Tiny Hat 1.0.6 and older are refused; bko-holt dump supports Tiny Hat 1 from 1.0.7 (docs/design/tinyhat.md)",
            id.unwrap_or("")
        ));
    }
    // bootc's composefs backend (crate::ostree): refused by its own signs,
    // whatever the ID, as its os-release is the same image's on ostree.
    let mounted = mounts::parse_mountinfo(&sys.read("/proc/self/mountinfo").unwrap_or_default());
    if let Some(e) = ostree::composefs_backend(sys, &mounted, os.as_ref()) {
        return Err(e);
    }
    // MiniOS (crate::minios): its os-release is Debian 13's verbatim, so by
    // its own file, started from its modules or of another version.
    if let Some(e) = minios::unsupported(sys, &mounted) {
        return Err(e);
    }
    osrel::check_supported(os.as_ref())?;
    osrel::check_slackware_current_machine(os.as_ref(), &arch::machine(sys))?;
    let v = report::build_with(sys, os.as_ref(), &timestamp(), only, &disks.exclude, luks)?;
    // What the report found that a backup can't follow (Solus's ESP, not
    // mounted: report::refusal).
    match snapcore::refusal(&v)
        .or_else(|| tinyhat::refusal(&v))
        .or_else(|| puppy::refusal(&v))
        .or_else(|| zimaos::refusal(&v))
        .or_else(|| easyos::refusal(&v))
        .or_else(|| sysupdate::refusal(&v))
        .or_else(|| steamos::refusal(&v))
        .or_else(|| deepin::refusal(&v))
        .or_else(|| nitrux::refusal(&v))
        .or_else(|| minios::refusal(sys, &v))
        .or_else(|| report::refusal(&v))
        .or_else(|| sys.source().and_then(|s| report::tree_bes_refusal(s, &v)))
    {
        Some(e) => Err(e),
        None => Ok(v),
    }
}

/// What `bko-holt dump` is asked for: its flags, parsed (`dump_layout`).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct DumpRequest {
    /// --compact: one line of JSON instead of an indented document.
    pub compact: bool,
    /// --sysroot DIR: the tree under DIR instead of this system.
    pub sysroot: Option<String>,
    /// --disk DEV...: the system on these disks instead (`other::offline`).
    pub disks: Vec<String>,
    /// --only-disk DISK...: as given (`choose_disks` resolves them).
    pub only: Vec<String>,
    /// --exclude-disk DISK...: as given.
    pub exclude: Vec<String>,
    /// --keep-luks-header and --luks-header-dir.
    pub luks: luksheader::Options,
    /// --keyboard-desktop: the users' own desktop layouts too
    /// (`sys::Sys::with_keyboard_desktop`).
    pub keyboard_desktop: bool,
    /// Without how much each btrfs subvolume and ZFS dataset holds, which can
    /// take a minute to measure: for a dump that is only compared with
    /// another, or that no restore reads.
    pub no_sizes: bool,
}

/// Why `dump_layout` wrote no layout.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DumpError {
    /// `bko-holt dump`'s exit status: 2 for bad arguments, 3 for a system
    /// it can't dump (or a layout it won't write).
    pub code: u8,
    /// Why, without `bko-holt dump`'s "bko-holt dump: " before it.
    pub message: String,
    /// A misuse of the flags: `bko-holt dump` prints its usage after.
    pub usage: bool,
    /// A failure that may be a bug: `bko-holt dump` says how to report it.
    pub report_hint: bool,
}

impl DumpError {
    fn new(code: u8, message: impl Into<String>, usage: bool, report_hint: bool) -> Self {
        DumpError {
            code,
            message: message.into(),
            usage,
            report_hint,
        }
    }
}

/// The whole of `bko-holt dump` but its argument parsing and its write to
/// standard output: the system to describe (`--sysroot`, this one, or the
/// installed system `bko-holt source open` mounted when run chrooted into
/// it), the keyboard flag on it, the disks kept (`choose_disks`), the dump
/// (`dump_with`, or `other::offline::report` for `--disk`), the JSON text
/// (indented, or one line and a newline with `compact`), every recovery key
/// scrubbed out of it, and the `LAYOUT_MAX` check.  Ok: the bytes
/// `bko-holt dump` writes.
///
/// # Side effects
///
/// Without `sysroot`, run chrooted into a system `bko-holt source open`
/// mounted (`source::chrooted_source`), it mounts that system's view
/// (`source::enter_source_view`): the calling thread leaves its mount
/// namespace for a private one (unshare(CLONE_NEWNS), `/` made rprivate)
/// and the view's layers are mounted over `/usr`, `/etc` and `/opt` there,
/// for the rest of the thread's life; nothing undoes them.  So call it
/// there once per process, before any other thread is started (unshare
/// refuses a thread that shares its filesystem attributes: exit status 3,
/// "no mount namespace of its own"); a second call mounts the layers again
/// over the first.  `bko-holt dump` calls it once.  With `sysroot`, or on
/// a running system (where `/` is init's root, in its mount namespace or
/// a private one), it changes nothing.
///
/// # Errors
///
/// As `bko-holt dump` refuses: the exit status, the message, and whether
/// it prints its usage or how to report a bug after (`DumpError`).  Also
/// when a stop signal came while it had LVs active (`dump_with`): the caller
/// ends by it (`sys::stop_signal`).
pub fn dump_layout(req: &DumpRequest) -> Result<String, DumpError> {
    dump_layout_warned(req, &mut Vec::new())
}

/// `dump_layout`, with what the dump warned of put in WARNED, a refused
/// dump's too.
///
/// # Errors
///
/// As `dump_layout`'s.
pub fn dump_layout_warned(
    req: &DumpRequest,
    warned: &mut Vec<String>,
) -> Result<String, DumpError> {
    // autorewritten
    if req.keyboard_desktop && !req.disks.is_empty() {
        // The systems --disk describes get no keyboard section.
        return Err(DumpError::new(
            2,
            "--keyboard-desktop doesn't go with --disk",
            true,
            false,
        ));
    }
    let sys = match &req.sysroot {
        Some(d) => {
            if !std::path::Path::new(d).is_dir() {
                return Err(DumpError::new(
                    2,
                    format!("--sysroot {d}: not a directory"),
                    false,
                    false,
                ));
            }
            sys::Sys::sysroot(d.clone(), sys::euid() == 0)
        }
        // Chrooted into a system `bko-holt source open` mounted (the
        // stick's dump), the dump reads from the disks what the stick's own
        // boot would show; on the running system this is None.
        None => {
            let source = source::chrooted_source();
            // (A dump not run as root says that it reads little.)
            if let (Err(why), 0) = (&source, sys::euid()) {
                return Err(DumpError::new(3, why.clone(), false, false));
            }
            let source = source.unwrap_or_default();
            if source.is_some() {
                if let Err(e) = source::enter_source_view() {
                    return Err(DumpError::new(
                        3,
                        format!(
                            "the opened system's own mounts (its /usr, /etc and /opt are layers) can't be made for the dump: {e}"
                        ),
                        false,
                        false,
                    ));
                }
            }
            sys::Sys::host().with_source(source)
        }
    }
    .with_keyboard_desktop(req.keyboard_desktop);
    let sys = if req.no_sizes {
        sys.without_sizes()
    } else {
        sys
    };
    let report = if req.disks.is_empty() {
        // Every form of a disk's name as its kernel name, the exclusions as
        // what's kept, and a disk the system needs refused (choose_disks).
        let chosen = choose_disks(&sys, &req.only, &req.exclude)
            .map_err(|(code, e)| DumpError::new(code, e, false, code == 3))?;
        dump_with(&sys, &chosen, &req.luks)
    } else {
        let refuse = |flags: &str| Err(DumpError::new(2, flags, true, false));
        if !req.only.is_empty() {
            return refuse("--only-disk and --disk don't go together");
        }
        if !req.exclude.is_empty() {
            return refuse("--exclude-disk and --disk don't go together");
        }
        if !req.luks.keep.is_empty() || req.luks.dir.is_some() {
            return refuse("--keep-luks-header and --luks-header-dir don't go with --disk");
        }
        other::offline::report(&sys, &req.disks, &timestamp())
    };
    *warned = sys.warnings();
    let report = report.map_err(|e| DumpError::new(3, e, false, true))?;
    layout_text(&report, req.compact)
}

/// REPORT as `bko-holt dump` writes it, unless that is more than load reads.
fn layout_text(report: &json::Value, compact: bool) -> Result<String, DumpError> {
    // autorewritten
    let mut text = if compact {
        report.compact() + "\n"
    } else {
        report.pretty()
    };
    // Never a recovery key, whatever a file the dump read held.  (Text without
    // one comes back borrowed: it stays, rather than being copied.)
    if let std::borrow::Cow::Owned(scrubbed) = redact::scrub_recovery_keys(&text) {
        text = scrubbed;
    }
    let size = text.len();
    if size as u64 > LAYOUT_MAX {
        let why =
            format!("the layout is {size} bytes, more than load reads ({LAYOUT_MAX}): not written");
        return Err(DumpError::new(3, why, false, true));
    }
    Ok(text)
}

#[cfg(test)]
mod dump_layout_tests {
    use super::*;
    use crate::json::Value;
    use crate::sys::{FakeRunner, SourceChroot, Sys, TreeBe};
    use crate::testutil::Tree;

    fn err(req: &DumpRequest) -> DumpError {
        match dump_layout(req) {
            Ok(_) => panic!("dumped: {req:?}"),
            Err(e) => e,
        }
    }

    #[test]
    fn keyboard_desktop_with_disk_is_bad_usage() {
        let e = err(&DumpRequest {
            disks: vec!["vdb".into()],
            keyboard_desktop: true,
            ..DumpRequest::default()
        });
        assert_eq!(
            e,
            DumpError::new(2, "--keyboard-desktop doesn't go with --disk", true, false)
        );
    }

    #[test]
    fn sysroot_not_a_directory() {
        let e = err(&DumpRequest {
            sysroot: Some("/no/such/dir".into()),
            ..DumpRequest::default()
        });
        assert_eq!(
            e,
            DumpError::new(2, "--sysroot /no/such/dir: not a directory", false, false)
        );
    }

    fn names(names: &[&str]) -> Vec<String> {
        names.iter().map(ToString::to_string).collect()
    }

    /// The request for T, by --sysroot.
    fn of(t: &Tree) -> DumpRequest {
        DumpRequest {
            sysroot: Some(t.root().to_str().unwrap().to_string()),
            ..DumpRequest::default()
        }
    }

    /// Debian 13 on one empty disk, vda.
    fn debian(tag: &str) -> Tree {
        let t = Tree::new(tag);
        t.debian13().disk("vda", "254:0", &vec![0u8; 1 << 20], 512);
        t
    }

    /// The last of these is told first, where several are given.
    #[test]
    fn flags_that_dont_go_with_disk() {
        // autorewritten
        let t = Tree::new("dl-flags");
        let mut req = of(&t);
        req.disks = names(&["vdb"]);
        let told = |req: &DumpRequest, why: &str| {
            assert_eq!(err(req), DumpError::new(2, why, true, false), "{req:?}");
        };
        let luks = "--keep-luks-header and --luks-header-dir don't go with --disk";
        req.luks.keep = names(&["vda5"]);
        told(&req, luks);
        req.luks.keep.clear();
        req.luks.dir = Some("/run/x".into());
        told(&req, luks);
        req.exclude = names(&["vdc"]);
        told(&req, "--exclude-disk and --disk don't go together");
        req.only = names(&["vda"]);
        told(&req, "--only-disk and --disk don't go together");
        // Alone, --disk is read, from the tree.
        let e = err(&DumpRequest {
            disks: names(&["/dev/none"]),
            ..of(&t)
        });
        assert_eq!((e.code, e.usage, e.report_hint), (3, false, true));
        assert!(e.message.starts_with("/dev/none: "), "{e:?}");
    }

    /// What the dump itself refuses is 3, with how to report it.
    #[cfg(target_os = "linux")]
    #[test]
    fn refused_systems_and_disks() {
        // autorewritten
        let t = debian("dl-buster");
        let mut req = of(&t);
        req.only = names(&["nosuch"]);
        let mut warned = names(&["as it was"]);
        let e = dump_layout_warned(&req, &mut warned).unwrap_err();
        assert_eq!(warned, ["as it was"]);
        assert_eq!((e.code, e.usage, e.report_hint), (2, false, false), "{e:?}");
        assert!(e.message.contains("nosuch"), "{e:?}");
        // Another system is refused only once the disks are chosen.
        let buster = "PRETTY_NAME=\"Debian GNU/Linux 10 (buster)\"\nID=debian\nVERSION_ID=\"10\"\n";
        t.file("/etc/os-release", buster);
        assert_eq!(err(&req).code, 2);
        let e = err(&of(&t));
        assert_eq!((e.code, e.usage, e.report_hint), (3, false, true));
        assert!(e.message.contains("Debian GNU/Linux 10 (buster)"), "{e:?}");
    }

    /// The disks left out are out of the report, by either flag.
    #[cfg(target_os = "linux")]
    #[test]
    fn chosen_disks() {
        // autorewritten
        let t = debian("dl-choose");
        t.disk("vdb", "254:16", &vec![0u8; 1 << 20], 512);
        for (only, exclude, left) in [
            (&[][..], &[][..], &["vda", "vdb"][..]),
            (&["vdb"], &[], &["vdb"]),
            (&[], &["vdb"], &["vda"]),
        ] {
            let mut req = of(&t);
            (req.only, req.exclude) = (names(only), names(exclude));
            let v = json::parse(&dump_layout(&req).unwrap()).unwrap();
            let disks = v.arr_at(&["storage", "disks"]).iter();
            let got: Vec<_> = disks.filter_map(|d| d.get_str("name")).collect();
            assert_eq!(got, left, "{only:?} {exclude:?}");
        }
    }

    /// The refusals of `dump_with`, on trees with little more than what tells
    /// their systems; all but `SteamOS`'s, which needs its two slots' disk, and
    /// `check_supported`'s, which is in `refused_systems_and_disks`.
    #[cfg(target_os = "linux")]
    #[test]
    fn the_refusals_stop_the_dump() {
        // autorewritten
        use crate::osrel::tests::{DEEPIN, TINYHAT, UBUNTU_CORE};
        use crate::puppy::tests::SPECS;
        const NUTS: &str = "/usr/libexec/nuts-helper\0";
        const SOLUS: &str = "/var/lib/eopkg/package/clr-boot-manager-3.6.0-39/metadata.xml";
        const COMPOSEFS: &str = "22 1 0:27 / / ro,relatime - overlay composefs:ab ro\n";
        const RELEASE: &str = "/etc/os-release";
        const EASY: &str = "DISTRO_NAME_NORMAL='EasyOS'\nDISTRO_VERSION='7.5.3'\n";
        const SLACKWARE: &str = "ID=slackware\nVERSION_ID=15.0\nVERSION_CODENAME=current\n";
        const KDE: &str = "ID=kde-linux\nVERSION_ID=202611270255\n";
        const UKI: &str = "[Target]\nType=regular-file\nPath=/EFI/Linux\nPathRelativeTo=boot\nMatchPattern=kde-linux_@v.efi\n";
        let refusal = |files: &[(&str, &str)], source: Option<SourceChroot>| {
            let t = Tree::new("dl-chain");
            for (path, text) in files {
                t.file(path, text);
            }
            let sys = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
            dump(&sys.with_source(source)).map(|v| v.compact())
        };
        #[rustfmt::skip]
        let cases = [
            (RELEASE, UBUNTU_CORE, "/x", "", "Ubuntu Core: no partition is named ubuntu-seed"),
            (RELEASE, TINYHAT, "/x", "", "Tiny Hat: no XFS file system labelled TINYHAT"),
            (RELEASE, "ID=arch\n", "/usr/lib/tinyhat/persist", "", "of its own (ID=arch): Tiny Hat 1.0.6"),
            (RELEASE, "", "/usr/lib/tinyhat/persist", "", "of its own (ID=): Tiny Hat 1.0.6"),
            ("/etc/DISTRO_SPECS", SPECS, "/etc/rc.d/PUPSTATE", "PUPMODE=13\n", "Puppy: PUPMODE 13"),
            (RELEASE, "ID=zimaos\nVERSION_ID=1.8.1\n", "/x", "", "ZimaOS: no disk here carries"),
            ("/etc/DISTRO_SPECS", EASY, "/etc/rc.d/PUPSTATE", "PUPMODE=2\n", "EasyOS: the kernel's command line has no wkg_uuid="),
            (RELEASE, KDE, "/usr/lib/sysupdate.d/50-uki.transfer", UKI, "this is KDE Linux, but no sysupdate transfer has MatchPattern="),
            (RELEASE, DEEPIN, "/x", "", "this deepin isn't the immutable one"),
            (RELEASE, "ID=nitrux\nVERSION_ID=\"7.0.0\"\n", "/proc/900/cmdline", NUTS, "Nitrux: nothing is mounted at /"),
            (RELEASE, "ID=solus\nVERSION_ID=\"4.9\"\n", SOLUS, "<PISI/>", "Solus keeps its ESP out of fstab"),
            (RELEASE, SLACKWARE, "/proc/sys/kernel/arch", "aarch64\n", "this is Slackware -current on aarch64"),
            (RELEASE, "ID=debian\nVERSION_ID=\"13\"\n", "/proc/self/mountinfo", COMPOSEFS, "bootc's own composefs backend"),
        ];
        for (at, os, path, text, why) in cases {
            let e = refusal(&[(at, os), (path, text)], None).expect_err(why);
            assert!(e.contains(why), "{why}: {e}");
        }
        // A boot environment that source open mounted and the dump doesn't list.
        let debian = [("/etc/os-release", "ID=debian\nVERSION_ID=\"13\"\n")];
        let mut source = SourceChroot::default();
        refusal(&debian, Some(source.clone())).unwrap();
        let mut old = TreeBe::default();
        (old.dataset, old.path) = ("rpool/ROOT/old".into(), "/run/bko-be/old".into());
        source.tree_bes.push(old);
        let e = refusal(&debian, Some(source)).unwrap_err();
        assert!(e.contains("rpool/ROOT/old at /run/bko-be/old"), "{e}");
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn sysroot_dump_is_the_report_text() {
        // autorewritten
        let t = debian("dl-sysroot");
        // An ESP that isn't mounted: a warning.
        t.file("/etc/fstab", "LABEL=ESP /boot/efi vfat defaults 0 1\n");
        let mut warned = names(&["old"]);
        let pretty = dump_layout_warned(&of(&t), &mut warned).unwrap();
        assert!(!warned.is_empty());
        assert!(pretty.starts_with("{\n  \"format\": \"bko-holt\",\n  \"schema\": 1,\n"));
        let mut req = of(&t);
        req.compact = true;
        let compact = dump_layout(&req).unwrap();
        assert!(compact.ends_with("}\n") && compact.lines().count() == 1);
        // The same report but for its time.
        let report = |text: &str| {
            let mut v = json::parse(text).unwrap();
            v.put("generated", Value::Null);
            v
        };
        assert_eq!(report(&pretty), report(&compact));
        assert_eq!(report(&pretty).get("warnings"), Some(&Value::from(warned)));
    }

    /// A recovery key in a file whose text the dump copies (the kernel
    /// version string) never reaches the layout, indented or compact.
    #[cfg(target_os = "linux")]
    #[test]
    fn recovery_keys_are_scrubbed() {
        // autorewritten
        let key = "12345-00001-65535-00256-54321-00000-11111-22222";
        let t = debian("dl-scrub");
        t.file("/proc/sys/kernel/version", format!("#1 SMP {key}\n"));
        for compact in [false, true] {
            let text = dump_layout(&DumpRequest { compact, ..of(&t) }).unwrap();
            assert!(text.contains("#1 SMP <recovery-key>"), "{text}");
            assert!(!text.contains(key), "{text}");
        }
    }
}
