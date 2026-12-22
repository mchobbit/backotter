//! BB10's stick write, whole and without root (docs/design/bko-backup.md,
//! "Stick update"): a test machine's rescue stick (`stick::fixture`: its
//! sysfs, udev records and mount table in a tree, its config partition a
//! FAT16 image) found, written by `stick::update` as a run's step 16
//! writes it (the answers `Whole`, then `WithoutLayout` for a layout too
//! big for the room left), and read as bko-rescue reads it: bko-holt's
//! `stick` document over the partition image, and `stick --copy`'s
//! `copy_layout` of the machine.  The run's own write, after a real
//! rustic-bko backup: `tests/run_whole.rs`.

use bko_backup::stick::find::{self, Ask, Level};
use bko_backup::stick::fixture::{self, Fixture, StickKind};
use bko_backup::stick::{Answer, ToWrite, update};
use bko_holt::json::parse;

/// The stick's config partition as bko-rescue's boot finds it: a tree
/// whose sdc is a stick with that partition, its sdc1 mounted at /cdrom.
fn rescue_view(fx: &Fixture) -> (bko_holt::testutil::Tree, bko_holt::sys::Sys) {
    let img = std::fs::read(fx.tree.p("/dev/sdc3")).unwrap();
    let tree = bko_holt::stick::sample::linux_tree(&img, None);
    let sys = bko_holt::sys::Sys::sysroot(tree.root(), true);
    (tree, sys)
}

fn write(fx: &mut Fixture, text: &str) -> Answer {
    let f = find::find(fx, &Ask::default(), Level::Write);
    let find::Choice::One(s) = find::choose(&f, None) else {
        panic!("{f:?}");
    };
    let s = s.clone();
    let doc = parse(text).unwrap();
    update(
        fx,
        &s,
        &ToWrite {
            text,
            doc: &doc,
            folder: fixture::LOVELACE,
        },
        None,
    )
    .unwrap()
    .answer
}

#[test]
fn bko_rescue_reads_what_was_written() {
    let mut fx = Fixture::with_stick("sdc", StickKind::Usb);
    let layout = format!(", \"layout\": {}", bko_holt::stick::sample::DUMP);
    let one = fixture::system(1, &layout);
    assert_eq!(write(&mut fx, &one), Answer::Whole);
    let (_t, sys) = rescue_view(&fx);
    let (doc, code) = bko_holt::stick::document(&sys, None);
    assert_eq!(code, 0, "{}", doc.compact());
    assert_eq!(
        doc.str_at(&["stick", "stick_id"]),
        Some(fixture::NEW_ID),
        "{}",
        doc.compact()
    );
    let rows = doc.arr_at(&["machines"]);
    assert_eq!(rows.len(), 1, "{}", doc.compact());
    assert_eq!(
        rows[0].get_str("state"),
        Some("ok"),
        "{}",
        rows[0].compact()
    );
    assert_eq!(
        rows[0].get_str("hostname"),
        Some("lovelace"),
        "{}",
        rows[0].compact()
    );

    // `stick --copy`: the layout as the backup wrote it.
    let out_dir = bko_holt::testutil::TempDir::new("bko-backup-stick-copy");
    let out = out_dir.path().join("layout.json");
    let got = bko_holt::stick::copy_layout(&sys, None, fixture::LOVELACE, &out)
        .unwrap_or_else(|e| panic!("{e:?}"));
    let _ = got;
    let copied = parse(&std::fs::read_to_string(&out).unwrap()).unwrap();
    let want = parse(bko_holt::stick::sample::DUMP).unwrap();
    assert_eq!(
        copied.str_at(&["host", "hostname"]),
        want.str_at(&["host", "hostname"])
    );
    assert_eq!(
        copied.arr_at(&["storage", "disks"]).len(),
        want.arr_at(&["storage", "disks"]).len()
    );

    // The next backup, its layout too big for the room left: written
    // without it, and the stick still reads it (its layout_left_out said).
    fx.free = 150_000;
    let big = fixture::system(2, &fixture::layout_of(300_000));
    assert_eq!(write(&mut fx, &big), Answer::WithoutLayout);
    let (_t, sys) = rescue_view(&fx);
    let (doc, code) = bko_holt::stick::document(&sys, None);
    assert_eq!(code, 0, "{}", doc.compact());
    let row = &doc.arr_at(&["machines"])[0];
    assert_eq!(row.get_str("state"), Some("ok"), "{}", row.compact());
    let files = fx.files("sdc");
    let d = format!("backotter/machines/{}", fixture::LOVELACE);
    let body = parse(std::str::from_utf8(&files[&format!("{d}/system.json")]).unwrap()).unwrap();
    assert_eq!(body.get_u64("sequence"), Some(2));
    assert!(body.get("layout").is_none() && body.get("layout_left_out").is_some());
    // The whole one before it kept as system.prev.json, its sum with it.
    assert_eq!(files[&format!("{d}/system.prev.json")], one.as_bytes());
    assert_eq!(
        bko_holt::stick::checksum_ok(
            &files[&format!("{d}/system.prev.json.sha256")],
            one.as_bytes()
        ),
        Ok(true)
    );
}

/// `stick.json` alone damaged: no stick a run would write; `stick repair`
/// writes that file again and nothing else, bko-rescue reads the machine's
/// copy as before, and the next backup is written.
#[test]
fn a_bad_stick_json_is_repaired_alone() {
    use bko_backup::run::report::Report;
    use bko_backup::stick::{STICK_JSON, cmd};
    let mut fx = Fixture::with_stick("sdc", StickKind::Usb);
    let layout = format!(", \"layout\": {}", bko_holt::stick::sample::DUMP);
    let one = fixture::system(1, &layout);
    assert_eq!(write(&mut fx, &one), Answer::Whole);
    let whole = fx.files("sdc");
    fx.put("sdc", STICK_JSON, &whole[STICK_JSON][..20]);
    let f = find::find(&mut fx, &Ask::default(), Level::Write);
    assert_eq!(f.sticks[0].refused.as_ref().unwrap().code, "reformatted");

    let mut rep = Report::default();
    cmd::repair_with(&mut fx, None, Some(fixture::LOVELACE), None, &mut rep).unwrap();
    assert!(fx.asked.is_empty() && fx.mkfs_log.is_empty());
    let mut now = fx.files("sdc");
    let sj = now.remove(STICK_JSON).unwrap();
    let sj = parse(std::str::from_utf8(&sj).unwrap()).unwrap();
    assert_eq!(sj.get_str("image_id"), Some(fixture::IMAGE_ID));
    assert!(sj.get("stick_id").unwrap().is_null(), "it was cut off");
    let mut before = whole.clone();
    before.remove(STICK_JSON);
    assert_eq!(now, before, "every other file as it was");
    let (_t, sys) = rescue_view(&fx);
    let (doc, code) = bko_holt::stick::document(&sys, None);
    assert_eq!(code, 0, "{}", doc.compact());
    assert_eq!(doc.arr_at(&["machines"])[0].get_str("state"), Some("ok"));

    let two = fixture::system(2, &layout);
    assert_eq!(write(&mut fx, &two), Answer::Whole);
    let f = fx.files("sdc");
    let d = format!("backotter/machines/{}", fixture::LOVELACE);
    assert_eq!(f[&format!("{d}/system.json")], two.as_bytes());
    assert_eq!(f[&format!("{d}/system.prev.json")], one.as_bytes());
    let sj = parse(std::str::from_utf8(&f[STICK_JSON]).unwrap()).unwrap();
    assert_eq!(sj.get_str("stick_id"), Some(fixture::NEW_ID));
}
