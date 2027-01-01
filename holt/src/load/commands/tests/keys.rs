//! Tests of commands/keys.rs: the keyslot of crypttab's key file, which the
//! boot stage adds beside the key that luksFormat got, and what becomes of the
//! temporary key.

use super::{
    ARGON2_SLOT0, DATA_KEY, DATA_KEY_GIVEN, GRUB_212, PBKDF2_SLOT1, at_mut, boot_key_adds,
    boot_text, built_from, built_on, corpus_json, data_content, data_crypttab, data_luks,
    data_luks1, err_of, every_command, fakes, grub_luks_layout, json, keep_data_header,
    luks_format_of, out_of, root_passphrase, run_script, set, steps, swapped, swapped_all,
    told, typed_keyslots,
};
use crate::json::Value;
use crate::load::commands::Built;
use crate::load::commands::cmd::Cmd;
use crate::load::commands::keys::{
    luks_key_test, luks_key_test_slot, temp_key_gone_text, temp_key_removal,
};
use crate::load::layout::sample;
use crate::load::{RUN_DIR, Stage};
use crate::testutil::TempDir;
use std::path::PathBuf;
use std::process::{Command, Output};

/// Fields of a LUKS2 container (`data_luks`): its keyslots and its tokens.
fn header(keyslots: &str, tokens: &str) -> String {
    format!(r#", "keyslots": [{keyslots}], "tokens": [{tokens}]"#)
}

/// SLOT (JSON) with the ID "1", not "0".
fn as_slot_1(slot: &str) -> String {
    swapped(slot, r#""id": "0""#, r#""id": "1""#)
}

/// The one script of B's boot stage that adds a keyslot.
#[track_caller]
fn key_add_of(b: &Built) -> String {
    let mut adds = boot_key_adds(b);
    assert_eq!(adds.len(), 1, "{adds:#?}");
    adds.remove(0)
}

/// The boot stage's step that adds the key file's keyslot.
#[track_caller]
fn key_step_of(b: &Built) -> &Cmd {
    let boot = b.stage(Stage::Boot).iter();
    let adds = |c: &&Cmd| c.key_step && c.argv.last().unwrap().contains("luksAddKey");
    let steps: Vec<&Cmd> = boot.filter(adds).collect();
    assert_eq!(steps.len(), 1, "{steps:#?}");
    steps[0]
}

// The key steps' tests of a key, under sh with a cryptsetup that exits CODE.

fn with_cryptsetup_exiting(code: i32, script: &str) -> Output {
    let script = format!("cryptsetup() {{ return {code}; }}; {script}");
    let sh = Command::new("sh").args(["-c", &script]).output();
    sh.unwrap()
}

/// SCRIPT prints "opens" or "not" for those of cryptsetup's exits, and fails
/// with any other (argon2's ENOMEM is 3), saying so and running neither.
#[track_caller]
fn assert_key_test(script: &str, opens: &[i32], not: &[i32], fails: &[i32]) {
    // autorewritten
    for (codes, answer) in [(opens, "opens\n"), (not, "not\n")] {
        for code in codes {
            let output = with_cryptsetup_exiting(*code, script);
            assert_eq!(output.status.code(), Some(0), "{code}");
            assert_eq!(out_of(&output), answer, "{code}");
            assert_eq!(err_of(&output), "", "{code}");
        }
    }
    for code in fails {
        let output = with_cryptsetup_exiting(*code, script);
        assert_eq!(output.status.code(), Some(*code));
        assert_eq!(out_of(&output), "", "{code}");
        assert_has!(err_of(&output), format!("on /dev/vdb3: exit {code}"));
    }
}

#[test]
fn a_luks_key_test_acts_only_on_its_two_answers() {
    let script = luks_key_test("/k", "/dev/vdb3", "echo opens", "echo not");
    assert_key_test(&script, &[0], &[2], &[1, 3, 5]);
}

/// 1: that keyslot is empty; 2: it holds another key.
#[test]
fn a_luks_key_test_of_one_keyslot_takes_an_empty_one_as_not_opening() {
    let script = luks_key_test_slot("/k", 0, "/dev/vdb3", "echo opens", "echo not");
    assert_has!(script, "--key-slot=0 --key-file=/k /dev/vdb3");
    assert_key_test(&script, &[0], &[1, 2], &[3, 5]);
}

/// The temporary key's removal (`temp_key_removal`, both kinds of boot key
/// step that make it) with the key there, and opening the device: its keyslot
/// goes, and nothing is said.  With the key gone: no cryptsetup, exit 0, and
/// one `warning:` line naming the device and how to find and remove the
/// leftover keyslot by hand.
#[test]
fn temp_key_removal_warns_when_the_temporary_key_is_gone() {
    // autorewritten
    let d = TempDir::new("temp-key-removal");
    let log = d.path().join("log");
    let cryptsetup = format!("echo \"cryptsetup $*\" >> {}", log.display());
    let bin = fakes(d.path(), &[("cryptsetup", cryptsetup)]);
    let key = d.path().join("cryptdata");
    let args = [
        key.to_str().unwrap(),
        "cryptdata",
        "/dev/vdb3",
        "/mnt/bko-target",
        "/crypto_keyfile.bin",
        " --keyfile-offset=512 --keyfile-size=4096",
    ];
    let [tmp, name, dev, target, file, slice] = args;
    let script = temp_key_removal(tmp, name, dev, target, file, slice);
    let run = || {
        let output = run_script(&script, &bin, d.path(), d.path(), None);
        assert_ran!(output);
        err_of(&output)
    };

    let said = run();
    assert!(!log.exists(), "cryptsetup was run");
    let warnings: Vec<&str> = said.lines().filter(|l| l.contains("warning:")).collect();
    let gone = temp_key_gone_text(tmp, name, dev, target, file, slice);
    assert_eq!(warnings, [&gone], "{said}");
    // The restored key file's keyslot (GRUB's cryptodisk, the encrypt hook,
    // crypttab unlock with it) and a token's are named to keep, the key file
    // tested with crypttab's slice, so a passphrase-only test can't make
    // either look like the leftover one.
    for part in [
        "warning: cryptdata: the temporary key ",
        "its keyslot on /dev/vdb3, if one is left, was not removed",
        "cryptsetup luksDump /dev/vdb3",
        "cryptsetup open --test-passphrase --key-slot=N /dev/vdb3",
        "cryptsetup open --test-passphrase --key-slot=N --key-file=/mnt/bko-target/crypto_keyfile.bin --keyfile-offset=512 --keyfile-size=4096 /dev/vdb3 whether the restored key file /crypto_keyfile.bin does",
        "Keep the keyslot of the restored key file: the restored system unlocks /dev/vdb3 with it.",
        "every keyslot the Tokens section of luksDump names (systemd-tpm2, systemd-fido2, clevis)",
        "cryptsetup luksKillSlot /dev/vdb3 N, giving a key that opens another keyslot (the passphrase it asks for, or --key-file=FILE)",
        "Never remove the last keyslot a key you have opens.",
    ] {
        assert_has!(gone, part);
    }

    std::fs::write(&key, b"k").unwrap();
    assert_empty!(run());
    let ran = std::fs::read_to_string(&log).unwrap();
    let removed = format!("cryptsetup luksRemoveKey /dev/vdb3 {tmp}\n");
    assert!(ran.ends_with(&removed), "{ran}");
}

/// crypto-2: crypttab names a key file and the source's header had two
/// keyslots that no token holds (the install's passphrase and the key
/// file's): the passphrase's must be made again (asked for), or load must say
/// that it isn't.
#[test]
fn a_passphrase_keyslot_beside_a_crypttab_key_file_is_not_dropped_silently() {
    // autorewritten
    let two = format!("{ARGON2_SLOT0}, {}", as_slot_1(ARGON2_SLOT0));
    let b = built_from(&data_luks(&header(&two, ""), DATA_KEY, &["luks"]), &[]);
    assert_empty!(b.problems);
    let commands = every_command(&b);
    assert_has!(
        commands,
        format!("--key-file={RUN_DIR}/keys/data /dev/vdb2\n")
    );
    assert_has!(commands, "cryptsetup luksRemoveKey /dev/vdb2");
    let said = told(&b, |m| m.contains("passphrase") || m.contains("keyslot"));
    assert!(
        said || !typed_keyslots(&b, "/dev/vdb2").is_empty(),
        "the source's passphrase keyslot is neither made again nor spoken of: notes {:?}\n{commands}",
        b.notes
    );
}

// crypttab's `key-slot=` (crypto-5) has cryptsetup try that slot alone, so the
// key that crypttab opens with must be in it.

/// B's luksFormat puts its key in the keyslots SLOTS: one, or none said.
#[track_caller]
fn assert_format_slot(b: &Built, slots: &[&str], case: &str) {
    let format = luks_format_of(b);
    assert_has!(format, "luksFormat", "{case}");
    let options = format.iter().filter(|a| a.starts_with("--key-slot"));
    let options: Vec<&String> = options.collect();
    assert_eq!(options, slots, "{case}: {format:?}");
}

/// The key file's luksAddKey takes keyslot N, and its test asks that keyslot
/// alone, while luksFormat's key, temporary or --key-file's, takes another.
/// Both spellings.
#[test]
fn crypttab_key_slot_goes_to_the_key_file() {
    // autorewritten
    let temporary = format!("{RUN_DIR}/keys/data");
    for (option, n, others, args, old_key) in [
        ("key-slot=0", 0, "--key-slot=1", &[][..], &*temporary),
        ("keyslot=2", 2, "--key-slot=0", &[], &temporary),
        ("key-slot=1", 1, "--key-slot=0", &[], &temporary),
        (
            "key-slot=0",
            0,
            "--key-slot=1",
            DATA_KEY_GIVEN,
            "/root/pass",
        ),
    ] {
        let case = format!("{option} {args:?}");
        let b = built_from(&data_luks("", DATA_KEY, &["luks", option]), args);
        assert_empty!(b.problems, "{case}");
        assert_format_slot(&b, &[others], &case);
        let add = key_add_of(&b);
        for want in [
            format!("cryptsetup open --test-passphrase --key-slot={n} --key-file="),
            format!("cryptsetup luksAddKey --key-file={old_key} --key-slot={n} /dev/vdb2 "),
        ] {
            assert_has!(add, want, "{case}");
        }
    }
}

/// With no key file, a typed passphrase is luksFormat's, in N; nothing in
/// boot.
#[test]
fn crypttab_key_slot_goes_to_the_typed_passphrase() {
    for n in [1, 3] {
        let option = format!("key-slot={n}");
        let b = built_from(&data_luks("", None, &["luks", &option]), &[]);
        assert_empty!(b.problems, "{option}");
        assert_format_slot(&b, &[&format!("--{option}")], &option);
        assert_empty!(boot_key_adds(&b), "{option}");
    }
}

/// None at all, or one that LUKS2 hasn't (a note says so), leaves the steps as
/// they were.
#[test]
fn no_usable_crypttab_key_slot_pins_no_keyslot() {
    // autorewritten
    for (options, noted) in [(&["luks"][..], false), (&["luks", "key-slot=32"], true)] {
        for key in [DATA_KEY, None] {
            let b = built_from(&data_luks("", key, options), &[]);
            // The temporary key's removal says how to test a key against one
            // keyslot (--key-slot=N) should that key be gone
            // (temp_key_gone_text): no keyslot option on any cryptsetup.
            let commands = every_command(&b).replace("--key-slot=N ", "");
            assert_lacks!(commands, "key-slot", "{options:?} {key:?}");
            let said = b.notes.iter().any(|n| n.contains("key-slot=32"));
            assert_eq!(said, noted, "{options:?} {key:?}");
        }
    }
}

/// `luks_keyfile`, whose GRUB reads /boot through cryptroot: / holds /boot.
/// CONTAINER: further fields of the container; OPTIONS: crypttab's.
fn grub_through_cryptroot(container: &str, options: &[&str]) -> Value {
    // autorewritten
    let boot = r#",
      {"spec": "UUID=0b0e2c6e-1111-4222-8333-444455556666", "file": "/boot", "type": "ext4", "options": "defaults", "freq": 0, "passno": 2, "resolves_to": "vda1"}"#;
    let version = r#""label": null, "version": "2""#;
    let dump = swapped_all(
        &sample::luks_keyfile(),
        &[
            (boot, ""),
            (
                &format!(r#"{version}}}, "x""#),
                &format!(r#"{version}{container}}}, "x""#),
            ),
        ],
    );
    let mut v = json(&dump);
    let mounts = r#"[{"target": "/", "source": "/dev/mapper/cryptroot", "device": "dm-1", "fstype": "btrfs", "size_bytes": 14178844672, "used_bytes": 2147483648}]"#;
    set(&mut v, "storage.mounts", json(mounts));
    set(&mut v, "storage.crypttab.0.options", options.to_vec());
    let default_grub = json(r#"{"GRUB_ENABLE_CRYPTODISK": "y"}"#);
    set(&mut v, "boot.grub.default_grub", default_grub);
    v
}

/// GRUB reads encrypted disks with any `GRUB_ENABLE_CRYPTODISK` that starts with
/// `y`: crypttab's key file alone would leave its prompt without an answer, so
/// the plan has a passphrase too.
#[test]
fn grub_cryptodisk_is_on_by_its_first_letter() {
    let assemble = |setting: &str| {
        let mut v = grub_through_cryptroot("", &["luks"]);
        set(&mut v, "boot.grub.default_grub.GRUB_ENABLE_CRYPTODISK", setting);
        let b = built_from(&v, &[]);
        assert_empty!(b.problems, "{setting}");
        steps(&b, Stage::Assemble).join("\n")
    };
    let (on, off) = (assemble("y"), assemble("n"));
    assert_has!(on, "luksAddKey");
    assert_lacks!(off, "luksAddKey");
    for setting in ["yes", "\"yes\"", "'y'"] {
        assert_eq!(assemble(setting), on, "{setting}");
    }
    for setting in ["true", "1", "Y", "", "$X"] {
        assert_eq!(assemble(setting), off, "{setting}");
    }
}

/// A link refusal's text with crypttab's key-slot=N names the keyslot that
/// the format stage put its key in (luksFormat's --key-slot=M) as the one a
/// temporary key is in (`crate::keylink`'s `refused_text` works M out on its
/// own): with the temporary key alone (`Kept::Temp`) and beside GRUB's
/// passphrase (`Kept::TempOr`), for N 0 and not 0; and only if the format
/// stage had no --key-file, whose key M would hold instead.
#[test]
fn a_key_slot_refusal_names_the_format_stage_keyslot() {
    // autorewritten
    for n in 0..3 {
        let option = format!("key-slot={n}");
        let options = ["luks", &*option];
        let data = json(&data_luks("", DATA_KEY, &options));
        let grub = grub_through_cryptroot("", &options);
        for (v, dev, has_passphrase) in [(data, "/dev/vdb2", false), (grub, "/dev/vdb3", true)] {
            let case = format!("{dev}, {option}");
            let b = built_from(&v, &[]);
            assert_empty!(b.problems, "{case}");
            let others = if n == 0 { 1 } else { 0 };
            assert_format_slot(&b, &[&format!("--key-slot={others}")], &case);

            let add = key_add_of(&b);
            let grubs = "else leave --key-file=OLD out and type the passphrase GRUB asks for";
            assert_eq!(add.contains(grubs), has_passphrase, "{case}: {add}");
            assert_has!(
                add,
                format!(
                    "; if the format stage had no --key-file, that boot stage also removes its temporary key from keyslot {others} while this run still has the key, else (a reboot since) the key stays in keyslot {others}: remove it then (cryptsetup luksKillSlot --key-file=FILE {dev} {others})"
                ),
                "{case}"
            );
            let kills = add.matches("luksKillSlot --key-file=FILE").count();
            assert_eq!(kills, 1, "{case}: {add}");

            // The temporary key's removal, its own step or the end of the one
            // that adds the key file's keyslot (GRUB's cryptodisk): a key step
            // that `warns`, so the terminal has its warning should the
            // temporary key be gone (temp_key_removal).
            let boot = b.stage(Stage::Boot).iter();
            let removes = |c: &&Cmd| c.argv.last().is_some_and(|a| a.contains("luksRemoveKey"));
            let removals: Vec<&Cmd> = boot.filter(removes).collect();
            assert_eq!(removals.len(), 1, "{case}: {removals:#?}");
            assert!(removals[0].warns && removals[0].key_step, "{case}");
        }
    }
}

// The key step's script as the plan writes it, run by sh with a fake bko-holt
// (`BKO_HOLT`, as exec gives a key step), which finds crypttab's key file in
// the restored tree or refuses it, and a fake cryptsetup.

/// The key file is there, as /t/root/k; it is refused with no link on its
/// path; and with one.
const FOUND: i32 = 0;
const NOT_THERE: i32 = 3;
const LINKED: i32 = 4;

/// What the fake bko-holt says, exiting $`KEY_FILE`.
const FAKE_HOLT: &str = r#"case $KEY_FILE in
0) echo /t/root/k; exit ;;
3) why='not in the restored tree' ;;
4) why='leads to /gone, dangling' ;;
esac
to=2 label=
for arg; do case $arg in --warn) label='warning: ' ;; --why-on-stdout) to=1 ;; esac; done
echo "${label}bko-holt key-path: /etc/keys/data.key: $why" >&$to
exit $KEY_FILE"#;

