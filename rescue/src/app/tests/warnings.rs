//! bko-holt's warnings during a restore, on its last screen (restore.rs,
//! `Warned`; rescue-screens.md, "10a. Done").

use super::super::restore::B_WARNINGS;
use super::*;

/// What bko-holt's boot stage says when it can't add the feature the new
/// disk needs to Alpine's initramfs (holt/src/load/mkinitfs.rs).
const NO_ROOT: &str = "bko-holt: warning: the disk restored onto needs the mkinitfs feature nvme, which /etc/mkinitfs/mkinitfs.conf doesn't name, and this mkinitfs has no such feature: left as it is; the restored system may not find its root";

/// The two the recorded copy gives of the ESP's FAT, which has no inode
/// flags.
const FLAGS: [&str; 2] = [
    "restore boot/efi/EFI/BOOT/BOOTX64.EFI: linux.inode_flags 0x40000000 not supported by the file system: Not a tty (os error 25)",
    "linux.inode_flags 0x40000000 not supported by the file system: 28 files, the first boot/efi/EFI/BOOT/BOOTX64.EFI",
];

/// A `warning` event of STAGE's: a command's, or the archiver's.
fn warning(stage: &str, source: &str, text: &str) -> String {
    let text = crate::json::Value::Str(text.to_string()).compact();
    format!(r#"{{"event":"warning","stage":"{stage}","n":1,"source":"{source}","text":{text},"item":null}}"#)
}

const COPY_DONE: &str = r#""event":"stage_done","stage":"restore""#;
const BOOT_DONE: &str = r#""event":"stage_done","stage":"boot""#;
const TITLE: &str = "lovelace is restored";
const LIST: &str = "What bko-holt warned of";
const LAST_LINE: &str = "Remove the stick, then press Enter to restart into lovelace.";

/// The button that has the focus on the N-th dialog titled TITLE.
fn focus(ui: &Shots, title: &str, n: usize) -> String {
    let c = &ui.shots.iter().filter(|(t, _)| t == title).nth(n).unwrap().1;
    let (row, col) = c.cursor.unwrap();
    let text = c.dump(Lines::Utf8, true);
    text.lines().nth(usize::from(row)).unwrap().chars().skip(usize::from(col)).take_while(|c| *c != '>').collect::<String>().trim().to_string()
}

#[test]
fn done_shows_what_bko_holt_warned_of() {
    // A boot stage that warns and goes on: every stage ticked, exit 0
    // (QA 6: Done said nothing, and the next start found no root).  The
    // command's comes before the archiver's, which have no room left.
    let mut t = restore_t("app-rec-restore", false);
    t.seen.borrow_mut().besides = vec![(BOOT_DONE, warning("boot", "cmd", NO_ROOT))];
    let mut ui = Shots::new(script(&[&to_restore(b"for md1"), &[P, B(B_WARNINGS), Reply::Ok, B(B_RESTART)]]));
    assert_eq!(t.app.run(&mut ui), Exit::Done(0));
    ui.done();
    let flat = ui.flat(TITLE, 0);
    assert!(flat.contains(&format!("There were 3 warnings (Warnings shows more): - {NO_ROOT} At the next")), "{flat}");
    assert!(flat.contains(LAST_LINE), "{flat}");
    assert_eq!(focus(&ui, TITLE, 0), "Restart", "the command's warning is there to read");
    ui.golden(TITLE, 0, "done-warnings");
    // < Warnings >: all of them.
    let flat = ui.flat(LIST, 0);
    assert!([NO_ROOT, FLAGS[0], FLAGS[1]].iter().all(|w| flat.contains(&format!("- {w}"))), "{flat}");
    ui.golden(LIST, 0, "warnings");
}

/// What close says of a member that an md array lacks (holt/src/load/mdlacks.rs).
const LACKS: &str = "/dev/vdb2 is missing from the md array md0 (lovelace:0, UUID 30313233:34353637:38393a3b:3c3d3e3f): vda2 was a member of it when the dump was made, but /dev/vdb2 doesn't show as one now. md0 (raid1) can run without it, with 1 of its 2 devices, but if one more of its disks fails, all that is on it is lost. To put it back, run mdadm \"$(readlink -f /dev/disk/by-id/md-uuid-30313233:34353637:38393a3b:3c3d3e3f)\" --add DEVICE on the restored system, with the name that /dev/vdb2 has there for DEVICE; that overwrites what is on it";

#[test]
fn done_shows_a_member_that_an_array_lacks() {
    // Close's own warning: after its last command, before its stage_done.
    let mut t = restore_t("app-rec-restore", false);
    t.seen.borrow_mut().besides = vec![(r#""event":"stage_done","stage":"close""#, warning("close", "cmd", LACKS))];
    let mut ui = Shots::new(script(&[&to_restore(b"for md1"), &[P, B(B_WARNINGS), Reply::Ok, B(B_RESTART)]]));
    assert_eq!(t.app.run(&mut ui), Exit::Done(0));
    ui.done();
    let flat = ui.flat(TITLE, 0);
    // All of it, or a count with < Warnings > in front.
    assert!(flat.contains(LACKS) || focus(&ui, TITLE, 0) == "Warnings", "{flat}");
    assert!(flat.contains(LAST_LINE), "{flat}");
    let flat = ui.flat(LIST, 0);
    assert!(flat.contains(&format!("- {LACKS}")), "{flat}");
}

#[test]
fn done_shows_every_runs_warnings() {
    // Go on: a run a stage.  The copy's warnings, two runs before the
    // last, are on Done.
    let mut t = restore_t("app-rec-goon", false);
    let mut ui = Shots::new(script(&[&to_disks(), &go_on(), &[Reply::Quit]]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    ui.done();
    let flat = ui.flat(TITLE, 0);
    assert!(FLAGS.iter().all(|w| flat.contains(&format!("- {w}"))) && !flat.contains("< Warnings >"), "{flat}");
}

/// From Disks through Go on's six runs.
fn go_on() -> Vec<Reply> {
    script(&[
        &[B(B_DONE), P, P, Secrets(vec![b"for md1".to_vec()]), P],
        &[B(B_GO_ON), P, Serials(vec!["12.9 GB vdb".into(), "12.9 GB vdc".into()]), P, P, P, P, P, P],
    ])
}

#[test]
fn a_full_done_says_there_are_warnings_and_opens_them_first() {
    // The passphrase line, a TPM2 token's note and a wrong clock's words
    // are the box's 17 rows: the warnings are counted, in the blank line's
    // place.  A command's isn't on the screen, so Enter opens them, and
    // only then restarts.
    let mut t = t_with("stick-three", "lovelace", LINUX, false, |f| {
        f.disks = "app-rec-restore".into();
        f.in_turn = true;
        f.tokens = Some(r#"[{"container":"md1_crypt","kind":"systemd-tpm2"}]"#);
    });
    logs_on_stick(&t, &["20990101T000000Z.log.gz".into()]);
    t.seen.borrow_mut().besides = vec![(BOOT_DONE, warning("boot", "cmd", NO_ROOT))];
    let mut ui = Shots::new(script(&[&to_restore(b"for md1"), &[P, B(B_WARNINGS), Reply::Ok, B(B_RESTART)]]));
    assert_eq!(t.app.run(&mut ui), Exit::Done(0));
    ui.done();
    let flat = ui.flat(TITLE, 0);
    assert!(flat.contains("There were 3 warnings.  Warnings shows them. At the next start,"), "{flat}");
    assert!(flat.contains("systemd-cryptenroll") && flat.contains("The log is on the stick") && flat.contains(LAST_LINE), "{flat}");
    assert_eq!((focus(&ui, TITLE, 0).as_str(), focus(&ui, TITLE, 1).as_str()), ("Warnings", "Restart"));
    assert!(ui.flat(LIST, 0).contains(NO_ROOT));
}

#[test]
fn hundreds_of_warnings_leave_the_rest_on_the_screen() {
    // A copy onto a file system that keeps no extended attributes, one
    // file with control characters in its name; then a command's warning,
    // the last of all.
    let mut t = restore_t("app-rec-restore", false);
    let mut besides: Vec<(&str, String)> = (0..300).map(|i| (COPY_DONE, warning("restore", "archiver", &format!("restore srv/{i:03}: setting extended attributes failed")))).collect();
    besides[0].1 = warning("restore", "archiver", "restore srv/a\u{1b}[2J\n\u{7}b: setting extended attributes failed");
    besides.push((BOOT_DONE, warning("boot", "cmd", NO_ROOT)));
    t.seen.borrow_mut().besides = besides;
    let mut ui = Shots::new(script(&[&to_restore(b"for md1"), &[P, B(B_WARNINGS), Reply::Ok, B(B_RESTART)]]));
    assert_eq!(t.app.run(&mut ui), Exit::Done(0));
    ui.done();
    let flat = ui.flat(TITLE, 0);
    assert!(flat.contains(&format!("There were 303 warnings (Warnings shows more): - {NO_ROOT}")), "{flat}");
    assert!(flat.contains("The log is on the stick, in lovelace's folder.") && flat.contains(LAST_LINE), "{flat}");
    // The list: the command's, the archiver's first 64 (the recorded copy's
    // two among them), and how many there are besides.
    let all = ui.list(LIST);
    assert_eq!(all.iter().filter(|l| l.starts_with("  - ")).count(), 65, "{all:#?}");
    assert!(all[1].starts_with("  - bko-holt: warning: the disk restored onto"), "{all:#?}");
    assert!(all.iter().any(|l| l == "  - restore srv/a?[2J??b: setting extended attributes failed"), "{all:#?}");
    assert_eq!(all.last().map(String::as_str), Some("And 238 more, not listed here."));
}

#[test]
fn a_stage_run_again_warns_once_and_failure_has_them_too() {
    // The boot stage warns, then fails on the firmware's entry; Install
    // without an entry runs it again, and it warns again.
    let mut t = restore_t("app-rec-fail", false);
    t.seen.borrow_mut().besides = vec![(r#""event":"cmd_done","stage":"boot""#, warning("boot", "cmd", NO_ROOT))];
    let mut ui = Shots::new(script(&[&to_restore(b"for md1"), &[P, B(B_HELP), B(B_RAW_OUT), Reply::Ok, B(R_FIX), Reply::Yes, P, P, P, Reply::Quit]]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    ui.done();
    // Failure's Raw output ends with them.
    let raw = ui.list("What the command said");
    let at = raw.iter().position(|l| l == "There were 3 warnings:").unwrap_or_else(|| panic!("{raw:#?}"));
    assert!(raw[at + 1].starts_with("  - bko-holt: warning: the disk restored onto"), "{raw:#?}");
    // Done: the one of both runs, once.
    let flat = ui.flat(TITLE, 0);
    assert!(flat.contains(&format!("There were 3 warnings (Warnings shows more): - {NO_ROOT} At the next")), "{flat}");
}

#[test]
fn a_new_restore_starts_with_no_warnings() {
    let old = || {
        let mut f = crate::demo::Follow::new();
        f.warned.push(crate::demo::Warning { cmd: true, text: Clean::ours("another restore's") });
        f.warnings = 1;
        f
    };
    let mut t = restore_t("app-rec-restore", false);
    t.app.warned.add(&old());
    let mut ui = Shots::new(script(&[&to_restore(b"for md1"), &[P, Reply::Quit]]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    assert!(ui.flat(TITLE, 0).contains("There were 2 warnings: - restore boot/efi"), "{}", ui.flat(TITLE, 0));
    // Go on goes on with the one begun: a step of it may have been
    // followed here.
    let mut t = restore_t("app-rec-goon", false);
    t.app.warned.add(&old());
    let mut ui = Shots::new(script(&[&to_disks(), &go_on(), &[Reply::Quit]]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    assert!(ui.flat(TITLE, 0).contains("There were 3 warnings: - another restore's - restore boot/efi"), "{}", ui.flat(TITLE, 0));
}

#[test]
fn the_other_last_screens_show_them() {
    // Haiku's restart after partitioning: this bko-rescue's last.  One
    // warning fits, two don't.
    let part = |text: &str| (r#""event":"stage_done","stage":"partition""#, warning("partition", "cmd", text));
    for two in [false, true] {
        let mut t = restore_t("app-rec-restart", false);
        t.seen.borrow_mut().besides = if two { vec![part(NO_ROOT), part(FLAGS[0])] } else { vec![part(NO_ROOT)] };
        let mut ui = Shots::new(script(&[&to_restore(b"for md1"), &[P, Reply::Quit]]));
        assert_eq!(t.app.run(&mut ui), Exit::Quit);
        let flat = ui.flat("Restart to go on", 0);
        let says = if two { "There were 2 warnings (Warnings shows more)" } else { "There was 1 warning" };
        assert!(flat.contains(&format!("{says}: - {NO_ROOT} The disks are partitioned.")) && flat.contains("carries on from Set up RAID and encryption."), "{flat}");
        assert_eq!(focus(&ui, "Restart to go on", 0), if two { "Warnings" } else { "Restart" });
    }
    // A dry run's, whose archiver read the backup.
    let mut t = restore_t("app-rec-dry", true);
    t.seen.borrow_mut().besides = vec![(COPY_DONE, warning("restore", "archiver", "a pack file is missing"))];
    let mut ui = Shots::new(script(&[&to_restore(b"for md1"), &[P, Reply::Quit]]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    let flat = ui.flat("The dry run of lovelace is done", 0);
    assert!(flat.contains("There was 1 warning: - a pack file is missing Nothing was written:"), "{flat}");
}

/// Session D's N-th load, a boot stage that warned, through.
fn boot_run(d: &Path, n: usize) {
    let mut lines = follow::events_of(&["boot"], 6300);
    lines.insert(2, warning("boot", "cmd", NO_ROOT));
    fs::write(d.join(format!("events-{n}")), lines.join("\n") + "\n").unwrap();
    fs::write(d.join(format!("stderr-{n}")), "").unwrap();
}

#[test]
fn a_followed_restores_warnings_are_shown() {
    // Its last run followed to Done: that run's, and those of the runs
    // before it, whose events are still there.
    let title = "debian13-stack is restored";
    let mut t = restore_t("app-rec-goon", false);
    let d = follow::earlier(&t, 3, &["close"], &follow::left(0));
    boot_run(&d, 1);
    boot_run(&d, 2);
    t.seen.borrow_mut().to_come.insert(0, warning("close", "cmd", "the pool stays imported"));
    let mut ui = Shots::new(follow::followed(&[Reply::Quit]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    let flat = ui.flat(title, 0);
    assert!(flat.contains(&format!("There were 2 warnings: - {NO_ROOT} - the pool stays imported")), "{flat}");
    // Its bko-rescue still open: there too.
    let mut t = restore_t("app-rec-goon", false);
    let d = follow::open(&t, 2, &["close"], &follow::left(0));
    boot_run(&d, 1);
    let mut ui = Shots::new(follow::followed(&[Reply::Quit]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    assert!(ui.flat(title, 0).contains(&format!("There was 1 warning: - {NO_ROOT} The bko-rescue that ran this restore is still open")), "{}", ui.flat(title, 0));
    // A step of it followed, then Go on from the first screen: on that
    // step's screen, and with the later runs' on Done.
    let mut t = restore_t("app-rec-goon", false);
    follow::earlier(&t, 1, &["partition"], &follow::left(5));
    t.seen.borrow_mut().to_come.insert(0, warning("partition", "cmd", NO_ROOT));
    let mut ui = Shots::new(script(&[&follow::followed(&[B(super::restore::B_FIRST)]), &to_disks(), &go_on(), &[Reply::Quit]]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    ui.done();
    assert!(ui.flat("debian13-stack isn't restored yet", 0).contains("Warnings"), "{}", ui.flat("debian13-stack isn't restored yet", 0));
    let flat = ui.flat(TITLE, 0);
    assert!(flat.contains(&format!("There were 3 warnings (Warnings shows more): - {NO_ROOT}")), "{flat}");
}

#[test]
fn a_run_missed_between_two_followed_ones_counts_too() {
    // Its bko-rescue is open: the copy (its 4th run) followed, then its
    // 6th; or, the restore tried again there, the 2nd of the new runs,
    // which count from 1 again.
    for (missed, next) in [(5, 6), (1, 2)] {
        let mut t = restore_t("app-rec-goon", false);
        let d = follow::open(&t, 4, &["restore"], &follow::left(2));
        let more = format!("{}{}", follow::left(0), follow::OWNER);
        follow::after(&t, 2, move |seen| {
            boot_run(&d, missed);
            follow::run_of(&d, next, 6402, &["close"], &more, seen);
        });
        let mut ui = Shots::new(follow::followed(&[P, Reply::Quit]));
        assert_eq!(t.app.run(&mut ui), Exit::Quit);
        ui.done();
        let flat = ui.flat("debian13-stack is restored", 0);
        assert!(flat.contains(&format!("There was 1 warning: - {NO_ROOT}")), "{next}: {flat}");
    }
}

#[test]
fn plain_mode_lists_a_few_of_them() {
    let mut t = restore_t("app-rec-restore", false);
    let mut besides: Vec<_> = (0..9).map(|i| (COPY_DONE, warning("restore", "archiver", &format!("restore srv/{i}: no xattrs")))).collect();
    besides.push((BOOT_DONE, warning("boot", "cmd", NO_ROOT)));
    t.seen.borrow_mut().besides = besides;
    let typed = "1\ncorrect horse\n1\no\nfor md1\nfor md1\n12.9 GB vdb\n12.9 GB vdc\nr\n";
    use crate::plain::tests::In;
    let line = FakeLine::new(vec![In::Bytes(typed.as_bytes().to_vec()), In::Pause(3_600_000), In::Bytes(b"w\n\nr\n".to_vec())]);
    let mut pl = Plain::new(line, Lines::Utf8);
    assert_eq!(t.app.run(&mut pl), Exit::Done(0));
    let out = pl.into_line().out;
    let words = |t: &str| t.split_whitespace().collect::<Vec<_>>().join(" ");
    let done: Vec<String> = out.split(TITLE).skip(1).map(words).collect();
    assert_eq!(done.len(), 2, "Done, and again after the list: {out}");
    let few = format!("There were 12 warnings (Warnings shows more): - {NO_ROOT} - {} - {} - restore srv/0: no xattrs - restore srv/1: no xattrs At the next start", FLAGS[0], FLAGS[1]);
    assert!(done.iter().all(|d| d.contains(&few) && d.contains(LAST_LINE) && d.contains("r) restart w) warnings s) shell p) power off")), "{out}");
    assert!(done[0].contains(&format!("{LIST} There were 12 warnings: - {NO_ROOT}")) && done[0].contains("- restore srv/8: no xattrs Press Enter to go on:"), "{out}");
}

#[test]
fn the_warnings_under_the_pipe() {
    let make = || {
        let t = restore_t("app-rec-restore", false);
        t.seen.borrow_mut().besides = vec![(BOOT_DONE, warning("boot", "cmd", NO_ROOT))];
        t
    };
    let (asked, e) = pipe::both(make, script(&[&to_restore(b"for md1"), &[P, B(B_WARNINGS), Reply::Ok, B(B_RESTART)]]));
    assert_eq!(e, Exit::Done(0));
    let last: Vec<(&str, &str)> = asked.iter().rev().take(3).rev().map(|(k, t)| (k.as_str(), t.as_str())).collect();
    assert_eq!(last, [("message", TITLE), ("view", LIST), ("message", TITLE)]);
}
