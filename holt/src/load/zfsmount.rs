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

    const BE: &str = "rpool/ROOT/oi-2026:11:14";
    const AT: &str = "/be/oi-2026:11:14";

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

    #[test]
    fn arguments() {
        for (a, want) in [
            (&["-r", BE, AT][..], req(true, BE, AT)),
            (&[BE, AT], req(false, BE, AT)),
            (&[BE, "/var/run/"], req(false, BE, "/var/run")),
            (&["-r", "rpool", "/a//"], req(true, "rpool", "/a")),
            // Names all the same.
            (
                &[".a-/b", "/.a/..b/c./@"],
                req(false, ".a-/b", "/.a/..b/c./@"),
            ),
            (
                &["-r", " a b /", "/a b/.../ c "],
                req(true, " a b /", "/a b/.../ c "),
            ),
        ] {
            assert_eq!(parse_args(&args(a)), Ok(want), "{a:?}");
        }

        let refused = |a: &[&str], want: &str| {
            assert_eq!(parse_args(&args(a)), Err(want.to_string()), "{a:?}");
        };
        // Their number is looked at first.
        let usage = "usage: bko-holt zfs-mount [-r] DATASET DIR";
        assert_eq!(USAGE, usage);
        for a in [
            &[][..],
            &["-r"],
            &["--help"],
            &[BE],
            &["-r", BE],
            &["-r", BE, AT, "x"],
            &["-r", "-r", BE, AT],
            &["-x", BE, AT],
            &["-rx", BE, AT],
            &[BE, "-r", AT],
            &[BE, AT, "-r"],
            &["-r", "\0"],
            &["", "", "\0"],
        ] {
            refused(a, usage);
        }
        // Then a NUL, in either.
        for [dataset, dir] in [["a\0/x", AT], [BE, "/a\0"], ["@\0", ""], ["", "\0"]] {
            let want = format!("a NUL in an argument\n{usage}");
            refused(&[dataset, dir], &want);
            refused(&["-r", dataset, dir], &want);
        }
        // Then the dataset.
        for dataset in ["", "-x", "/rpool", "rpool/ROOT/be@snap", "a\"@"] {
            let want = format!("{dataset:?} isn't a dataset's name\n{usage}");
            refused(&["-r", dataset, AT], &want);
            refused(&[dataset, "/"], &want);
        }
        let twice = format!("\"-r\" isn't a dataset's name\n{usage}");
        refused(&["-r", "-r", AT], &twice);
        // Then the directory, shown as it was given.
        for dir in [
            "/", "//", "", "a/b", " /a", "/a/../b", "/a/./b/", "/a//b", "//a", "/a/..", "/..",
            "/.\t/./", "/a/b/..",
        ] {
            let want = format!(
                "{dir:?} isn't a directory to mount on (an absolute path other than /, without . or ..)\n{usage}"
            );
            refused(&[BE, dir], &want);
        }
    }

    /// /etc/mnttab of a machine booted from openindiana-1, with a BE mounted
    /// for a backup, one by beadm and one read-write; then a mount on top of
    /// another, a dataset mounted twice, and options, a type and a directory
    /// that are nearly those looked for.
    const MNTTAB: &str = "\
rpool/ROOT/openindiana-1\t/\tzfs\tdev=4010002\t0
swap\t/var/run\ttmpfs\txattr,dev=8900003\t0
rpool/ROOT/oi-2026:11:14\t/be/oi-2026:11:14\tzfs\tro,nodevices,nosetuid,noexec,xattr,dev=4010009\t0
rpool/ROOT/old\t/mnt/old\tzfs\trw,devices,setuid,dev=401000a\t0
rpool/ROOT/rw\t/be/rw\tzfs\trw,devices,setuid,dev=401000b\t0
tank/under\t/top\tzfs\trw\t0
tank/over\t/top\tzfs\txattr,ro\t0
tank/twice\t/t1\tzfs\trw\t0
tank/twice\t/t2\tzfs\tro\t0
tank/near\t/near\tzfs\trox,xrw,xro,rwx,ro=x,rw=x, ro,rw \t0
tank/zfsx\t/zfsx\tzfsx\trw\t0
tank/slash\t/slash/\tzfs\trw\t0
";

    #[test]
    fn what_mnttab_says() {
        // The mount asked for, and what comes of it.
        for row in [
            "ro rpool/ROOT/new /be/new: to do",
            "rw rpool/ROOT/new /be: to do",
            "ro rpool/ROOT /var/run/new: to do",
            "ro rpool/ROOT/old/var /mnt/old/var: to do",
            "rw tank/new /TOP: to do",
            "rw tank/new /slash: to do",
            // A second run.
            "ro rpool/ROOT/oi-2026:11:14 /be/oi-2026:11:14: done",
            "rw rpool/ROOT/rw /be/rw: done",
            "ro tank/over /top: done",
            "rw tank/twice /t1: done",
            "ro tank/twice /t2: done",
            // Its options say neither ro nor rw.
            "ro tank/near /near: done",
            "rw tank/near /near: done",
            // The other kind.
            "ro rpool/ROOT/rw /be/rw: rpool/ROOT/rw is mounted at /be/rw already, but rw: umount it first",
            "rw rpool/ROOT/oi-2026:11:14 /be/oi-2026:11:14: rpool/ROOT/oi-2026:11:14 is mounted at /be/oi-2026:11:14 already, but ro: umount it first",
            "rw tank/over /top: tank/over is mounted at /top already, but ro: umount it first",
            // Elsewhere: the first place is named, and only zfs counts.
            "ro rpool/ROOT/old /be/old: rpool/ROOT/old is mounted at /mnt/old already",
            "rw tank/twice /t3: tank/twice is mounted at /t1 already",
            "ro tank/zfsx /new: to do",
            // Something else at DIR, which goes before the dataset elsewhere.
            "ro rpool/ROOT/new /be/oi-2026:11:14: rpool/ROOT/oi-2026:11:14 (zfs) is mounted at /be/oi-2026:11:14 already",
            "ro rpool/ROOT/new /var/run: swap (tmpfs) is mounted at /var/run already",
            "ro rpool/ROOT/old /var/run: swap (tmpfs) is mounted at /var/run already",
            "rw tank/under /top: tank/over (zfs) is mounted at /top already",
            "rw tank/zfsx /zfsx: tank/zfsx (zfsx) is mounted at /zfsx already",
        ] {
            let (mount, want) = row.split_once(": ").unwrap();
            let [kind, dataset, dir] = mount.split(' ').collect::<Vec<_>>()[..] else {
                panic!("{row}");
            };
            let r = req(kind == "ro", dataset, dir);
            let want = match want {
                "to do" => Ok(false),
                "done" => Ok(true),
                why => Err(why.to_string()),
            };
            assert_eq!(already_mounted(MNTTAB, &r), want, "{row}");
        }
        assert_eq!(already_mounted("", &req(true, BE, AT)), Ok(false));
    }

    #[test]
    fn flags_and_options() {
        let (ro, rw) = (req(true, BE, AT), req(false, BE, AT));
        assert_eq!((MS_RDONLY, MS_OPTIONSTR, OPT_LEN), (0x1, 0x100, 1024));
        assert_eq!((flags(&ro), flags(&rw)), (0x101, 0x100));
        assert_eq!(RO_OPTIONS, "ro,nodevices,nosetuid,noexec");
        let mut want = [0; 1024];
        assert_eq!(option_buffer(&rw), want);
        want[..28].copy_from_slice(b"ro,nodevices,nosetuid,noexec");
        assert_eq!(option_buffer(&ro), want);
    }

    /// Everything `main` prints, and its exit status, where it stops before
    /// it looks at mnttab: on illumos nothing here gets as far as that.
    #[test]
    fn main_prints_and_exits() {
        // Set for the processes this starts: main's arguments there, a line each.
        const CHILD: &str = "BKO_HOLT_TEST_ZFS_MOUNT_MAIN";
        // Printed first: what stands before it is the test harness's.
        const MARK: &str = "=== zfs-mount main ===\n";
        // Not there, so that not even a broken `main` could mount it.
        const RW: &str = "no-such-pool/be\n/no-such-dir/be";
        if let Ok(args) = std::env::var(CHILD) {
            let args: Vec<String> = args.lines().map(String::from).collect();
            print!("{MARK}");
            eprint!("{MARK}");
            std::process::exit(main(&args).into());
        }
        let (_, module) = module_path!().split_once("::").unwrap();
        let check = |args: &str, no_commit: Option<&str>, want: &str| {
            let mut child = std::process::Command::new(std::env::current_exe().unwrap());
            child
                .args(["--exact", &format!("{module}::main_prints_and_exits")])
                .args(["--nocapture", "--test-threads", "1"])
                .env(CHILD, args)
                .env_remove("BKO_HOLT_NO_COMMIT")
                .envs(no_commit.map(|v| ("BKO_HOLT_NO_COMMIT", v)));
            let o = child.output().unwrap();
            let [out, err] = [o.stdout, o.stderr].map(|text| {
                let text = String::from_utf8(text).unwrap();
                text.rsplit_once(MARK).expect("no mark").1.to_string()
            });
            let why = format!("{args:?} {no_commit:?}");
            assert_eq!(o.status.code(), Some(2), "{why}: {err}");
            let want = format!("bko-holt zfs-mount: {want}\n");
            assert_eq!([out, err], ["", &want], "{why}");
        };

        let locked = "BKO_HOLT_NO_COMMIT is set (a dry run), so nothing is written";
        // The arguments come before the lock, and the lock before the system.
        check("", None, USAGE);
        check("no-such-pool/be", Some("1"), USAGE);
        let no_dataset = format!("\"@\" isn't a dataset's name\n{USAGE}");
        check("@\n/no-such-dir/be", Some("1"), &no_dataset);
        check(RW, Some("1"), locked);
        if !cfg!(target_os = "illumos") {
            let elsewhere =
                "illumos only (elsewhere mount does this: `mount -t zfs -o zfsutil` on Linux)";
            check(RW, None, elsewhere);
            check(RW, Some("0"), elsewhere);
            let ro = format!("-r\n{RW}");
            check(&ro, None, elsewhere);
            check(&ro, Some("1"), elsewhere);
        }
    }
}