/// A key step, and the machine that it runs on.
struct KeyStep {
    script: String,
    bin: String,
    dir: TempDir,
}

/// How a run of it ended: its exit status, what it said, and the cryptsetup
/// commands that it ran.
struct Ended {
    status: Option<i32>,
    said: String,
    ran: Vec<String>,
}

impl KeyStep {
    /// The one of a plan with --key-file, crypttab having OPTIONS.
    /// CRYPTSETUP is the fake's script, after the line that logs it; the
    /// files that it names are in $D.
    fn new(tag: &str, options: &[&str], cryptsetup: &str) -> Self {
        // autorewritten
        let b = built_from(&data_luks("", DATA_KEY, options), DATA_KEY_GIVEN);
        assert_empty!(b.problems);
        let step = key_step_of(&b);
        assert!(step.warns, "{step:?}");
        // The temporary key goes in it, not in a step of its own.
        let key_steps = b.stage(Stage::Boot).iter().filter(|c| c.key_step);
        assert_eq!(key_steps.count(), 1);

        let dir = TempDir::new(tag);
        let cryptsetup = format!("echo \"cryptsetup $*\" >> $D/log\n{cryptsetup}");
        // CMPERR: cmp's exit (127: there is none; 2: a file it can't read).
        let cmp = r#"[ -z "$CMPERR" ] || exit $CMPERR; exec /usr/bin/cmp "$@""#;
        let bin = fakes(
            dir.path(),
            &[
                ("holt", FAKE_HOLT.into()),
                ("cryptsetup", cryptsetup),
                ("cmp", cmp.into()),
            ],
        );
        let script = step.argv.last().unwrap().clone();
        Self { script, bin, dir }
    }

