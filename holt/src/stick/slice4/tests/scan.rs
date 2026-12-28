//! `StickHost`: bko-rescue's list of the backups on slice 4.  The tests'
//! names begin with the promise they hold (docs/design/stick-promises.md).

use super::super::scan::{BUSY, StickHost, words};
use super::*;
use crate::backupstore::scan::{KEPT, Released, release, release_all, scan};

const ID: &str = "root-5f3a";

impl Lab {
    /// A stick with two backups of one PC on it.
    fn with_backups() -> Self {
        let lab = Self::new(16);
        let store = lab.open(false).unwrap();
        let top = lab.tree.p(AT);
        let m = top.join("backotter/machines").join(ID);
        std::fs::create_dir_all(m.join("repo")).unwrap();
        for (p, text) in [
            (
                top.join("backotter/store.json"),
                r#"{"format":"backotter-store","schema":1}"#,
            ),
            (m.join("repo/config"), "x"),
            (m.join("README.txt"), "Machine:     beastie, FreeBSD 15.1\n"),
            (
                m.join("backups.txt"),
                "bko2612261000  checked  beastie  1a2b3c4d\nbko2612271000  unchecked  beastie  5e6f7a8b\n",
            ),
        ] {
            std::fs::write(p, text).unwrap();
        }
        store.close(&lab.sys()).unwrap();
        lab.restart(Left::All);
        lab
    }

    fn root(&self) -> PathBuf {
        std::fs::canonicalize(self.tree.root()).unwrap().join("run")
    }

    fn host(&self) -> StickHost {
        StickHost::new(self.sys(), &self.root())
    }

    fn scan(&self, tty: &str) -> Result<Value, String> {
        scan(&mut self.host(), &self.root().join(tty), true)
    }

    fn mounted(&self) -> Vec<(String, String)> {
        let st = self.st.borrow();
        st.mounts
            .iter()
            .map(|m| (m.0.clone(), m.1.clone()))
            .collect()
    }
}

fn repo(v: &Value) -> PathBuf {
    let s = v.arr_at(&["stores"]);
    assert_eq!(s.len(), 1, "{}", v.pretty());
    assert_eq!(s[0].get_bool("read_only"), Some(true));
    let m = s[0].arr_at(&["machines"]);
    assert_eq!(m.len(), 1);
    assert_eq!(m[0].get_str("hostname"), Some("beastie"));
    m[0].get_str("repo").unwrap().into()
}

#[test]
fn w19_w23_the_backups_are_listed_by_computer_and_nothing_is_written() {
    let lab = Lab::with_backups();
    let v = lab.scan("ttyv0").unwrap();
    let s = v.arr_at(&["stores"]);
    let m = s[0].arr_at(&["machines"]);
    assert_eq!(m[0].get_u64("backups"), Some(2));
    assert_eq!(m[0].get_u64("checked"), Some(1));
    assert_eq!(s[0].get_str("device"), Some("/dev/da0s4"));
    assert_eq!(s[0].str_at(&["disk", "serial"]), Some("STICK0"));
    let r = repo(&v);
    assert!(r.join("config").is_file() && r.starts_with(lab.root().join("ttyv0")));
    let did = release(&mut lab.host(), &lab.root().join("ttyv0"), Some(&r)).unwrap();
    assert_eq!(did[0].1, Released::Kept);
    release(&mut lab.host(), &lab.root().join("ttyv0"), None).unwrap();
    lab.nothing_written();
    // By its place on the stick, never by a name another stick has too; and
    // no fsck, which writes.
    let st = lab.st.borrow();
    assert!(!st.calls.iter().any(|c| c.contains("ufs/BKOBACKUP")));
    assert!(!st.calls.iter().any(|c| c.starts_with("fsck")));
}

#[test]
fn w9_backups_are_read_after_a_power_cut_without_a_repair() {
    let lab = Lab::with_backups();
    lab.st.borrow_mut().dirty = true;
    repo(&lab.scan("ttyv0").unwrap());
    assert!(lab.st.borrow().dirty, "it was repaired");
    assert_eq!(lab.st.borrow().steps, 0);
}

#[test]
fn w20_a_new_image_over_the_stick_keeps_the_older_backups_for_a_restore() {
    let lab = Lab::with_backups();
    lab.reflash();
    let sector = lab.sector0();
    let v = lab.scan("ttyv0").unwrap();
    assert_eq!(
        v.arr_at(&["stores"])[0].get_str("device"),
        Some("/dev/da0.nop")
    );
    let r = repo(&v);
    assert!(r.join("config").is_file());
    // The other console, at the same time.
    repo(&lab.scan("ttyu0").unwrap());
    assert_eq!(lab.calls("gnop create"), 1);
    release_all(&mut lab.host()).unwrap();
    assert!(!lab.tree.p("/dev/da0.nop").exists(), "left behind");
    lab.nothing_written();
    assert_eq!(
        lab.sector0(),
        sector,
        "the table is the next backup's to write"
    );
}

