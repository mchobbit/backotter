//! Close's row about the members of an md array that aren't there.

use super::*;

/// What is on vdb1, vdb2 and vdb4, in that order: a member of md0, or nothing.
type On = [bool; 3];

/// A rescue system with L's table on vdb and format's file systems on it;
/// every stage before close is done, and nothing is open.
struct Restored {
    t: Tree,
    s: Sys,
    l: String,
}

const MAP: [&str; 4] = ["--map", "vda=vdb", "--only", "status"];

impl Restored {
    fn new(name: &str, l: String, table: &[u8]) -> Self {
        let t = rescue_j(name, table);
        let s = sys_j(&t, FakeRunner::default());
        record(&t, &l, &s);
        formatted(&t);
        Self { t, s, l }
    }

    /// Close's row with ON there, which text mode and the document give alike.
    fn close(&self, on: On) -> (State, String) {
        for (node, is_member) in ["vdb1", "vdb2", "vdb4"].iter().zip(on) {
            let member = crate::probe::md::sample::v1(65536, 4096, "deb13:0", 1, 0, 0);
            let blank = vec![0u8; 65536];
            let holds = if is_member { member } else { blank };
            self.t.file(&format!("/dev/{node}"), &holds);
        }
        self.row()
    }

    /// Close's row with what is there.
    fn row(&self) -> (State, String) {
        let lay = Layout::from_json(crate::json::parse(&self.l).unwrap()).unwrap();
        let rows = rows(&lay, &opts_j(&MAP), &self.s).0;
        let (_, state, why) = rows.into_iter().find(|r| r.0 == Stage::Close).unwrap();

        let (code, text, err) = run(&lay, &opts_j(&MAP), &self.s);
        assert_eq!(code, EXIT_OK, "{text}{err}");
        let close = text.lines().find(|l| l.starts_with("close")).unwrap();
        let said = if why.is_empty() {
            String::new()
        } else {
            format!(" ({why})")
        };
        assert_eq!(close, format!("{:<10} {:<14}{said}", "close", state.word()));

        let (code, doc, err) = doc_of(&self.l, &[&MAP[..], &["--json"]].concat(), &self.s);
        assert_eq!(code, EXIT_OK, "{err}");
        let stages = doc.arr_at(&["stages"]);
        let close = stages.iter().find(|r| r.get_str("name") == Some("close"));
        let close = close.unwrap();
        assert_eq!(close.get_str("state"), Some(state.json_word()));
        assert_eq!(close.get_str("why"), Some(why.as_str()));
        (state, why)
    }
}

fn done(why: &str) -> (State, String) {
    (State::Done, why.to_string())
}

fn not_made(nodes: &str) -> (State, String) {
    (State::NotDone, format!("not made: {nodes}"))
}

const VDB2_GONE: &str = "/dev/vdb2 is missing from the md array md0 (deb13:0, UUID 30313233:34353637:38393a3b:3c3d3e3f): vda2 was a member of it when the dump was made, but /dev/vdb2 doesn't show as one now. md0 (raid1) can run without it, with 1 of its 2 devices, but if one more of its disks fails, all that is on it is lost. To put it back, run mdadm \"$(readlink -f /dev/disk/by-id/md-uuid-30313233:34353637:38393a3b:3c3d3e3f)\" --add DEVICE on the restored system, with the name that /dev/vdb2 has there for DEVICE; that overwrites what is on it";

/// A mirror runs without one of its two members, so close is done, but names
/// it.  Without both it is a failure, and a whole mirror gets no word.
#[test]
fn a_mirror_without_one_member_is_done_and_names_it() {
    let r = Restored::new("status-md-mirror", sample::mirror(), &source_mbr());
    assert_eq!(r.close([true, true, false]), done(""));
    assert_eq!(r.close([true, false, false]), done(VDB2_GONE));
    let (state, why) = r.close([false, true, false]);
    assert_eq!(state, State::Done);
    assert!(why.starts_with("/dev/vdb1 is missing from the md array md0 ("));
    assert!(!why.contains("/dev/vdb2"), "{why}");
    assert_eq!(
        r.close([false, false, false]),
        not_made("/dev/vdb1, /dev/vdb2")
    );
    // Something else isn't there: that is what fails, and the member is named.
    r.t.file("/dev/vdb3", vec![0u8; 131_072]);
    let why = format!("/dev/vdb3; {VDB2_GONE}");
    assert_eq!(r.close([true, false, false]), not_made(&why));
}