    fn file(&self, name: &str) -> PathBuf {
        self.dir.path().join(name)
    }

    /// Runs it with the key file as `KEY_FILE` says and ENV for the fakes.
    fn run(&self, key_file: i32, env: &[(&str, &str)]) -> Ended {
        // autorewritten
        let _ = std::fs::remove_file(self.file("log"));
        let output = Command::new("/bin/sh")
            .args(["-c", &self.script])
            .env("BKO_HOLT", format!("{}/holt", self.bin))
            .env("KEY_FILE", key_file.to_string())
            .env("D", self.dir.path())
            .envs(env.iter().copied())
            .env("PATH", format!("{}:/usr/bin:/bin", self.bin))
            .output()
            .unwrap();
        let log = std::fs::read_to_string(self.file("log")).unwrap_or_default();
        Ended {
            status: output.status.code(),
            said: err_of(&output),
            ran: log.lines().map(str::to_string).collect(),
        }
    }
}

/// A test that the key of FILE opens the device, in the keyslot of SLOT
/// (" --key-slot=0") or in any ("").
fn tested(slot: &str, file: &str) -> String {
    format!("cryptsetup open --test-passphrase{slot} --key-file={file} /dev/vdb2")
}

/// A cryptsetup where --key-file's key opens a keyslot, or not, as $ANY and,
/// asked for keyslot 0 alone, $SLOT0 say.
const GIVEN_KEY_OPENS: &str = r#"case "$*" in
*--test-passphrase*--key-slot=*--key-file=/root/pass*) exit $SLOT0 ;;
*--test-passphrase*--key-file=/root/pass*) exit $ANY ;;
*--test-passphrase*) exit 2 ;;
esac"#;

/// Crypttab's key file refused with no link on its path fails the step, no key
/// tested, nothing labelled a warning.
#[test]
fn a_key_step_fails_without_the_key_file() {
    // autorewritten
    for options in [&["luks"][..], &["luks", "key-slot=0"]] {
        let step = KeyStep::new("key-step-none", options, GIVEN_KEY_OPENS);
        let ended = step.run(NOT_THERE, &[("ANY", "0"), ("SLOT0", "0")]);
        assert_eq!(ended.status, Some(3), "{options:?}");
        let why = "bko-holt key-path: /etc/keys/data.key: not in the restored tree\n";
        assert!(ended.said.starts_with(why), "{}", ended.said);
        assert_has!(
            ended.said,
            "put /etc/keys/data.key back in the restored tree"
        );
        assert_lacks!(ended.said, "warning");
        assert_empty!(ended.ran, "{options:?}");
    }
}

