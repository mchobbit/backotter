//! `bko-holt zfs-mount [-r] DATASET DIR`: mounts a boot environment's dataset
//! at DIR, whatever its mountpoint property says.  illumos only.  It is not in
//! the usage, but README.md has it, as the dump's `storage.backup_sources`
//! hints name it.
//!
//! illumos' own commands won't do.  `mount -F zfs` refuses a dataset whose
//! mountpoint isn't `legacy`, and `beadm mount` mounts read-write and changes
//! the property.  That refusal is the command's, not the kernel's, so this
//! calls mount(2) itself, as libzfs does.  No property is changed, and a plain
//! `umount DIR` takes the mount off.
//!
//! With `-r` the mount is a backup's: read-only, without devices, setuid or
//! exec.  Nothing is written, so it isn't one of main.rs's writing helpers.
//! Without `-r` it is read-write, load's for the restore, and refused under
//! `BKO_HOLT_NO_COMMIT`.
//!
//! DATASET already at DIR is success (a second run), but an error if the mount
//! there says that it is the other kind (`ro` or `rw`).  One that says neither
//! passes, and nodevices, nosetuid and noexec aren't compared.  DATASET mounted
//! elsewhere, or anything else mounted at DIR, is an error.
//!
//! Exit status: 0 mounted, 1 refused or failed, 2 bad arguments, the
//! `BKO_HOLT_NO_COMMIT` refusal, or not illumos.

use super::jsonout;
use crate::bytes::read_to_string_bounded;
use crate::other::illumos::parse_mnttab;
use std::io;
use std::os::raw::c_int;
use std::path::Path;

const USAGE: &str = "usage: bko-holt zfs-mount [-r] DATASET DIR";

/// mount(2)'s flag for a read-only mount (illumos' sys/mount.h).
pub const MS_RDONLY: c_int = 0x1;
/// mount(2)'s flag for options handed over as a string.
pub const MS_OPTIONSTR: c_int = 0x100;
/// The size of mount(2)'s option buffer (`MAX_MNTOPT_STR`): the kernel
/// writes the options it took back into it.
pub const OPT_LEN: usize = 1024;
/// A backup's mount options, as mount(2) and `mount -F zfs -o` take them.
pub const RO_OPTIONS: &str = "ro,nodevices,nosetuid,noexec";

/// What to mount where.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Request {
    pub read_only: bool,
    pub dataset: String,
    /// As mnttab would have it (`plain_dir`).
    pub dir: String,
}

/// DIR as mnttab would have it, without a trailing slash; None unless it is
/// absolute, not `/`, and each of its components is a name.
fn plain_dir(dir: &str) -> Option<&str> {
    let dir = dir.trim_end_matches('/');
    let mut names = dir.strip_prefix('/')?.split('/');
    names
        .all(|name| !matches!(name, "" | "." | ".."))
        .then_some(dir)
}

/// The command's arguments; an error ends with the usage.
fn parse_args(args: &[String]) -> Result<Request, String> {
    // autorewritten
    let (read_only, operands) = match args {
        [flag, operands @ ..] if flag == "-r" => (true, operands),
        _ => (false, args),
    };
    let [dataset, dir] = operands else {
        return Err(USAGE.to_string());
    };
    let refused = |why: String| Err(format!("{why}\n{USAGE}"));
    if operands.iter().any(|a| a.contains('\0')) {
        return refused("a NUL in an argument".to_string());
    }
    if dataset.is_empty() || dataset.starts_with(['-', '/']) || dataset.contains('@') {
        return refused(format!("{dataset:?} isn't a dataset's name"));
    }
    let Some(dir) = plain_dir(dir) else {
        return refused(format!(
            "{dir:?} isn't a directory to mount on \
             (an absolute path other than /, without . or ..)"
        ));
    };
    Ok(Request {
        read_only,
        dataset: dataset.clone(),
        dir: dir.to_string(),
    })
}

