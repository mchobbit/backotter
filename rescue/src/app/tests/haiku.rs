//! Haiku's secrets in a RAM file system bko-rescue mounts (holt-json.md,
//! "Secrets" step 1; ui.md's open question 4): `haiku_ram`'s steps with
//! the fake system's `mount`, the devices given as a mount would change
//! them.  No real mount: the Mac's tests aren't root, and Haiku isn't here.

use super::*;
use std::cell::Cell;
use std::ffi::OsString;

/// `haiku_ram` on BASE, its `mount` run through the fake system as RealSys
/// starts a command; DEV is BASE's device (its parent's is 1), and a
/// mount that ends 0 moves it to 2 when TAKES.
fn ram(t: &mut T, base: &Path, mounted: &Cell<bool>, takes: bool) -> Result<(), String> {
    let dev = |p: &Path| -> Option<u64> { Some(if p == base && mounted.get() { 2 } else { 1 }) };
    let sys = &mut t.app.sys;
    let mut run = |argv: &[String]| -> Result<(), String> {
        let c = Cmd::new(Path::new("/bin/mount"), argv.iter().map(OsString::from).collect());
        let o = wait(sys.start(c), &mut **sys);
        if o.code == Some(0) {
            mounted.set(takes);
            Ok(())
        } else {
            Err(format!("mount failed: {}", String::from_utf8_lossy(&o.stderr).trim()))
        }
    };
    haiku_ram(base, &dev, &mut run)
}

fn mounts(t: &T) -> Vec<String> {
    t.seen.borrow().ran.iter().map(|(l, _, _)| l.clone()).filter(|l| l.contains("mount")).collect()
}

#[test]
fn haiku_mounts_its_ram_file_system_once_and_marks_it() {
    let mut t = tt("stick-three", "lovelace");
    let base = t.base.0.join("var-run").join("bko-rescue");
    fs::create_dir(t.base.0.join("var-run")).unwrap();
    let mounted = Cell::new(false);
    ram(&mut t, &base, &mounted, true).unwrap();
    assert_eq!(mounts(&t), [format!("/bin/mount -t ramfs {}", base.display())]);
    assert_eq!(fs::metadata(&base).unwrap().permissions().mode() & 0o777, 0o700);
    let mark = fs::metadata(base.join(crate::secret::RAMFS_MARK)).unwrap();
    assert!(mark.is_file() && mark.permissions().mode() & 0o777 == 0o600);
    // A later bko-rescue: its own mount is taken as it is, no second one.
    ram(&mut t, &base, &mounted, true).unwrap();
    assert_eq!(mounts(&t).len(), 1);
    // A session goes on it as anywhere.
    assert!(Session::new(&base).is_ok());
}

#[test]
fn haiku_writes_no_secret_without_its_ram_file_system() {
    // mount fails: refused, with mount's own words, and nothing marked.
    let mut t = tt("stick-three", "lovelace");
    t.seen.borrow_mut().mount_fails = true;
    let base = t.base.0.join("bko-rescue");
    let mounted = Cell::new(false);
    let e = ram(&mut t, &base, &mounted, true).unwrap_err();
    assert!(e.contains("can't read superblock"), "{e}");
    assert!(!base.join(crate::secret::RAMFS_MARK).exists());

    // mount ends 0 but nothing is mounted there: refused.
    let mut t = tt("stick-three", "lovelace");
    let base = t.base.0.join("bko-rescue");
    let e = ram(&mut t, &base, &Cell::new(false), false).unwrap_err();
    assert!(e.contains("still on the disk's file system"), "{e}");
    assert!(!base.join(crate::secret::RAMFS_MARK).exists());

    // Something else mounted there (no mark): refused, mount never run.
    let mut t = tt("stick-three", "lovelace");
    let base = t.base.0.join("bko-rescue");
    let e = ram(&mut t, &base, &Cell::new(true), true).unwrap_err();
    assert!(e.contains("another file system is mounted"), "{e}");
    assert!(mounts(&t).is_empty());

    // A mark on the disk's own file system is no mount of ours: mounted.
    let mut t = tt("stick-three", "lovelace");
    let base = t.base.0.join("bko-rescue");
    fs::create_dir(&base).unwrap();
    fs::write(base.join(crate::secret::RAMFS_MARK), b"").unwrap();
    let mounted = Cell::new(false);
    ram(&mut t, &base, &mounted, true).unwrap_err();
    assert_eq!(mounts(&t).len(), 1);
}