const LEADS_NOWHERE: &str = "bko-holt key-path: /etc/keys/data.key: leads to /gone, dangling\n";

/// Refused with a link, it gets no keyslot and a warning once --key-file's key
/// opens the container; with crypttab's key-slot=0 only if it opens keyslot 0,
/// the one that the restored boot tries, which the format stage left free for
/// the key file (`crypttab_key_slot_goes_to_the_key_file`).
#[test]
fn a_key_step_goes_on_without_a_linked_key_file() {
    // autorewritten
    let any = tested("", "/root/pass");
    let slot_0 = tested(" --key-slot=0", "/root/pass");
    for (options, tests) in [
        (&["luks"][..], vec![any.clone()]),
        (&["luks", "key-slot=0"], vec![any, slot_0]),
    ] {
        let step = KeyStep::new("key-step-linked", options, GIVEN_KEY_OPENS);
        let ended = step.run(LINKED, &[("ANY", "0"), ("SLOT0", "0")]);
        assert_eq!(ended.status, Some(0), "{options:?}: {}", ended.said);
        let why = format!("warning: {LEADS_NOWHERE}");
        assert!(ended.said.starts_with(&why), "{}", ended.said);
        assert_has!(
            ended.said,
            "warning: data: the restored key file /etc/keys/data.key has a symbolic link on its path"
        );
        assert_eq!(ended.ran, tests, "{options:?}");
    }
}

/// Where --key-file's key doesn't open the container either, or, with
/// key-slot=0, only another keyslot (0 is empty: exit 1), the step fails,
/// nothing changed.
#[test]
fn a_key_step_fails_when_neither_key_opens() {
    // autorewritten
    let or_by_hand = "cryptsetup luksAddKey --key-slot=0 --key-file=OLD /dev/vdb2 FILE";
    for (options, opens, says) in [
        (
            &["luks"][..],
            [("ANY", "2"), ("SLOT0", "2")],
            &["Nor does --key-file's key open /dev/vdb2:"][..],
        ),
        (
            &["luks", "key-slot=0"],
            [("ANY", "0"), ("SLOT0", "1")],
            &[
                "Nor does --key-file's key open keyslot 0 of /dev/vdb2",
                or_by_hand,
            ],
        ),
    ] {
        let step = KeyStep::new("key-step-neither", options, GIVEN_KEY_OPENS);
        let ended = step.run(LINKED, &opens);
        assert_eq!(ended.status, Some(4), "{options:?}");
        assert!(ended.said.starts_with(LEADS_NOWHERE), "{}", ended.said);
        for say in says {
            assert_has!(ended.said, say);
        }
        assert_lacks!(ended.said, "warning");
        assert_lacks!(ended.ran, "luksAddKey", "{options:?}");
    }
}

/// --key-file unreadable (exit 1 on any keyslot): cryptsetup's own exit,
/// keyslot 0 never asked, not that it doesn't open it.
#[test]
fn a_key_step_fails_with_cryptsetups_exit_when_a_key_cant_be_tested() {
    // autorewritten
    let options = ["luks", "key-slot=0"];
    let step = KeyStep::new("key-step-unread", &options, GIVEN_KEY_OPENS);
    let ended = step.run(LINKED, &[("ANY", "1"), ("SLOT0", "1")]);
    assert_eq!(ended.status, Some(1), "{}", ended.said);
    assert_has!(
        ended.said,
        "cryptsetup open --test-passphrase on /dev/vdb2: exit 1"
    );
    assert_lacks!(ended.said, "Nor does");
    assert_lacks!(ended.said, "warning");
    assert_lacks!(ended.ran, "--key-slot=");
    assert_lacks!(ended.ran, "luksAddKey");
}

// A format stage that had no --key-file made the container with a temporary
// key: the key step after it, now with --key-file, also removes that key's
// keyslot (commands::given_temp_key_removal), and only when the key file, or
// --key-file's key where it is refused for a link, is shown to open the device
// right before.

/// A cryptsetup that keeps which keys open the device: $D/added once
/// luksAddKey ran, $D/removed once luksRemoveKey did.  The temporary key,
/// $D/tmp, opens until removed; --key-file's, $D/pass, always; the key file
/// once added.  But BREAK=g or k: --key-file's or the key file no longer opens
/// after the removal; BREAK=G or K: never.  FAILADD, FAILRM: luksAddKey's and
/// luksRemoveKey's exit, changing nothing; TMPERR: that of the temporary key's
/// test.
const KEEPS_KEYS: &str = r#"broken() { [ "$BREAK" = "$2" ] || { [ -e $D/removed ] && [ "$BREAK" = "$1" ]; }; }
case "$* " in
*luksAddKey*) [ -z "$FAILADD" ] || exit $FAILADD; touch $D/added ;;
*luksRemoveKey*) [ -z "$FAILRM" ] || exit $FAILRM; touch $D/removed ;;
*--test-passphrase*--key-file=$D/tmp\ *) [ -z "$TMPERR" ] || exit $TMPERR; [ ! -e $D/removed ] || exit 2 ;;
*--test-passphrase*--key-file=$D/pass\ *) ! broken g G || exit 2 ;;
*--test-passphrase*) [ -e $D/added ] && ! broken k K || exit 2 ;;
esac"#;

/// A temporary key's bytes: some of its own, or those of --key-file's, which
/// is then the key of its keyslot.
const RANDOM: Option<&str> = Some("random");
const THE_SAME: Option<&str> = Some("the passphrase");

/// The key step on such a container, crypttab with key-slot=0 or no key-slot=.
struct TempKeyStep {
    step: KeyStep,
    /// The keyslot that the key file's must be: " --key-slot=0", or "".
    slot: &'static str,
    /// The files of the temporary key and of --key-file's.
    tmp: String,
    given: String,
}

impl TempKeyStep {
    /// Without and with key-slot=0.
    fn both(tag: &str) -> [Self; 2] {
        // autorewritten
        let of = |options: &[&str], slot| {
            let mut step = KeyStep::new(tag, options, KEEPS_KEYS);
            let tmp = step.file("tmp").display().to_string();
            let given = step.file("pass").display().to_string();
            let temporary = format!("{RUN_DIR}/keys/data");
            step.script = step
                .script
                .replace(&temporary, &tmp)
                .replace("/root/pass", &given);
            Self {
                step,
                slot,
                tmp,
                given,
            }
        };
        [
            of(&["luks"], ""),
            of(&["luks", "key-slot=0"], " --key-slot=0"),
        ]
    }

    /// Runs it on a container as the format stage left it, with the temporary
    /// key TMP there, or gone (None: a format stage with --key-file, or a
    /// reboot since).
    fn run(&self, key_file: i32, tmp: Option<&str>, env: &[(&str, &str)]) -> Ended {
        for state in ["added", "removed", "tmp"] {
            let _ = std::fs::remove_file(self.step.file(state));
        }
        std::fs::write(&self.given, "the passphrase").unwrap();
        if let Some(bytes) = tmp {
            std::fs::write(&self.tmp, bytes).unwrap();
        }
        self.step.run(key_file, env)
    }