#[test]
fn two_consoles_read_the_same_backups_and_the_backup_gets_them_back() {
    let lab = Lab::with_backups();
    let (a, b) = (lab.scan("ttyv0").unwrap(), lab.scan("ttyu0").unwrap());
    assert!(repo(&a).join("config").is_file() && repo(&b).join("config").is_file());
    let first = lab.mounted()[0].1.clone();
    assert_eq!(lab.mounted()[1].0, first, "not a nullfs mount of the first");
    // The first can't go while the other stands on it, and says why at once.
    let (v0, u0) = (lab.root().join("ttyv0"), lab.root().join("ttyu0"));
    let did = release(&mut lab.host(), &v0, None).unwrap();
    assert!(
        matches!(&did[0].1, Released::Busy(w) if w.contains("another console")),
        "{did:?}"
    );
    // Looked at again, each console finds its own.
    assert_eq!(repo(&lab.scan("ttyv0").unwrap()), repo(&a));
    assert_eq!(repo(&lab.scan("ttyu0").unwrap()), repo(&b));
    assert_eq!(lab.mounted().len(), 2);
    // A backup refuses while they are there...
    assert_eq!(lab.look(false).unwrap_err().code, "mounted");
    // ...and gets the stick once they are put away.
    assert_eq!(release_all(&mut lab.host()).unwrap().len(), 2);
    assert_eq!(lab.mounted(), []);
    assert_eq!(lab.look(false).unwrap().state(), &State::Ours);
    assert!(!u0.join("da0s4").exists());
}

#[test]
fn a_restores_backups_are_never_taken_away_by_a_backup() {
    let lab = Lab::with_backups();
    let v = lab.scan("ttyu0").unwrap();
    let u0 = lab.root().join("ttyu0");
    release(&mut lab.host(), &u0, Some(&repo(&v))).unwrap();
    assert!(u0.join(KEPT).exists());
    lab.scan("ttyv0").unwrap();
    let e = release_all(&mut lab.host()).unwrap_err();
    assert!(e.contains("on ttyu0"), "{e}");
    assert_eq!(lab.mounted().len(), 2, "nothing was unmounted");
    // The restore is over.
    release(&mut lab.host(), &u0, None).ok();
    release_all(&mut lab.host()).unwrap();
    assert_eq!(lab.mounted(), []);
}

#[test]
fn no_backups_is_an_empty_list_and_not_an_error() {
    // A new stick, and one too small for any.
    for gib in [16, 5] {
        let lab = Lab::new(gib);
        let v = lab.scan("ttyv0").unwrap();
        assert!(v.arr_at(&["stores"]).is_empty() && v.arr_at(&["skipped"]).is_empty());
        lab.nothing_written();
    }
}

#[test]
fn w9_n13_a_partition_4_that_cant_be_used_is_said_so_in_the_last_line() {
    // Larger than its place: a larger stick's copy.
    let lab = Lab::with_backups();
    {
        let st = lab.st.borrow();
        let mut b = st.superblock();
        b[1080..1088].copy_from_slice(&(20 * GIB / 4096).to_le_bytes());
        st.put_superblock(&b);
    }
    let e = lab.scan("ttyv0").unwrap_err();
    let last = e.lines().last().unwrap();
    assert!(
        last.contains("damaged") && last.contains("can't repair"),
        "{e}"
    );
    assert!(last.len() <= 120, "bko-rescue cuts it there");
    // Something else there.
    let lab = Lab::with_backups();
    lab.set_entry4(0x0c, 8_388_608, 12 << 21);
    let e = lab.scan("ttyv0").unwrap_err();
    assert!(
        e.lines().last().unwrap().contains("isn't BackOtter's"),
        "{e}"
    );
}

#[test]
fn n13_a_damaged_superblock_is_never_no_backups() {
    let lab = Lab::with_backups();
    {
        // UFS2's magic number, at the end of the superblock.
        let st = lab.st.borrow();
        let mut b = st.superblock();
        b[1372..1376].fill(0xa5);
        st.put_superblock(&b);
    }
    // The backup's own look takes it for unfinished: the known fault, W6/N11.
    assert_eq!(lab.look(false).unwrap().state(), &State::Stopped);
    let e = lab.scan("ttyv0").unwrap_err();
    let last = e.lines().last().unwrap();
    assert!(
        last.contains("it may hold backups: if this stick had backups, don't type YES"),
        "{e}"
    );
    assert!(last.len() <= 120, "bko-rescue cuts it there");
    lab.nothing_written();
}

#[test]
fn a_linux_sticks_backups_are_called_that() {
    let r = Refusal {
        code: "foreign",
        why: format!("it holds something else: {LINUX_BACKUPS} (btrfs, 9 GiB)"),
    };
    let e = words(&r);
    let last = e.lines().last().unwrap();
    assert!(last.contains("a Linux BackOtter stick's") && last.len() <= 120);
    assert!(!last.contains("isn't BackOtter's"), "{e}");
}

#[test]
fn a_backup_says_that_the_older_backups_are_mounted_through_gnop() {
    let lab = Lab::with_backups();
    lab.reflash();
    lab.scan("ttyv0").unwrap();
    let e = lab.look(false).unwrap_err();
    assert_eq!(e.code, "mounted");
    assert!(
        e.why.contains("older backups") && e.why.contains("run `umount "),
        "{e:?}"
    );
}

#[test]
fn a_held_lock_may_be_a_look_and_not_a_backup() {
    assert!(BUSY.contains("or another look for backups") && BUSY.len() <= 120);
}

#[test]
fn n9_a_second_stick_is_named() {
    let lab = Lab::with_backups();
    lab.disk("da1", "STICK1", 8 * GIB);
    lab.write_image("da1");
    let e = lab.scan("ttyv0").unwrap_err();
    assert!(
        e.contains("da1") && e.lines().last().unwrap().contains("take the other one out"),
        "{e}"
    );
}

#[test]
fn the_backups_lock_is_the_one_the_scan_asks_for() {
    let real = include_str!("../../backup/real.rs");
    let lock = "\"/var/run/bko-holt/stick-backup.lock\"";
    assert!(real.contains(lock) && include_str!("../scan.rs").contains(lock));
}