/// An array that lacked a member when the dump was made isn't blamed for that
/// one, but it can do without fewer of those it had.
#[test]
fn an_array_degraded_at_the_dump_lacks_only_what_it_had() {
    // (vda2 is the old member, and not one that is missing.)
    let r = Restored::new("status-md-degraded", sample::old_member(), &source_mbr());
    let (state, why) = r.close([true, false, false]);
    assert_eq!(state, State::Done);
    assert!(!why.contains("is missing from"), "{why}");
    assert_eq!(r.close([false, false, false]), not_made("/dev/vdb1"));

    // Two of three: a mirror runs on one of them, and so does a RAID 10 with
    // three near copies, but RAID 5 doesn't.
    let of_three = |level: &str| {
        let l = sample::mirror();
        let (two, raid1) = (r#""raid_disks":2"#, r#""level":"raid1""#);
        assert!(l.contains(two) && l.contains(raid1), "{l}");
        l.replace(two, r#""raid_disks":3"#)
            .replace(raid1, &format!(r#""level":"{level}""#))
    };
    let near_3 = r#"raid10","layout":"259"#;
    for (level, runs) in [("raid1", true), (near_3, true), ("raid5", false)] {
        let name = format!("status-md-two-of-three-{}", level.len());
        let r = Restored::new(&name, of_three(level), &source_mbr());
        assert_eq!(r.close([true, true, false]), done(""), "{level}");
        let (state, why) = r.close([true, false, false]);
        if runs {
            assert_eq!(state, State::Done);
            let count = "with 1 of its 3 devices (it had 2 when the dump was made), but";
            assert!(why.contains(count), "{why}");
        } else {
            assert_eq!((state, why), not_made("/dev/vdb2"));
        }
    }
}

/// A mirror dumped while `mdadm --replace` moved vda1's place to vda2: load
/// makes it of vda2 alone, and nothing of it is missing.
#[test]
fn a_member_being_replaced_is_no_missing_one() {
    let l = sample::mirror();
    let (one, both) = (r#""slot":"1""#, r#""slot":"0""#);
    assert!(l.contains(one), "{l}");
    let r = Restored::new("status-md-replace", l.replace(one, both), &source_mbr());
    assert_eq!(r.close([false, true, false]), done(""));
    let (state, why) = r.close([false, false, false]);
    assert_eq!((state, why), not_made("/dev/vdb1, /dev/vdb2"));
}

/// A mirror's only member is gone, and its spare is there: that is no mirror,
/// unless the spare's superblock says that md put it in the place since.
#[test]
fn a_spare_counts_once_it_has_a_place() {
    const SPARE: u16 = 0xffff;
    let l = sample::mirror();
    let (one, spare) = (r#""slot":"1""#, r#""slot":"none""#);
    assert!(l.contains(one), "{l}");
    let r = Restored::new("status-md-spare", l.replace(one, spare), &source_mbr());
    let with_role = |role: u16| {
        let member = crate::probe::md::sample::v1(65536, 4096, "deb13:0", 1, 1, role);
        r.t.file("/dev/vdb1", vec![0u8; 65536]);
        r.t.file("/dev/vdb2", &member);
        r.row()
    };
    assert_eq!(with_role(SPARE), not_made("/dev/vdb1"));
    let (state, why) = with_role(0);
    assert_eq!(state, State::Done);
    assert!(why.contains("A spare has taken its place"), "{why}");
}

/// An old member and one of the array's own are both gone: only its own is
/// missing from it.
#[test]
fn an_old_member_beside_a_missing_one_is_not_missing() {
    const SECTORS: u64 = 3_905_536;
    let at = 33_554_432 - SECTORS;
    // `mirror` with an old member on vda4, at the end of what vda3 had.
    let mut v = crate::json::parse(&sample::mirror()).unwrap();
    let parts = v.at_mut(&["storage", "disks", "0", "partitions"]).unwrap();
    let parts = parts.as_array_mut().unwrap();
    let mut old = parts[1].clone();
    old.put("name", "vda4");
    old.put("number", 4u64);
    old.put("start_lba", at);
    parts[2].put("sectors", at - 5_861_376);
    parts.push(old);
    let mut table = source_mbr();
    let build = crate::parttable::build::mbr_entry;
    build(&mut table, 2, 0, 0x83, 5_861_376, (at - 5_861_376) as u32);
    build(&mut table, 3, 0, 0x83, at as u32, SECTORS as u32);
    let r = Restored::new("status-md-old-and-gone", v.compact(), &table);

    let old = "/dev/vdb4 is a member of no md array: vda4 held an old member of md0, which ran without it when the dump was made, so load didn't make it; nothing of the array is missing by that";
    assert_eq!(r.close([true, true, false]), done(old));
    assert_eq!(
        r.close([true, false, false]),
        done(&format!("{VDB2_GONE}; {old}"))
    );
    assert_eq!(
        r.close([false, false, false]),
        not_made("/dev/vdb1, /dev/vdb2")
    );
}