    fn test_of_key_file(&self) -> String {
        tested(self.slot, "/t/root/k")
    }

    fn addition(&self) -> String {
        let (given, slot) = (&self.given, self.slot);
        format!("cryptsetup luksAddKey --key-file={given}{slot} /dev/vdb2 /t/root/k")
    }

    fn removal(&self) -> String {
        format!("cryptsetup luksRemoveKey /dev/vdb2 {}", self.tmp)
    }
}

/// Once the restored key file's keyslot is in place, and the key file shown
/// to open the device right before; it and --key-file's key are then shown to
/// open it still.
#[test]
fn a_key_step_removes_the_format_stages_temporary_key() {
    // autorewritten
    for t in TempKeyStep::both("temp-key-goes") {
        let ended = t.run(FOUND, RANDOM, &[]);
        assert_eq!(ended.status, Some(0), "{}", ended.said);
        assert_empty!(ended.said);
        assert_eq!(
            ended.ran,
            [
                t.test_of_key_file(),
                t.addition(),
                tested("", &t.tmp),
                tested("", &t.given),
                t.test_of_key_file(),
                t.removal(),
                t.test_of_key_file(),
                tested("", &t.given),
            ]
        );
        // Run again: the temporary key's file is still there, its keyslot
        // gone.
        let ended = t.step.run(FOUND, &[]);
        assert_eq!(ended.status, Some(0), "{}", ended.said);
        assert_lacks!(ended.ran, "luksRemoveKey");
        assert_lacks!(ended.ran, "luksAddKey");
        assert_has!(ended.ran, format!("--key-file={} ", t.tmp));
    }
}

/// The temporary key gone, or --key-file holding its bytes, whose keyslot it
/// then is: the key file's keyslot alone, silently.
#[test]
fn a_key_step_with_no_temporary_key_to_remove() {
    // autorewritten
    for t in TempKeyStep::both("temp-key-none") {
        for tmp in [None, THE_SAME] {
            let ended = t.run(FOUND, tmp, &[]);
            assert_eq!(ended.status, Some(0), "{tmp:?}: {}", ended.said);
            assert_empty!(ended.said, "{tmp:?}");
            assert_eq!(ended.ran, [t.test_of_key_file(), t.addition()], "{tmp:?}");
        }
        // The key file refused for a link, too.
        let ended = t.run(LINKED, None, &[]);
        assert_eq!(ended.status, Some(0), "{}", ended.said);
        assert_lacks!(ended.ran, "luksRemoveKey");
        assert_lacks!(ended.ran, t.tmp);
    }
}

/// cmp failing (none on PATH, a file it can't read): nothing proves that
/// --key-file's key isn't the temporary key, so its keyslot stays, with a
/// warning, the step going on.  With the temporary key the only keyslot that
/// --key-file's key opens, a removal would leave none of its own.
#[test]
fn a_temporary_key_that_cant_be_compared_stays() {
    // autorewritten
    for t in TempKeyStep::both("temp-key-cmp") {
        for (key_file, tmp, exit) in [
            (FOUND, THE_SAME, "127"),
            (FOUND, RANDOM, "2"),
            (LINKED, THE_SAME, "127"),
        ] {
            let ended = t.run(key_file, tmp, &[("CMPERR", exit)]);
            let case = format!("{key_file} {tmp:?} {exit}: {}", ended.said);
            assert_eq!(ended.status, Some(0), "{case}");
            assert_lacks!(ended.ran, "luksRemoveKey", "{case}");
            assert_lacks!(ended.ran, t.tmp, "{case}");
            let warnings = ended.said.lines().map(str::to_string);
            let warnings: Vec<String> = warnings.collect();
            assert_starts!(
                warnings,
                format!(
                    "warning: data: cmp could not compare --key-file's key with the temporary key {} (exit {exit}), so the temporary key's keyslot on /dev/vdb2",
                    t.tmp
                ),
                "{case}"
            );
            assert_has!(
                warnings,
                "Never remove the last keyslot a key you have opens.",
                "{case}"
            );
            if key_file == FOUND {
                assert!(ended.said.starts_with("warning: data: cmp"), "{case}");
            }
        }
    }
}

/// The key file, or --key-file's key, which opened it before: the step fails,
/// saying so.
#[test]
fn a_key_that_no_longer_opens_after_the_removal_fails_the_step() {
    // autorewritten
    for t in TempKeyStep::both("temp-key-after") {
        let key_files = "the restored key file /etc/keys/data.key";
        for (key_file, breaks, lost) in [
            (FOUND, "k", key_files),
            (FOUND, "g", "--key-file's key"),
            (LINKED, "g", "--key-file's key"),
        ] {
            let ended = t.run(key_file, RANDOM, &[("BREAK", breaks)]);
            let case = format!("{key_file} {breaks}");
            assert_eq!(ended.status, Some(1), "{case}: {}", ended.said);
            assert_has!(ended.ran, "luksRemoveKey", "{case}");
            for want in [
                format!(
                    "data: the temporary key {}'s keyslot on /dev/vdb2 was removed",
                    t.tmp
                ),
                format!("but then {lost} no longer opened /dev/vdb2"),
                "cryptsetup luksDump /dev/vdb2".to_string(),
            ] {
                assert_has!(ended.said, want, "{case}");
            }
        }
    }
}

/// luksAddKey failing: --key-file's key opens no keyslot (the plain mixed
/// case: the temporary key's is the only one, exit 2), or crypttab's keyslot
/// is taken (exit 1).  The step ends there, with its status; after the
/// luksAddKey comes only a test of --key-file's key.  That this one doesn't
/// open the device is said in words, and that the temporary key's keyslot
/// stays, while the run has that key (and only then); with a key that opens
/// it, cryptsetup's own word stands alone.
#[test]
fn a_key_step_whose_addition_fails_removes_nothing() {
    // autorewritten
    for t in TempKeyStep::both("temp-key-add") {
        for (exit, breaks, tmp) in [(2, "G", RANDOM), (2, "G", None), (1, "", RANDOM)] {
            let fail = exit.to_string();
            let ended = t.run(FOUND, tmp, &[("BREAK", breaks), ("FAILADD", &fail)]);
            let case = format!("{exit} {breaks} {tmp:?}: {}", ended.said);
            assert_eq!(ended.status, Some(exit), "{case}");
            assert_eq!(
                ended.ran,
                [t.test_of_key_file(), t.addition(), tested("", &t.given)],
                "{case}"
            );
            assert!(!t.step.file("removed").exists(), "{case}");
            if breaks.is_empty() {
                assert_empty!(ended.said, "{case}");
                continue;
            }
            assert_has!(
                ended.said,
                "data: --key-file's key does not open /dev/vdb2, so no keyslot of the restored key file /etc/keys/data.key was added and none removed. Give --key-file data=FILE with a key that opens /dev/vdb2, or run the boot stage again without --key-file, before rebooting",
                "{case}"
            );
            let stays = format!(
                "data: the temporary key {}'s keyslot on /dev/vdb2 (a format stage without --key-file made /dev/vdb2 with it) stays",
                t.tmp
            );
            assert_eq!(ended.said.contains(&stays), tmp.is_some(), "{case}");
        }
    }
}