/// Whether R's mount is there already, going by MNTTAB (/etc/mnttab's text),
/// so that there's nothing to do; an error when something mounted now stands
/// in its way.
fn already_mounted(mnttab: &str, r: &Request) -> Result<bool, String> {
    // autorewritten
    let mounts = parse_mnttab(mnttab);
    let is_ours = |special: &str, fstype: &str| fstype == "zfs" && special == r.dataset;

    // Mounts at one directory cover each other: the last is the one in sight.
    if let Some((special, at, fstype, options)) = mounts.iter().rfind(|m| m.1 == r.dir) {
        if !is_ours(special, fstype) {
            return Err(format!("{special} ({fstype}) is mounted at {at} already"));
        }
        // In a read-only mount a restore would fail; a read-write one doesn't
        // give a backup the protection it asks for.  (The other options aren't
        // looked at, and options that name neither ro nor rw pass.)
        let unwanted = if r.read_only { "rw" } else { "ro" };
        if options.split(',').any(|option| option == unwanted) {
            return Err(format!(
                "{special} is mounted at {at} already, but {unwanted}: umount it first"
            ));
        }
        return Ok(true);
    }

    match mounts.iter().find(|m| is_ours(&m.0, &m.2)) {
        Some((dataset, at, ..)) => Err(format!("{dataset} is mounted at {at} already")),
        None => Ok(false),
    }
}

/// mount(2)'s flags for R.
pub fn flags(r: &Request) -> c_int {
    if r.read_only {
        MS_OPTIONSTR | MS_RDONLY
    } else {
        MS_OPTIONSTR
    }
}

// `option_buffer` has room for the options and a NUL.
const _: () = assert!(RO_OPTIONS.len() < OPT_LEN);

/// mount(2)'s option buffer for R: its options (none for a read-write
/// mount), then NULs to the end.
pub fn option_buffer(r: &Request) -> [u8; OPT_LEN] {
    let options = if r.read_only { RO_OPTIONS } else { "" };
    let mut buf = [0; OPT_LEN];
    buf[..options.len()].copy_from_slice(options.as_bytes());
    buf
}