/// The key file not opening the device right before the removal (its keyslot
/// "added", or found, but it doesn't open), and, where it is refused for a
/// link, --key-file's key opening nothing.
#[test]
fn a_key_step_removes_nothing_when_no_key_opens_right_before() {
    // autorewritten
    for t in TempKeyStep::both("temp-key-before") {
        let ended = t.run(FOUND, RANDOM, &[("BREAK", "K")]);
        assert_eq!(ended.status, Some(1), "{}", ended.said);
        assert_lacks!(ended.ran, "luksRemoveKey");
        for want in [
            "data: the restored key file /etc/keys/data.key does not open /dev/vdb2, so no keyslot was removed: the temporary key",
            "on /dev/vdb2 (a format stage without --key-file made /dev/vdb2 with it) stays.",
        ] {
            assert_has!(ended.said, want);
        }
        let ended = t.run(LINKED, RANDOM, &[("BREAK", "G")]);
        assert_eq!(ended.status, Some(4), "{}", ended.said);
        assert_lacks!(ended.ran, "luksRemoveKey");
    }
}

/// With its status, and no test after it.
#[test]
fn a_removal_that_fails_fails_the_key_step() {
    // autorewritten
    for t in TempKeyStep::both("temp-key-fails") {
        for key_file in [FOUND, LINKED] {
            let ended = t.run(key_file, RANDOM, &[("FAILRM", "1")]);
            assert_eq!(ended.status, Some(1), "{key_file}: {}", ended.said);
            assert_eq!(ended.ran.last(), Some(&t.removal()), "{key_file}");
        }
        // The temporary key's test failing other than by not opening (no
        // memory for argon2): nothing is removed.
        let ended = t.run(FOUND, RANDOM, &[("TMPERR", "5")]);
        assert_eq!(ended.status, Some(5), "{}", ended.said);
        assert_lacks!(ended.ran, "luksRemoveKey");
        assert_has!(ended.said, "exit 5");
    }
}

/// --key-file's key opening it (keyslot 0 with key-slot=0): a warning, no
/// keyslot of the key file, and the temporary key goes, --key-file's key shown
/// to open the device right before and after.
#[test]
fn a_linked_key_files_key_step_removes_the_temporary_key() {
    // autorewritten
    for t in TempKeyStep::both("temp-key-linked") {
        let ended = t.run(LINKED, RANDOM, &[]);
        assert_eq!(ended.status, Some(0), "{}", ended.said);
        assert_has!(
            ended.said,
            "warning: data: the restored key file /etc/keys/data.key has a symbolic link"
        );
        assert_lacks!(ended.ran, "luksAddKey");
        let test_of_given = tested(t.slot, &t.given);
        let last = &ended.ran[ended.ran.len() - 4..];
        assert_eq!(
            last,
            [
                tested("", &t.tmp),
                test_of_given.clone(),
                t.removal(),
                test_of_given,
            ]
        );
    }
}

// What the key file's keyslot costs to open (crypto-keyslot-pbkdf-cost): what
// the source's did, not what cryptsetup benchmarks on the machine load runs on
// (a 3 GiB rescuer gave a 1 GiB machine's key file an argon2 keyslot asking for
// 1 GiB, which it can't open at boot: emergency mode).

/// A keyslot cheaper than `ARGON2_SLOT0`, and its cost.
const CHEAP_SLOT0: &str = r#"{"id": "0", "type": "luks2", "key_bits": 512, "kdf": "argon2id", "kdf_hash": null, "kdf_time": 7, "kdf_memory": 367312, "kdf_cpus": 2, "kdf_iterations": null}"#;
const CHEAP: &str =
    "--pbkdf=argon2id --pbkdf-memory=367312 --pbkdf-parallel=2 --pbkdf-force-iterations=7";

/// systemd-cryptenroll's minimal keyslot 1, and the token that holds it.
const TOKENS_SLOT1: &str = r#"{"id": "1", "type": "luks2", "key_bits": 512, "kdf": "pbkdf2", "kdf_hash": "sha512", "kdf_iterations": 1000}"#;
const TPM_TOKEN: &str = r#"{"id": "0", "type": "systemd-tpm2", "keyslots": ["1"]}"#;

/// crypttab's key-slot=N takes keyslot N's cost; with no key-slot=, the
/// cheapest keyslot that no token names, wherever it is.
#[test]
fn the_restored_key_files_keyslot_costs_what_the_sources_did() {
    // autorewritten
    let cheap_and_dear = header(&format!("{CHEAP_SLOT0}, {}", as_slot_1(ARGON2_SLOT0)), "");
    let dear_and_cheap = header(&format!("{ARGON2_SLOT0}, {}", as_slot_1(CHEAP_SLOT0)), "");
    let with_a_tokens = header(&format!("{CHEAP_SLOT0}, {TOKENS_SLOT1}"), TPM_TOKEN);
    let dear =
        "--pbkdf=argon2id --pbkdf-memory=1048576 --pbkdf-parallel=4 --pbkdf-force-iterations=4";
    let slot_1 = format!("{dear} --key-slot=1");
    let slot_0 = format!("{CHEAP} --key-slot=0");
    for (header, options, args, cost) in [
        (&header(CHEAP_SLOT0, ""), &["luks"][..], &[][..], CHEAP),
        (&header(CHEAP_SLOT0, ""), &["luks"], DATA_KEY_GIVEN, CHEAP),
        (&cheap_and_dear, &["luks", "key-slot=1"], &[], &slot_1),
        (&cheap_and_dear, &["luks", "key-slot=0"], &[], &slot_0),
        (&dear_and_cheap, &["luks"], &[], CHEAP),
        (&with_a_tokens, &["luks"], &[], CHEAP),
    ] {
        let b = built_from(&data_luks(header, DATA_KEY, options), args);
        let case = format!("{header} {options:?} {args:?}");
        assert_empty!(b.problems, "{case}");
        let add = format!(" {cost} /dev/vdb2 \"$k\"");
        assert_has!(key_add_of(&b), add, "{case}");
    }
}

/// A header with no PBKDF recorded, or only a token's keyslot, and LUKS1
/// (PBKDF2, no memory cost), get no --pbkdf: a benchmark, as before.
#[test]
fn a_key_files_keyslot_of_unknown_cost_is_benchmarked() {
    // autorewritten
    let bare = header(r#"{"id": "0", "type": "luks2", "key_bits": 512}"#, "");
    let only_a_tokens = header(TOKENS_SLOT1, TPM_TOKEN);
    let luks2 = |header: &str| json(&data_luks(header, DATA_KEY, &["luks"]));
    for (case, v) in [
        ("nothing recorded", luks2("")),
        ("no PBKDF", luks2(&bare)),
        ("a token's alone", luks2(&only_a_tokens)),
        (
            "LUKS1",
            data_luks1(r#", "keyslot_iterations": 1075462"#, DATA_KEY),
        ),
    ] {
        assert_has!(
            key_add_of(&built_from(&v, &[])),
            format!("luksAddKey --key-file={RUN_DIR}/keys/data /dev/vdb2 "),
            "{case}"
        );
    }
}

/// Where GRUB reads /boot through it: beside the passphrase, with the
/// temporary key and without (asked).
#[test]
fn a_key_files_keyslot_beside_grubs_passphrase_costs_what_the_sources_did() {
    let v = grub_through_cryptroot(&header(CHEAP_SLOT0, ""), &["luks"]);
    let add = key_add_of(&built_from(&v, &[]));
    for want in [
        format!("cryptsetup luksAddKey --key-file={RUN_DIR}/keys/cryptroot {CHEAP} /dev/vdb3 "),
        format!("else cryptsetup luksAddKey {CHEAP} /dev/vdb3 "),
    ] {
        assert_has!(add, want);
    }
}

// The dump's record of crypttab's key file (`content.crypttab_key_file`): its
// keyslot goes back with the source's number and cost, in all three
// luksAddKeys, whatever the cheapest keyslot is; luksFormat's key and the new
// passphrase keep out of that number, at the cost they had without the record.

/// The record that the key file opens SLOT (JSON).
fn key_file_in(slot: &str) -> String {
    format!(r#", "crypttab_key_file": {{"key_file": "/etc/keys/data.key", "slot": {slot}}}"#)
}

/// A passphrase's keyslot 0 takes 4 rounds of argon2id; this one, 5.
const FIVE_SLOT1: &str = r#"{"id": "1", "type": "luks2", "key_bits": 512, "kdf": "argon2id", "kdf_time": 5, "kdf_memory": 1048576, "kdf_cpus": 4}"#;
const FIVE: &str =
    "--pbkdf=argon2id --pbkdf-memory=1048576 --pbkdf-parallel=4 --pbkdf-force-iterations=5";

/// A LUKS2 header with both, and MORE fields.
fn two_slots(more: &str) -> String {
    header(&format!("{ARGON2_SLOT0}, {FIVE_SLOT1}"), "") + more
}

/// The luksFormat of the data container V and the script that adds its key
/// file's keyslot.
#[track_caller]
fn format_and_add(v: &Value, args: &[&str]) -> (String, String) {
    let b = built_from(v, args);
    assert_empty!(b.problems);
    let commands = every_command(&b);
    let format = commands.lines().find(|l| l.contains("luksFormat"));
    (format.unwrap().to_string(), key_add_of(&b))
}

fn luks2_format_and_add(header: &str, options: &[&str], args: &[&str]) -> (String, String) {
    let v = json(&data_luks(header, DATA_KEY, options));
    format_and_add(&v, args)
}

/// Beside a passphrase's slot 0; the temporary key is in slot 31.
#[test]
fn crypttabs_key_file_gets_its_recorded_slot_back() {
    // autorewritten
    let pbkdf2 = "--pbkdf=pbkdf2 --pbkdf-force-iterations=2000000 --hash=sha256";
    for (slot_1, cost) in [(FIVE_SLOT1, FIVE), (PBKDF2_SLOT1, pbkdf2)] {
        let header = header(&format!("{ARGON2_SLOT0}, {slot_1}"), "") + &key_file_in("1");
        let (format, add) = luks2_format_and_add(&header, &["luks"], &[]);
        assert_has!(format, " --pbkdf-force-iterations=4 ");
        assert_has!(format, " --key-slot=31 --key-file=");
        assert_has!(
            add,
            format!("luksAddKey --key-file={RUN_DIR}/keys/data {cost} --key-slot=1 /dev/vdb2 ")
        );
        let (format, add) = luks2_format_and_add(&header, &["luks"], DATA_KEY_GIVEN);
        assert_has!(format, " --pbkdf-force-iterations=4 ");
        assert_lacks!(format, "--key-slot");
        assert_has!(
            add,
            format!("luksAddKey --key-file=/root/pass {cost} --key-slot=1 /dev/vdb2 ")
        );
    }
    // crypttab's key-slot= names it too: as it says, once.
    let two = two_slots(&key_file_in("1"));
    let (format, add) = luks2_format_and_add(&two, &["luks", "key-slot=1"], &[]);
    assert_has!(format, " --key-slot=0 ");
    assert_has!(add, format!("{FIVE} --key-slot=1 /dev/vdb2 "));
}

/// The keyslot is made of the bytes that crypttab's line reads, whether the
/// dump has its options as a list or, edited by hand, as the line does.
#[test]
fn a_key_files_slice_is_read_from_a_list_or_a_line_of_options() {
    // autorewritten
    let listed = ["luks", "keyfile-offset=512", "keyfile-size=4096"];
    let as_list = json(&data_luks("", DATA_KEY, &listed));
    let mut as_line = as_list.clone();
    let options = "luks, keyfile-offset=512,keyfile-size=4096";
    set(&mut as_line, "storage.crypttab.0.options", options);
    for args in [&[], DATA_KEY_GIVEN] {
        let (format, add) = format_and_add(&as_list, args);
        assert_has!(add, " --keyfile-offset=512 --keyfile-size=4096 /dev/vdb2 ");
        assert_has!(
            add,
            " --new-keyfile-offset=512 --new-keyfile-size=4096 /dev/vdb2 "
        );
        assert_eq!(format_and_add(&as_line, args), (format, add), "{args:?}");
    }
    let (_, whole) = luks2_format_and_add("", &["luks"], &[]);
    assert_lacks!(whole, "keyfile-");
}

/// --key-file's key goes in slot 1 then; but if 0 is the source's only slot,
/// its key has it, and the key file cryptsetup's choice.
#[test]
fn a_key_file_recorded_in_slot_0() {
    // autorewritten
    let two = two_slots(&key_file_in("0"));
    let (format, add) = luks2_format_and_add(&two, &["luks"], DATA_KEY_GIVEN);
    assert_has!(format, " --key-slot=1 --key-file=/root/pass ");
    assert_has!(add, "--pbkdf-force-iterations=4 --key-slot=0 ");

    let alone = header(ARGON2_SLOT0, "") + &key_file_in("0");
    let (format, add) = luks2_format_and_add(&alone, &["luks"], DATA_KEY_GIVEN);
    assert_lacks!(format, "--key-slot");
    assert_has!(add, "--pbkdf-force-iterations=4 /dev/vdb2 ");
    let (format, add) = luks2_format_and_add(&alone, &["luks"], &[]);
    assert_has!(format, " --key-slot=31 ");
    assert_has!(add, "--pbkdf-force-iterations=4 --key-slot=0 ");
}

/// The digest's hash, as without a record.
#[test]
fn an_argon2_slot_gets_the_sources_hash_too() {
    let hash = r#", "digest_hashes": ["sha512"]"#;
    let header = two_slots(&(hash.to_string() + &key_file_in("1")));
    let (_, add) = luks2_format_and_add(&header, &["luks"], DATA_KEY_GIVEN);
    assert_has!(add, format!("{FIVE} --hash=sha512 --key-slot=1 /dev/vdb2 "));
}

/// The recorded iterations; with none, or more than a LUKS1 header holds, a
/// benchmark, as before.
#[test]
fn a_luks1_key_file_gets_its_recorded_iterations() {
    // autorewritten
    let plan = |record: &str| {
        let header = r#", "keyslots_active": 8, "keyslot_iterations": 1075462"#;
        format_and_add(&data_luks1(&(header.to_string() + record), DATA_KEY), &[])
    };
    let with_iterations = |n: u64| {
        let iterations = format!(r#""slot": 7, "iterations": {n}"#);
        swapped(&key_file_in("7"), r#""slot": 7"#, &iterations)
    };
    // The second is a fast machine's, past luks1digest::ITERATIONS_MAX.
    for n in [2_000_000, 12_000_000] {
        let (format, add) = plan(&with_iterations(n));
        assert_has!(format, " --key-slot=6 --key-file=");
        assert_has!(
            add,
            format!(" --pbkdf-force-iterations={n} --key-slot=7 /dev/vdb2 ")
        );
    }
    assert_eq!(plan(&key_file_in("7")), plan(""));
    assert_eq!(plan(&with_iterations(1 << 32)), plan(""));
}

/// Another file's, a slot that the header hasn't or a token holds, or not
/// crypttab's key-slot=, or no slot: it counts as none, the plan of an older
/// dump.
#[test]
fn a_record_that_doesnt_fit_counts_as_none() {
    // autorewritten
    let without = luks2_format_and_add(&two_slots(""), &["luks"], &[]);
    for record in [
        swapped(&key_file_in("1"), "data.key", "old.key"),
        key_file_in("32"),
        key_file_in("2"),
        key_file_in("null"),
        key_file_in(r#""1""#),
        r#", "crypttab_key_file": 5"#.to_string(),
    ] {
        let with = luks2_format_and_add(&two_slots(&record), &["luks"], &[]);
        assert_eq!(with, without, "{record}");
    }

    let slot_0 = ["luks", "key-slot=0"];
    assert_eq!(
        luks2_format_and_add(&two_slots(&key_file_in("1")), &slot_0, &[]),
        luks2_format_and_add(&two_slots(""), &slot_0, &[])
    );

    let slots = format!("{ARGON2_SLOT0}, {FIVE_SLOT1}");
    let token = r#"{"id": "0", "type": "systemd-recovery", "keyslots": ["1"]}"#;
    let tokens = header(&slots, token);
    assert_eq!(
        luks2_format_and_add(&(tokens.clone() + &key_file_in("1")), &["luks"], &[]),
        luks2_format_and_add(&tokens, &["luks"], &[])
    );
}

/// GRUB reads /boot through it: the new passphrase in slot 0, the key file in
/// slot 1, with the temporary key and without.
#[test]
fn a_recorded_key_file_beside_grubs_passphrase() {
    // autorewritten
    let plan = |record: &str| {
        let slots = format!("{ARGON2_SLOT0}, {PBKDF2_SLOT1}");
        let dump = grub_luks_layout(&slots, Some("/etc/keys/root.key"), GRUB_212);
        let tokens = r#""tokens": []"#;
        let with_record = format!("{tokens}{record}}}, \"x\"");
        built_from(
            &swapped(&dump, &format!("{tokens}}}, \"x\""), &with_record),
            &[],
        )
    };
    let b = plan(&swapped(&key_file_in("1"), "data.key", "root.key"));
    let cost = "--pbkdf=pbkdf2 --pbkdf-force-iterations=2000000 --hash=sha256";
    let add = key_add_of(&b);
    for want in [
        format!("luksAddKey --key-file={RUN_DIR}/keys/cryptroot {cost} --key-slot=1 /dev/vdb3 "),
        format!("else cryptsetup luksAddKey {cost} --key-slot=1 /dev/vdb3 "),
    ] {
        assert_has!(add, want);
    }
    let asked = root_passphrase(&b);
    assert_eq!(
        swapped(&asked, " --key-slot=0 ", " "),
        root_passphrase(&plan(""))
    );
}

/// A LUKS2 header that the dump kept is written back with the source's
/// keyslots, its key file's among them: the boot stage adds none.
#[test]
fn boot_stage_adds_no_keyslot_to_a_kept_header() {
    let mut v = json(&data_luks("", DATA_KEY, &["luks"]));
    key_add_of(&built_from(&v, &[]));
    keep_data_header(&mut v);
    let boot = boot_text(&built_from(&v, &[]));
    assert_lacks!(boot, "luksAddKey");
    assert_lacks!(boot, "luksRemoveKey");
}

/// crypto-6: KDE Linux and GNOME OS with a second disk, a LUKS2 data
/// container that crypttab opens with a key file.  It is made with a
/// temporary key, which the boot stage wipes: the key file's keyslot must be
/// added first, or load must refuse.
#[test]
#[ignore = "crypto-6: KDE Linux/GNOME OS crypttab key file gets no keyslot"]
fn a_crypttab_key_file_gets_its_keyslot_on_the_image_based_systems_too() {
    // autorewritten
    let disk = json(&format!(
        r#"{{"name": "vdc", "kind": "disk", "size_bytes": 1073741824, "logical_sector_size": 512, "partition_table": null, "partitions": [], {}}}"#,
        data_content("")
    ));
    let mapping = json(
        r#"{"name": "dm-9", "kind": "dm", "size_bytes": 1056964608, "slaves": ["vdc"], "holders": [],
            "content": {"type": "ext4", "usage": "filesystem", "uuid": "e4e4e4e4-0000-4000-8000-000000000004", "label": null, "block_size": 4096, "blocks": 258048, "size_bytes": 1056964608, "blocks_per_group": 32768, "inode_size": 256, "free_blocks": 200000, "features": ["has_journal", "extent", "64bit"]},
            "dm": {"dm_name": "data", "mapper_path": "/dev/mapper/data", "target": "crypt", "crypt_type": "LUKS2"}}"#,
    );
    let crypttab = data_crypttab("vdc", DATA_KEY, &["luks"]);
    let crypttab = json(&format!("{{{crypttab}}}")).get("crypttab").cloned();
    let mut wrong = vec![];
    for guest in ["kdelinux", "gnomeos51"] {
        let mut v = json(&corpus_json(guest));
        assert_empty!(built_from(&v, &[]).problems, "{guest}");
        for (list, item) in [("disks", &disk), ("dm_devices", &mapping)] {
            let list = at_mut(&mut v, &format!("storage.{list}"));
            list.as_array_mut().unwrap().push(item.clone());
        }
        set(&mut v, "storage.crypttab", crypttab.clone().unwrap());
        let b = built_on(&v, &[("vda", "vdb"), ("vdc", "vdd")], &[]);
        let made = format!("of={RUN_DIR}/keys/data ");
        assert_has!(every_command(&b), made, "{guest}");
        let boot = boot_text(&b);
        assert_has!(boot, format!("rm -rf {RUN_DIR}/keys\n"), "{guest}");
        let adds = |l: &str| l.contains("luksAddKey") && l.contains("/etc/keys/data.key");
        if !boot.lines().any(adds) && b.problems.is_empty() {
            wrong.push(format!(
                "{guest}: the temporary key is made and wiped, the key file never added; notes {:?}",
                b.notes
            ));
        }
    }
    assert_empty!(wrong);
}