/// mount(2) for R.
#[cfg(target_os = "illumos")]
fn mount(r: &Request) -> io::Result<()> {
    // autorewritten
    use std::ffi::CString;
    use std::os::raw::c_char;
    // SAFETY: mount(2)'s signature in illumos' sys/mount.h, variadic after
    // the flags.
    unsafe extern "C" {
        #[link_name = "mount"]
        fn mount2(spec: *const c_char, dir: *const c_char, mflag: c_int, ...) -> c_int;
    }
    let spec = CString::new(r.dataset.as_str())?;
    let dir = CString::new(r.dir.as_str())?;
    let mut options = option_buffer(r);
    // SAFETY: after the flags come the arguments that MS_OPTIONSTR calls for,
    // each of its C type: fstype, dataptr, datalen, optptr, optlen.  The
    // strings are NUL-terminated and outlive the call, there is no data
    // (NULL, 0), and the option buffer is writable and as long as it says.
    let status = unsafe {
        mount2(
            spec.as_ptr(),
            dir.as_ptr(),
            flags(r),
            c"zfs".as_ptr(),
            std::ptr::null::<c_char>(),
            0 as c_int,
            options.as_mut_ptr().cast::<c_char>(),
            OPT_LEN as c_int,
        )
    };
    if status == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

/// Only illumos has the call; `main` stops before it elsewhere.
#[cfg(not(target_os = "illumos"))]
fn mount(_: &Request) -> io::Result<()> {
    Err(io::ErrorKind::Unsupported.into())
}

/// Mounts what R asks for, unless it is mounted already.
fn run(r: &Request) -> Result<(), String> {
    let mnttab = read_to_string_bounded(Path::new("/etc/mnttab"), 16 << 20)
        .map_err(|e| format!("/etc/mnttab: {e}"))?;
    if already_mounted(&mnttab, r)? {
        return Ok(());
    }
    mount(r).map_err(|e| format!("{} at {}: {e}", r.dataset, r.dir))
}

/// `bko-holt zfs-mount [-r] DATASET DIR`.  Gives its exit status.
pub fn main(args: &[String]) -> u8 {
    // autorewritten
    let failed = |status: u8, why: &str| {
        eprintln!("bko-holt zfs-mount: {why}");
        status
    };
    let r = match parse_args(args) {
        Ok(r) => r,
        Err(e) => return failed(2, &e),
    };
    if !r.read_only && jsonout::no_commit().is_some() {
        eprintln!("{}", jsonout::helper_refusal("zfs-mount"));
        return 2;
    }
    if !cfg!(target_os = "illumos") {
        eprintln!(
            "bko-holt zfs-mount: illumos only (elsewhere mount does this: `mount -t zfs -o zfsutil` on Linux)"
        );
        return 2;
    }
    match run(&r) {
        Ok(()) => 0,
        Err(e) => failed(1, &e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(a: &[&str]) -> Vec<String> {
        a.iter().map(ToString::to_string).collect()
    }

    fn req(read_only: bool, dataset: &str, dir: &str) -> Request {
        Request {
            read_only,
            dataset: dataset.into(),
            dir: dir.into(),
        }
    }

    const BE: &str = "rpool/ROOT/openindiana-2026:11:14";
    const AT: &str = "/var/run/bko-be/openindiana-2026:11:14";

    #[test]
    fn arguments() {
        assert_eq!(parse_args(&args(&["-r", BE, AT])), Ok(req(true, BE, AT)));
        assert_eq!(
            parse_args(&args(&[BE, &format!("{AT}/")])),
            Ok(req(false, BE, AT))
        );
        for bad in [
            &[][..],
            &["-r"],
            &["--help"],
            &[BE],
            &["-r", BE],
            &["-r", BE, AT, "x"],
            &["-x", BE, AT],
            &[BE, "-r", AT],
            &["", AT],
            &["-r", "-r", AT],
            &["/rpool", AT],
            &["rpool/ROOT/be@snap", AT],
            &[BE, "/"],
            &[BE, ""],
            &[BE, "var/run"],
            &[BE, "/var/../run"],
            &[BE, "/var//run"],
            &["rpool\0/x", AT],
            &[BE, "/var/run\0"],
        ] {
            let e = parse_args(&args(bad)).unwrap_err();
            assert!(e.ends_with(USAGE), "{bad:?}: {e}");
        }
    }

    /// /etc/mnttab of a machine booted from openindiana-1, with a BE
    /// mounted for a backup, one by beadm and one read-write.
    fn mnttab() -> String {
        format!(
            "rpool/ROOT/openindiana-1\t/\tzfs\tdev=4010002\t0\n\
             swap\t/var/run\ttmpfs\txattr,dev=8900003\t0\n\
             {BE}\t{AT}\tzfs\tro,nodevices,nosetuid,nonbmand,noexec,xattr,atime,dev=4010009\t0\n\
             rpool/ROOT/old\t/mnt/old\tzfs\trw,devices,setuid,dev=401000a\t0\n\
             rpool/ROOT/rw\t/var/run/bko-be/rw\tzfs\trw,devices,setuid,dev=401000b\t0\n"
        )
    }

    #[test]
    fn what_mnttab_says() {
        let t = mnttab();
        let at = |r: &Request| already_mounted(&t, r);
        assert_eq!(
            at(&req(true, "rpool/ROOT/new", "/var/run/bko-be/new")),
            Ok(false)
        );
        // A second run.
        assert_eq!(at(&req(true, BE, AT)), Ok(true));
        let rw = req(false, "rpool/ROOT/rw", "/var/run/bko-be/rw");
        assert_eq!(at(&rw), Ok(true));
        for (r, want) in [
            (
                req(true, "rpool/ROOT/rw", "/var/run/bko-be/rw"),
                "rpool/ROOT/rw is mounted at /var/run/bko-be/rw already, but rw: umount it first"
                    .to_string(),
            ),
            (
                req(false, BE, AT),
                format!("{BE} is mounted at {AT} already, but ro: umount it first"),
            ),
            (
                req(true, "rpool/ROOT/old", "/var/run/bko-be/old"),
                "rpool/ROOT/old is mounted at /mnt/old already".to_string(),
            ),
            (
                req(true, "rpool/ROOT/new", AT),
                format!("{BE} (zfs) is mounted at {AT} already"),
            ),
            (
                req(true, "rpool/ROOT/new", "/var/run"),
                "swap (tmpfs) is mounted at /var/run already".to_string(),
            ),
        ] {
            assert_eq!(at(&r), Err(want), "{r:?}");
        }
    }

    #[test]
    fn flags_and_options() {
        let (ro, rw) = (req(true, BE, AT), req(false, BE, AT));
        assert_eq!((flags(&ro), flags(&rw)), (0x101, 0x100));
        let b = option_buffer(&ro);
        assert_eq!(b.len(), 1024);
        assert!(b.starts_with(b"ro,nodevices,nosetuid,noexec\0"));
        assert!(option_buffer(&rw).iter().all(|&x| x == 0));
    }
}
