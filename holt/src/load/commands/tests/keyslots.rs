//! Tests of commands/keyslots.rs: which of the source's keyslots is the
//! passphrase's, what it cost to open, and what the new passphrase's costs.

use super::{
    DATA_KEY, DATA_KEY_GIVEN, DATA_UUID, Dump, GRUB_212, LUKS2_UNREAD, at_mut, boot_key_adds,
    built_from, closed_data_luks, data_crypttab, data_luks, data_luks1, every_command, every_step,
    grub_luks_layout, json, keep_data_header, luks_format_of, notes_with, pbkdf_notes,
    root_passphrase, set, swapped,
};
use crate::json::Value;
use crate::load::codes::{Note, NoteCode, ProblemCode};
use crate::load::commands::Built;
use crate::load::commands::keyslots::luks_grub_passphrase_keyslot;

/// GRUB opens argon2 keyslots from 2.14 on, so `GRUB_212` doesn't, and one
/// whose version the dump hasn't may.
const GRUB_214: Option<&str> = Some("2.14-2ubuntu2.1");
const GRUB_UNKNOWN: Option<&str> = Some("");
const GRUBS: [Option<&str>; 3] = [GRUB_212, GRUB_214, GRUB_UNKNOWN];

/// crypttab's key file for the root of `grub_luks_layout`.
const ROOT_KEY: Option<&str> = Some("/etc/keys/root.key");

/// A LUKS2 keyslot ID as a dump gives it: PBKDF2 at N iterations.
fn pbkdf2_by(hash: &str, id: u32, n: u64) -> String {
    format!(
        r#"{{"id": "{id}", "type": "luks2", "key_bits": 512, "kdf": "pbkdf2", "kdf_hash": "{hash}", "kdf_iterations": {n}}}"#
    )
}

fn pbkdf2(id: u32, n: u64) -> String {
    pbkdf2_by("sha256", id, n)
}

/// One of argon2id: TIME rounds, 1 GiB, 4 threads.
fn argon2(id: u32, time: u32) -> String {
    format!(
        r#"{{"id": "{id}", "type": "luks2", "key_bits": 512, "kdf": "argon2id", "kdf_time": {time}, "kdf_memory": 1048576, "kdf_cpus": 4}}"#
    )
}

/// SLOT with a volume key of 256 bits, not 512: unbound, not the container's.
fn unbound(slot: &str) -> String {
    swapped(slot, r#""key_bits": 512"#, r#""key_bits": 256"#)
}

/// A LUKS2 token of the kind KIND that holds the keyslots IDS.
fn token(kind: &str, ids: &[u32]) -> String {
    let ids: Vec<String> = ids.iter().map(|id| format!(r#""{id}""#)).collect();
    let ids = ids.join(", ");
    format!(r#"{{"id": "0", "type": "{kind}", "keyslots": [{ids}]}}"#)
}

/// What cryptsetup is told of a keyslot's cost.
fn pbkdf2_cost(n: u64) -> String {
    format!("--pbkdf=pbkdf2 --pbkdf-force-iterations={n} --hash=sha256")
}

fn argon2_cost(time: u32) -> String {
    format!(
        "--pbkdf=argon2id --pbkdf-memory=1048576 --pbkdf-parallel=4 --pbkdf-force-iterations={time}"
    )
}

/// None of the source's: PBKDF2 benchmarked on the machine that load runs on.
const MEASURED: &str = "--pbkdf=pbkdf2 --hash=sha256";
/// The same with cryptsetup's own hash, as the dump doesn't have the digest's.
const MEASURED_ANY_HASH: &str = "--pbkdf=pbkdf2";

/// The options of the cryptsetup COMMAND that say what its keyslot costs.
fn cost_in(command: &str) -> String {
    let words = command.split_whitespace();
    let options: Vec<&str> = words
        .filter(|w| w.starts_with("--pbkdf") || w.starts_with("--hash"))
        .collect();
    options.join(" ")
}

// The root's container, with GRUB reading /boot through it (crypto-3): GRUB
// asks for the passphrase, and opens the new one's keyslot only if its cost
// fits.  Rules and reasons: docs/design/layload.md, "Encryption".

/// `grub_luks_layout` with the keyslots SLOTS.
fn root(slots: &[String], key: Option<&str>, grub: Option<&str>) -> Value {
    json(&grub_luks_layout(&slots.join(", "), key, grub))
}

/// V with the field KEY of the root's container.
fn with_field(mut v: Value, key: &str, text: &str) -> Value {
    let container = at_mut(&mut v, "storage.disks.0.partitions.2.content");
    container.put(key, json(text));
    v
}

/// V with the hash of the volume key's digest, which GRUB checked.
fn with_digest(v: Value, hash: &str) -> Value {
    with_field(v, "digest_hashes", &format!(r#"["{hash}"]"#))
}

fn with_tab_options(mut v: Value, options: &[&str]) -> Value {
    set(&mut v, "storage.crypttab.0.options", options.to_vec());
    v
}

/// The root with SLOTS, N being a key file's: as crypttab says, by its key
/// file and key-slot=, and as the dump found (`content.key_files`).
fn key_file_in(n: u32, slots: &[String], grub: Option<&str>) -> [(&'static str, Value); 2] {
    let option = format!("key-slot={n}");
    let pinned = with_tab_options(root(slots, ROOT_KEY, grub), &["luks", &option]);
    let found = format!(r#"[{{"key_file": "/crypto_keyfile.bin", "slot": {n}}}]"#);
    let recorded = with_field(root(slots, None, grub), "key_files", &found);
    [("crypttab", pinned), ("the dump", recorded)]
}

/// The new passphrase's keyslot of the root in V: its cost, and the notes on
/// it.
#[track_caller]
fn new_passphrase(v: &Value) -> (String, Vec<String>) {
    let b = built_from(v, &[]);
    assert_empty!(b.problems);
    (cost_in(&root_passphrase(&b)), pbkdf_notes(&b))
}

/// It costs COST, one of the source's keyslots', and no note is written.
#[track_caller]
fn assert_copied(v: &Value, cost: &str, case: &str) {
    assert_eq!(new_passphrase(v), (cost.to_string(), Vec::new()), "{case}");
}

/// It is measured, by the options COST, and one note says WHY.
#[track_caller]
fn assert_measured(v: &Value, cost: &str, why: &[&str], case: &str) {
    let (options, notes) = new_passphrase(v);
    assert_eq!(options, cost, "{case}: {notes:?}");
    assert_eq!(notes.len(), 1, "{case}: {notes:?}");
    assert_has!(notes, "benchmarked here", "{case}");
    for part in why {
        assert_has!(notes, part, "{case}");
    }
}

/// Each way the boot stage adds the key file's keyslot has the options of COST,
/// in whatever order.
#[track_caller]
fn assert_key_file_costs(v: &Value, cost: &str, case: &str) {
    // autorewritten
    let sorted = |options: &str| {
        let mut options: Vec<String> = options.split(' ').map(str::to_string).collect();
        options.sort();
        options
    };
    let scripts = boot_key_adds(&built_from(v, &[])).join("\n");
    let adds = scripts.split("cryptsetup luksAddKey ").skip(1);
    let options = adds.map(|add| add.split(" /dev/").next().unwrap());
    // Not the command in a message, for the user to type.
    let run: Vec<&str> = options.filter(|o| !o.contains("--key-file=OLD")).collect();
    assert!(!run.is_empty(), "{case}");
    for options in run {
        assert_eq!(sorted(&cost_in(options)), sorted(cost), "{case}: {options}");
    }
}

/// The user's decision, 2026-12-21: the strongest PBKDF2 keyslot that no token
/// names.  Debian 13's GRUB opened it, though the first is argon2id.
#[test]
fn grubs_passphrase_costs_what_the_strongest_pbkdf2_keyslot_did() {
    let slots = [argon2(0, 4), pbkdf2(2, 500_000), pbkdf2(1, 2_000_000)];
    for key in [ROOT_KEY, None] {
        let v = root(&slots, key, GRUB_212);
        assert_copied(&v, &pbkdf2_cost(2_000_000), &format!("{key:?}"));
    }
}

#[test]
fn grubs_passphrase_is_measured_with_no_pbkdf2_keyslot() {
    let v = root(&[argon2(0, 4)], None, GRUB_212);
    assert_measured(&v, MEASURED_ANY_HASH, &["no PBKDF2 keyslot"], "");
}

/// A29: the first keyslot that no token names, as before crypto-3.
#[test]
fn a_passphrase_that_grub_doesnt_ask_for_costs_what_the_first_keyslot_did() {
    let slots = [argon2(0, 4), pbkdf2(2, 500_000), pbkdf2(1, 2_000_000)];
    let b = built_from(&root(&slots, None, None), &[]);
    assert_eq!(cost_in(&root_passphrase(&b)), argon2_cost(4));
}

/// crypto-3's other half (rank 10, A29 concern 3): a cheap PBKDF2 key-file
/// keyslot listed first sets a typed passphrase's cost when GRUB doesn't
/// read the container.  The user kept the first untokened keyslot's cost
/// for those (2026-12-21).
#[test]
#[ignore = "crypto-3: rank 10's narrowing not taken, the user kept the first untokened keyslot for containers GRUB doesn't read"]
fn a_typed_passphrase_doesnt_take_a_cheap_first_keyslots_cost() {
    let v = root(&[pbkdf2(0, 1000), argon2(1, 4)], None, None);
    assert_lacks!(
        root_passphrase(&built_from(&v, &[])),
        "--pbkdf-force-iterations=1000 ",
        "a typed passphrase at 1000 PBKDF2 iterations"
    );
}

/// PBKDF2 keyslots beside an argon2 one, which a GRUB that may open argon2 may
/// have opened: the passphrase's own may be the argon2 one, and the PBKDF2 ones
/// key files' at any cost, so none is copied.  58d3a190's review (F-R1:
/// debian13-hostile-l2 without its slot 2) and 2918d3ef8's: crypttab's key
/// file alone; a second key file beside it, the stronger being either's; one
/// that crypttab doesn't name, the initramfs's own (/etc/cryptsetup-keys.d,
/// rd.luks.key=).
fn argon2_beside_pbkdf2() -> [(Vec<String>, Option<&'static str>, &'static str); 3] {
    let (own, old) = (pbkdf2(1, 100_000), pbkdf2(2, 1000));
    [
        (vec![argon2(0, 4), own.clone()], ROOT_KEY, "keyslot 1"),
        (vec![argon2(0, 4), own, old], ROOT_KEY, "keyslots 1, 2"),
        (vec![argon2(0, 4), pbkdf2(1, 1000)], None, "keyslot 1"),
    ]
}

#[test]
fn a_grub_that_may_open_argon2_leaves_mixed_keyslots_costs_alone() {
    // autorewritten
    for (grub, called) in [
        (GRUB_214, "2.14-2ubuntu2.1"),
        (GRUB_UNKNOWN, "its version isn't in the dump"),
    ] {
        for (slots, key, theirs) in argon2_beside_pbkdf2() {
            let why = format!(
                "GRUB ({called}) may open argon2 ones too (2.14 and later do), so it may be keyslot 0 (argon2), and {theirs} (PBKDF2) a key file's"
            );
            let case = format!("{called}, {theirs}, {key:?}");
            assert_measured(&root(&slots, key, grub), MEASURED, &[&why], &case);
        }
    }
}

/// A passphrase given by --key-file is measured too, and the key file's own
/// keyslot (the boot stage's) keeps its cost.
#[test]
fn a_given_passphrase_and_its_key_file_beside_argon2() {
    // autorewritten
    let add = "luksAddKey --key-file=/run/bko-holt/keys/cryptroot --pbkdf=pbkdf2 --pbkdf-force-iterations=100000 ";
    for grub in [GRUB_214, GRUB_UNKNOWN] {
        for (slots, key, theirs) in argon2_beside_pbkdf2() {
            if key.is_none() {
                continue;
            }
            let v = root(&slots, key, grub);
            let adds = boot_key_adds(&built_from(&v, &[]));
            assert_has!(adds, add, "{grub:?}, {theirs}");

            let b = built_from(&v, &["--key-file", "cryptroot=/k/pw"]);
            let format = luks_format_of(&b).join(" ");
            assert_has!(format, "--key-file=/k/pw", "{grub:?}, {theirs}");
            assert_eq!(cost_in(&format), MEASURED, "{grub:?}, {theirs}");
            assert_eq!(pbkdf_notes(&b).len(), 1, "{grub:?}, {theirs}");
        }
    }
}

/// GRUB's passphrase opened one of them.
#[test]
fn pbkdf2_keyslots_alone_lend_the_strongest_ones_cost() {
    let slots = [pbkdf2(0, 400_000), pbkdf2(1, 100_000)];
    for grub in GRUBS {
        let v = root(&slots, ROOT_KEY, grub);
        assert_copied(&v, &pbkdf2_cost(400_000), &format!("{grub:?}"));
    }
}

/// A GRUB before 2.14 opened a PBKDF2 one, so a lone one is copied and no note
/// written, though a key file's keyslot isn't known (2918d3ef8's review: slot
/// 0 the passphrase's, slot 1 crypttab's key file's, argon2id as cryptsetup's
/// luksAddKey makes it); of more, the strongest (debian13-hostile-l2, whose
/// GRUB is this one: its slot 2).
#[test]
fn a_grub_before_2_14_opened_a_pbkdf2_keyslot() {
    // autorewritten
    let hostile_l2 = vec![argon2(0, 4), pbkdf2(1, 100_000), pbkdf2(2, 400_000)];
    for (case, slots, key) in [
        (
            "the key file's argon2id",
            vec![pbkdf2(0, 400_000), argon2(1, 4)],
            ROOT_KEY,
        ),
        (
            "argon2id first",
            vec![argon2(0, 4), pbkdf2(1, 400_000)],
            None,
        ),
        ("l2", hostile_l2, ROOT_KEY),
    ] {
        let v = root(&slots, key, GRUB_212);
        assert_copied(&v, &pbkdf2_cost(400_000), case);
    }
}

/// crypttab's `key-slot=1` says which keyslot its key file opens, so that one
/// isn't GRUB's passphrase's: the other's cost is copied, whatever kind the
/// key file's is.  The one keyslot of a container is copied still.
#[test]
fn crypttab_key_slot_places_the_key_files_keyslot() {
    // autorewritten
    for grub in GRUBS {
        for (slots, cost) in [
            (vec![pbkdf2(0, 500_000), argon2(1, 4)], 500_000),
            (vec![pbkdf2(0, 500_000), pbkdf2(1, 100_000)], 500_000),
            (vec![pbkdf2(1, 400_000)], 400_000),
        ] {
            let v = with_tab_options(root(&slots, ROOT_KEY, grub), &["luks", "key-slot=1"]);
            assert_copied(&v, &pbkdf2_cost(cost), &format!("{grub:?} {slots:?}"));
        }
    }
}

/// With no PBKDF2 one left, a note says so.  With both kinds left and a GRUB
/// that may open argon2 keyslots, it names those.
#[test]
fn crypttab_key_slot_may_leave_no_cost_to_copy() {
    // autorewritten
    let tab = |slots: &[String], grub| {
        with_tab_options(root(slots, ROOT_KEY, grub), &["luks", "key-slot=1"])
    };
    for grub in GRUBS {
        let case = format!("{grub:?}");
        let v = tab(&[argon2(0, 4), pbkdf2(1, 1000)], grub);
        let why = "no PBKDF2 keyslot of the passphrase's";
        assert_measured(&v, MEASURED_ANY_HASH, &[why], &case);
        assert_lacks!(new_passphrase(&v).1, "doesn't say", "{case}");

        let v = tab(&[argon2(0, 4), pbkdf2(1, 1000), pbkdf2(2, 400_000)], grub);
        if grub == GRUB_212 {
            assert_copied(&v, &pbkdf2_cost(400_000), &case);
        } else {
            let why = "keyslot 0 (argon2), and keyslot 2 (PBKDF2)";
            assert_measured(&v, MEASURED, &[why], &case);
        }
    }
}

/// `key-slot=1` with no key file in crypttab isn't the typed passphrase's
/// keyslot for that (2fce673ca's review, K1): systemd tries
/// /etc/cryptsetup-keys.d/NAME.key in it by itself, and Debian passes it to
/// a keyscript's key.  A GRUB that may open argon2 keyslots, with an argon2
/// one beside it: measured, however many iterations keyslot 1 has.  An earlier
/// GRUB's passphrase did open a PBKDF2 one.
#[test]
fn a_key_slot_without_a_key_file_isnt_taken_for_the_typed_passphrases() {
    // autorewritten
    for options in [
        &["luks", "key-slot=1"][..],
        &["luks", "keyscript=/usr/local/sbin/usbkey", "keyslot=1"],
    ] {
        for iterations in [1000, 400_000] {
            let slots = [argon2(0, 4), pbkdf2(1, iterations)];
            let v = |grub| with_tab_options(root(&slots, None, grub), options);
            let case = format!("{options:?} {iterations}");
            for grub in [GRUB_214, GRUB_UNKNOWN] {
                let why = ["keyslot 0 (argon2)", "keyslot 1 (PBKDF2)"];
                assert_measured(&v(grub), MEASURED, &why, &format!("{case} {grub:?}"));
            }
            assert_copied(&v(GRUB_212), &pbkdf2_cost(iterations), &case);
        }
    }
}

/// A key file that the dump found opening the container (`content.key_files`,
/// where crypttab gives none): its keyslot is left out of the choice, whatever
/// GRUB opens.  With no keyslot recorded, the choice is as without the record.
#[test]
fn a_recorded_key_files_keyslot_isnt_a_grub_passphrases() {
    // autorewritten
    let v = |slot: &str, grub| {
        let files = format!(r#"[{{"key_file": "/crypto_keyfile.bin", "slot": {slot}}}]"#);
        let slots = [argon2(0, 4), pbkdf2(1, 100_000)];
        with_field(root(&slots, None, grub), "key_files", &files)
    };
    for grub in [GRUB_212, GRUB_214] {
        let case = format!("{grub:?}");
        let why = "no PBKDF2 keyslot of the passphrase's";
        assert_measured(&v("1", grub), MEASURED_ANY_HASH, &[why], &case);
        assert_copied(&v("0", grub), &pbkdf2_cost(100_000), &case);
    }
    assert_copied(&v("null", GRUB_212), &pbkdf2_cost(100_000), "no slot");
    let why = ["keyslot 1 (PBKDF2)"];
    assert_measured(&v("null", GRUB_214), MEASURED, &why, "no slot");
}

/// Where the key file's isn't known (58d3a190c's review, K2): the strongest
/// one's sha512 may be a key file's, and GRUB not open the new passphrase's
/// keyslot by it.  Neither its hash nor any iterations are copied, whatever
/// GRUB's version, a `key-slot=` with no key file in crypttab or the volume
/// key digest's hash.
#[test]
fn pbkdf2_keyslots_of_several_hashes_lend_a_grub_passphrase_none() {
    // autorewritten
    let slots = [pbkdf2(0, 400_000), pbkdf2_by("sha512", 1, 2_000_000)];
    for grub in GRUBS {
        for digest in ["sha256", "sha512"] {
            for (key, options) in [
                (ROOT_KEY, &["luks"][..]),
                (None, &["luks"]),
                (None, &["luks", "key-slot=1"]),
            ] {
                let case = format!("{grub:?} {digest} {key:?} {options:?}");
                let v = with_tab_options(root(&slots, key, grub), options);
                let v = with_digest(v, digest);
                let why = [
                    "(keyslot 0 sha256, keyslot 1 sha512)",
                    "gets PBKDF2 with sha256",
                ];
                assert_measured(&v, MEASURED, &why, &case);
                assert_lacks!(new_passphrase(&v).1, "argon2", "{case}");
            }
        }
        let v = with_tab_options(root(&slots, ROOT_KEY, grub), &["luks", "key-slot=1"]);
        let cost = "--pbkdf=pbkdf2 --pbkdf-force-iterations=2000000 --hash=sha512";
        assert_key_file_costs(&v, cost, &format!("{grub:?}"));
    }
}

/// An argon2 keyslot beside them, which GRUB 2.14 may open: both said.
#[test]
fn a_note_on_several_hashes_names_the_argon2_keyslot_that_grub_may_open() {
    let hashes = [pbkdf2(0, 400_000), pbkdf2_by("sha512", 1, 2_000_000)];
    let slots = [&hashes[..], &[argon2(2, 4)]].concat();
    for (grub, named) in [(GRUB_212, false), (GRUB_214, true)] {
        let v = root(&slots, ROOT_KEY, grub);
        assert_measured(&v, MEASURED, &["keyslot 1 sha512"], &format!("{grub:?}"));
        let notes = new_passphrase(&v).1;
        assert_eq!(notes[0].contains("keyslot 2 (argon2)"), named, "{notes:?}");
    }
}

/// GRUB's passphrase's, whichever keyslot it opened.
#[test]
fn a_hash_that_all_pbkdf2_keyslots_have_is_copied() {
    // autorewritten
    let sha512 = |id, n| pbkdf2_by("sha512", id, n);
    let slots = [sha512(0, 400_000), sha512(1, 2_000_000)];
    for grub in GRUBS {
        assert_copied(
            &root(&slots, ROOT_KEY, grub),
            "--pbkdf=pbkdf2 --pbkdf-force-iterations=2000000 --hash=sha512",
            &format!("{grub:?}"),
        );
    }
}

// Where the dump or crypttab says which keyslot is a key file's
// (`key_file_in`).

/// The options of the key file's own argon2 keyslot, by where it is known from:
/// crypttab's is added with the volume key digest's hash.
fn argon2_file_cost(placed_by: &str, digest: &str) -> String {
    match placed_by {
        "crypttab" => format!("{} --hash={digest}", argon2_cost(4)),
        _ => argon2_cost(4),
    }
}

/// It puts the passphrase's in no doubt (8aa4dbe21's review, finding 2), with
/// fewer PBKDF2 iterations of the same hash or an argon2 one: the other PBKDF2
/// keyslot's cost is copied, and the key file's own keeps its own.
#[test]
fn a_placed_key_files_keyslot_puts_a_grub_passphrases_in_no_doubt() {
    // autorewritten
    for (file, cost) in [
        (pbkdf2(1, 1000), pbkdf2_cost(1000)),
        (argon2(1, 4), argon2_cost(4)),
    ] {
        let slots = [pbkdf2(0, 400_000), file];
        for grub in GRUBS {
            for (placed_by, v) in key_file_in(1, &slots, grub) {
                let case = format!("{placed_by}, {grub:?}, {cost}");
                assert_copied(&v, &pbkdf2_cost(400_000), &case);
                assert_key_file_costs(&v, &cost, &case);
            }
        }
    }
}

/// But a key file can hold the typed passphrase itself, so its keyslot may be
/// GRUB's passphrase's still (8aa4dbe21's review, finding 3).  With more than
/// twice the iterations of the strongest PBKDF2 one left, that one may be
/// another key's: nothing is copied.
#[test]
fn a_key_files_stronger_keyslot_leaves_the_cost_of_a_weaker_one_alone() {
    // autorewritten
    for (others, strongest) in [
        (vec![pbkdf2(1, 1000)], "keyslot 1 (1000 iterations)"),
        (
            vec![pbkdf2(1, 1000), pbkdf2(2, 199_999)],
            "keyslot 2 (199999 iterations)",
        ),
    ] {
        let slots = [vec![pbkdf2(0, 400_000)], others].concat();
        let why = [
            "keyslot 0 (400000 iterations), left out as a key file's",
            &format!("has more than twice the iterations of {strongest}, the most of the others"),
        ];
        for grub in GRUBS {
            for (placed_by, v) in key_file_in(0, &slots, grub) {
                let case = format!("{placed_by}, {grub:?}, {strongest}");
                assert_measured(&v, MEASURED, &why, &case);
            }
        }
    }
}

/// With twice as many or fewer, the one left is copied: two benchmarked on one
/// machine differ by chance (F1 of 904f1d11's review: 2011023 beside the
/// passphrase's 1923992).
#[test]
fn a_key_files_keyslot_up_to_twice_as_strong_is_no_doubt() {
    // autorewritten
    for (file, others, cost) in [
        (400_000, vec![pbkdf2(1, 1000), pbkdf2(2, 200_000)], 200_000),
        (2_011_023, vec![pbkdf2(1, 1_923_992)], 1_923_992),
        (1000, vec![pbkdf2(1, 400_000)], 400_000),
    ] {
        let slots = [vec![pbkdf2(0, file)], others].concat();
        for grub in GRUBS {
            for (placed_by, v) in key_file_in(0, &slots, grub) {
                let case = format!("{placed_by}, {grub:?}, {file}");
                assert_copied(&v, &pbkdf2_cost(cost), &case);
            }
        }
    }
}

/// Another hash there puts the one that would be copied in doubt, however many
/// iterations either has (2a2d402a's review, findings 2 and 3): counts of two
/// hashes don't compare, and GRUB may know only one of the two.  sha256 is
/// measured, whatever GRUB's version and the volume key digest's hash.  The
/// key file's own keyslot keeps the source's cost.
#[test]
fn a_key_files_keyslot_of_another_hash_puts_a_grub_passphrases_cost_in_doubt() {
    // autorewritten
    // (the passphrase's keyslot, the key file's)
    for ((hash, n), (files_hash, files_n)) in [
        (("sha512", 150_000), ("sha256", 300_000)),
        (("sha512", 2_122_622), ("sha256", 6_689_480)),
        (("sha512", 400_000), ("sha256", 1000)),
        (("sha256", 1_000_000), ("sha512", 1_900_000)),
        (("sha256", 400_000), ("sha512", 2_000_000)),
        (("sha256", 2_000_000), ("sha512", 1000)),
    ] {
        let slots = [pbkdf2_by(hash, 0, n), pbkdf2_by(files_hash, 1, files_n)];
        let why = [
            &*format!(
                "keyslot 1 ({files_hash}), left out as a key file's (as the dump found, or crypttab's key-slot= says), has another hash than keyslot 0 ({hash}), whose cost would be copied"
            ),
            "gets PBKDF2 with sha256, which GRUB opens",
        ];
        let files =
            format!("--pbkdf=pbkdf2 --pbkdf-force-iterations={files_n} --hash={files_hash}");
        for digest in ["sha256", "sha512"] {
            for grub in GRUBS {
                for (placed_by, v) in key_file_in(1, &slots, grub) {
                    let v = with_digest(v, digest);
                    let case = format!("{placed_by}, {grub:?}, {digest}, {slots:?}");
                    assert_measured(&v, MEASURED, &why, &case);
                    assert_key_file_costs(&v, &files, &case);
                }
            }
        }
    }
}

#[test]
fn a_key_files_keyslot_of_the_same_hash_is_no_doubt() {
    // autorewritten
    for (hash, file) in [
        ("sha512", pbkdf2_by("sha512", 1, 400_000)),
        ("sha256", argon2(1, 4)),
    ] {
        let is_argon2 = hash == "sha256";
        let slots = [pbkdf2_by(hash, 0, 400_000), file];
        let cost = format!("--pbkdf=pbkdf2 --pbkdf-force-iterations=400000 --hash={hash}");
        for digest in ["sha256", "sha512"] {
            for grub in GRUBS {
                for (placed_by, v) in key_file_in(1, &slots, grub) {
                    let v = with_digest(v, digest);
                    let case = format!("{placed_by}, {grub:?}, {digest}, {slots:?}");
                    assert_copied(&v, &cost, &case);
                    let of_argon2 = argon2_file_cost(placed_by, digest);
                    let files = if is_argon2 { &of_argon2 } else { &cost };
                    assert_key_file_costs(&v, files, &case);
                }
            }
        }
    }
}

/// The key file's argon2 keyslot does so too, where the source's GRUB may open
/// argon2 and the hash to copy is neither sha256 nor the digest's: the digest's
/// then, which GRUB checked.  One that is the digest's is copied, as GRUB knows
/// it (bc3342b1's review, finding 1).
#[test]
fn a_key_files_argon2_keyslot_puts_an_unknown_hash_in_doubt() {
    // autorewritten
    let slots = [pbkdf2_by("sha512", 0, 400_000), argon2(1, 4)];
    for digest in ["sha256", "sha512"] {
        for grub in GRUBS {
            for (placed_by, v) in key_file_in(1, &slots, grub) {
                let v = with_digest(v, digest);
                let case = format!("{placed_by}, {grub:?}, {digest}");
                if grub == GRUB_212 || digest == "sha512" {
                    let cost = "--pbkdf=pbkdf2 --pbkdf-force-iterations=400000 --hash=sha512";
                    assert_copied(&v, cost, &case);
                } else {
                    let why = [
                        "GRUB may not know the hash of keyslot 0 (sha512), whose cost would be copied",
                        "gets PBKDF2 with sha256, which GRUB opens",
                    ];
                    assert_measured(&v, MEASURED, &why, &case);
                }
                let files = argon2_file_cost(placed_by, digest);
                assert_key_file_costs(&v, &files, &case);
            }
        }
    }
}

/// Nothing copied, but the PBKDF2 keyslots the passphrase may have opened all
/// have one hash: the new keyslot gets that one, not the volume key digest's,
/// which none of them has (F6 of 904f1d11's review: both sha256 beside a
/// sha512 digest).  Not where an argon2 keyslot may be the passphrase's and
/// the PBKDF2 ones, a key file's all, have a hash that GRUB may not know: the
/// digest's then, which it checked, as with no PBKDF2 keyslot of the
/// passphrase's at all.  The note names the hash, whichever it is.
#[test]
fn a_measured_grub_passphrase_gets_the_hash_its_keyslots_agree_on() {
    // autorewritten
    let (sha256, sha512) = (pbkdf2, |id, n| pbkdf2_by("sha512", id, n));
    // (the keyslots, the key file's in 1; GRUB; the digest's hash; the new
    // keyslot's)
    for (slots, grub, digest, hash) in [
        (
            vec![sha256(0, 1000), sha256(1, 400_000)],
            GRUB_212,
            "sha512",
            "sha256",
        ),
        (
            vec![sha256(0, 1000), sha256(1, 400_000)],
            GRUB_214,
            "sha512",
            "sha256",
        ),
        (
            vec![sha512(0, 1000), sha512(1, 400_000)],
            GRUB_214,
            "sha256",
            "sha512",
        ),
        (
            vec![sha512(0, 1000), sha256(1, 400_000)],
            GRUB_214,
            "sha512",
            "sha256",
        ),
        (
            vec![argon2(0, 4), sha256(1, 1000), sha256(2, 1000)],
            GRUB_214,
            "sha512",
            "sha256",
        ),
        (
            vec![argon2(0, 4), sha256(1, 1000), sha512(2, 1000)],
            GRUB_214,
            "sha256",
            "sha256",
        ),
        (
            vec![argon2(0, 4), sha256(1, 1000)],
            GRUB_212,
            "sha512",
            "sha512",
        ),
    ] {
        let v = with_tab_options(root(&slots, ROOT_KEY, grub), &["luks", "key-slot=1"]);
        let v = with_digest(v, digest);
        let cost = format!("--pbkdf=pbkdf2 --hash={hash}");
        let why = format!("gets PBKDF2 with {hash}, which GRUB opens");
        let case = format!("{grub:?}, {digest}, {slots:?}");
        assert_measured(&v, &cost, &[&why], &case);
    }
}

// The volume key's size, which the new container keeps.

const TPM: &str = "systemd-tpm2";
const DEEPIN: &str = "usec-full-crypt";

/// The plan for the root with SLOTS, held by TOKENS, a key file's in 2.
fn plan_key_size(slots: &[String], tokens: &[String], grub: Option<&str>, more: &str) -> Built {
    let v = root(slots, None, grub);
    let v = with_field(v, "tokens", &format!("[{}]", tokens.join(", ")));
    let found = r#"[{"key_file": "/crypto_keyfile.bin", "slot": 2}]"#;
    let v = with_field(v, "key_files", found);
    built_from(&with_field(v, "segments", more), &[])
}

/// Nothing copied, the container keeps the volume key's size still: a
/// keyslot's that may be the passphrase's (the first), not the dump's first
/// one's, which can be unbound, its key of another size (bc3342b1's review,
/// finding 3).  With none that may be the passphrase's, the dump's first.
#[test]
fn a_container_whose_cost_isnt_copied_keeps_the_passphrases_keyslots_key_size() {
    // autorewritten
    let tpms = unbound(&pbkdf2(0, 1000));
    let tpm = token(TPM, &[0]);
    for (slots, tokens, grub, size, copied) in [
        (
            vec![pbkdf2(1, 400_000), pbkdf2_by("sha512", 2, 400_000)],
            vec![tpm.clone()],
            GRUB_212,
            512,
            false,
        ),
        (
            vec![pbkdf2(1, 1000), pbkdf2(2, 400_000)],
            vec![tpm.clone()],
            GRUB_212,
            512,
            false,
        ),
        (vec![argon2(1, 4)], vec![tpm.clone()], GRUB_212, 512, false),
        (
            vec![argon2(1, 4), pbkdf2(3, 400_000)],
            vec![tpm.clone()],
            GRUB_214,
            512,
            false,
        ),
        (
            vec![argon2(1, 4), pbkdf2(3, 400_000)],
            vec![tpm.clone(), token(DEEPIN, &[1])],
            GRUB_212,
            512,
            false,
        ),
        (vec![pbkdf2(1, 400_000)], vec![tpm], GRUB_212, 512, true),
        (
            vec![pbkdf2(1, 400_000)],
            vec![token(TPM, &[0, 1])],
            GRUB_212,
            256,
            false,
        ),
    ] {
        let slots = [vec![tpms.clone()], slots].concat();
        let b = plan_key_size(&slots, &tokens, grub, "null");
        let case = format!("{grub:?}, {tokens:?}, {slots:?}");
        assert_empty!(b.problems, "{case}");
        let format = luks_format_of(&b);
        let sizes = format.iter().filter(|a| a.starts_with("--key-size="));
        let sizes: Vec<&String> = sizes.collect();
        assert_eq!(sizes, [&format!("--key-size={size}")], "{case}");
        assert_eq!(pbkdf_notes(&b).is_empty(), copied, "{case}");
    }
}

/// OPAL's, the cipher's and the drive's together, is looked for in the same
/// keyslot, before the wipe.
#[test]
fn a_key_that_luks_format_refuses_is_looked_for_in_the_passphrases_keyslot() {
    // autorewritten
    let opal = r#"[{"id": "0", "type": "hw-opal-crypt", "offset": "16777216", "size": "dynamic", "encryption": "aes-xts-plain64", "sector_size": 512}]"#;
    let slots = [
        unbound(&pbkdf2(0, 1000)),
        swapped(&pbkdf2(1, 400_000), "512", "768"),
        pbkdf2_by("sha512", 2, 400_000),
    ];
    let b = plan_key_size(&slots, &[token(TPM, &[0])], GRUB_212, opal);
    let problems = b.coded_problems().0;
    let codes: Vec<ProblemCode> = problems.iter().map(|p| p.code).collect();
    assert_eq!(codes, [ProblemCode::OpalKeySize]);
}

/// An argon2 keyslot left out as a key file's may be the typed passphrase's
/// still, when the key file holds it and GRUB opens argon2 keyslots: the
/// PBKDF2 one left lends its cost as ever, but a count too low for a
/// passphrase gets a note (F7 of 904f1d11's review: 1000).  None with a GRUB
/// before 2.14, whose passphrase opened a PBKDF2 one, nor for a count a
/// benchmark may have given, nor with no argon2 keyslot left out.
#[test]
fn a_weak_cost_beside_a_key_files_argon2_keyslot_gets_a_note() {
    // autorewritten
    for (n, file, grub, noted) in [
        (1000, argon2(1, 4), GRUB_214, true),
        (1000, argon2(1, 4), GRUB_UNKNOWN, true),
        (99_999, argon2(1, 4), GRUB_214, true),
        (100_000, argon2(1, 4), GRUB_214, false),
        (2_000_000, argon2(1, 4), GRUB_214, false),
        (1000, argon2(1, 4), GRUB_212, false),
        (1000, pbkdf2(1, 1000), GRUB_214, false),
    ] {
        for (placed_by, v) in key_file_in(1, &[pbkdf2(0, n), file.clone()], grub) {
            let case = format!("{placed_by}, {grub:?}, {n}, {file}");
            if !noted {
                assert_copied(&v, &pbkdf2_cost(n), &case);
                continue;
            }
            let (cost, notes) = new_passphrase(&v);
            assert_eq!(cost, pbkdf2_cost(n), "{case}");
            assert_eq!(notes.len(), 1, "{case}: {notes:?}");
            for part in [
                &*format!("the cost of the source's keyslot 0, {n} iterations of PBKDF2"),
                "keyslot 1 (argon2), left out as a key file's",
                "cryptsetup luksConvertKey --pbkdf=pbkdf2",
            ] {
                assert_has!(notes, part, "{case}");
            }
        }
    }
}

/// The root with SLOTS, deepin's token naming slot 0, and any key file.
fn deepin_roots(slots: &[String], grub: Option<&str>) -> Vec<(&'static str, Value)> {
    // autorewritten
    let tab = |options: &[&str]| with_tab_options(root(slots, ROOT_KEY, grub), options);
    let [_, (_, recorded)] = key_file_in(1, slots, grub);
    let roots = [
        ("no key file", root(slots, None, grub)),
        ("crypttab's", tab(&["luks"])),
        ("crypttab's in 1", tab(&["luks", "key-slot=1"])),
        ("crypttab's in 0", tab(&["luks", "key-slot=0"])),
        ("the dump's", recorded),
    ];
    let named = format!("[{}]", token(DEEPIN, &[0]));
    let deepin = |v| with_digest(with_field(v, "tokens", &named), "sha256");
    roots.map(|(case, v)| (case, deepin(v))).into()
}

/// The keyslot deepin's usec-full-crypt token names is the typed passphrase's
/// (the user's decision, 2026-12-14), so where GRUB reads /boot through the
/// container its PBKDF2 cost and hash are copied, no note, whatever the
/// others are and whatever GRUB opens: a cheap one, a key file's with more
/// iterations or another hash, an argon2 one.  (2a2d402a's review, finding 1:
/// every keyslot a token names was left out.)
#[test]
fn deepins_token_says_which_keyslot_is_a_grub_passphrases() {
    // autorewritten
    for ((hash, n), others) in [
        (("sha256", 2_000_000), vec![]),
        (("sha256", 2_000_000), vec![pbkdf2(1, 1000)]),
        (("sha256", 1000), vec![pbkdf2(1, 2_000_000)]),
        (("sha256", 400_000), vec![pbkdf2_by("sha512", 1, 2_000_000)]),
        (("sha512", 400_000), vec![pbkdf2(1, 2_000_000)]),
        (("sha256", 1000), vec![argon2(1, 4)]),
        (("sha512", 1000), vec![argon2(1, 4)]),
    ] {
        let slots = [vec![pbkdf2_by(hash, 0, n)], others].concat();
        let cost = format!("--pbkdf=pbkdf2 --pbkdf-force-iterations={n} --hash={hash}");
        for grub in GRUBS {
            for (key, v) in deepin_roots(&slots, grub) {
                assert_copied(&v, &cost, &format!("{key}, {grub:?}, {slots:?}"));
            }
        }
    }
}

/// An argon2 one's cost is none for PBKDF2, and no other keyslot's is taken for
/// it: measured, and a note names it, as for any passphrase known to be argon2,
/// by a GRUB that opened it (2.14) or can't have (2.12).
#[test]
fn deepins_token_may_name_an_argon2_keyslot() {
    // autorewritten
    for others in [
        vec![pbkdf2(1, 1000)],
        vec![pbkdf2(1, 2_000_000)],
        vec![argon2(1, 4)],
        vec![],
    ] {
        let slots = [vec![argon2(0, 4)], others].concat();
        let why =
            ["keyslot 0, the passphrase's as deepin's usec-full-crypt token says, is argon2id"];
        for grub in GRUBS {
            for (key, v) in deepin_roots(&slots, grub) {
                let case = format!("{key}, {grub:?}, {slots:?}");
                assert_measured(&v, MEASURED, &why, &case);
            }
        }
    }
}

// `luks_grub_passphrase_keyslot` itself: the keyslot copied, of a container's
// and of a view of it, without those left out as a key file's; or the reasons
// for none.

/// A GRUB that may open argon2 keyslots, in a note's words.
const OPENS_ARGON2: Option<&str> = Some("2.14-1");

/// A container of SLOTS, held by TOKENS.
fn container(slots: &[&str], tokens: &[String]) -> Value {
    let (slots, tokens) = (slots.join(", "), tokens.join(", "));
    json(&format!(
        r#"{{"keyslots": [{slots}], "tokens": [{tokens}]}}"#
    ))
}

/// C without its keyslots IDS.
fn without(c: &Value, ids: &[&str]) -> Value {
    let mut view = c.clone();
    let slots = at_mut(&mut view, "keyslots").as_array_mut().unwrap();
    slots.retain(|k| !ids.contains(&k.get_str("id").unwrap()));
    view
}

/// The ID of the keyslot copied for C, its keyslots `KEY_FILES` being left out.
#[track_caller]
fn keyslot_copied(c: &Value, key_files: &[&str], grub: Option<&str>) -> String {
    match luks_grub_passphrase_keyslot(c, &without(c, key_files), grub) {
        Ok(k) => k.get_str("id").unwrap().to_string(),
        Err(doubt) => panic!("none: {:?}", doubt.why),
    }
}

/// None is, for the reasons WHY, a part of each.
#[track_caller]
fn assert_doubts(c: &Value, key_files: &[&str], grub: Option<&str>, why: &[&str]) {
    // autorewritten
    match luks_grub_passphrase_keyslot(c, &without(c, key_files), grub) {
        Ok(k) => panic!("copied: {}", k.compact()),
        Err(doubt) => {
            assert_eq!(doubt.why.len(), why.len(), "{:?}", doubt.why);
            for (reason, part) in doubt.why.iter().zip(why) {
                assert_has!(reason, part);
            }
        }
    }
}

const NONE_LEFT: &str =
    "the source has no PBKDF2 keyslot of the passphrase's to take the cost of (";
const IS_0_OR_1: &str = "so it may be keyslot 0 (argon2), and keyslot 1 (PBKDF2) a key file's";
const IS_0_OR_2: &str = "so it may be keyslot 0 (argon2), and keyslot 2 (PBKDF2) a key file's";

#[test]
fn the_strongest_pbkdf2_keyslot_is_copied() {
    // autorewritten
    let (weak, strong) = (pbkdf2(1, 100_000), pbkdf2(2, 400_000));
    let equal = pbkdf2(3, 100_000);
    for (slots, id) in [
        ([&*strong, &weak], "2"),
        ([&weak, &strong], "2"),
        ([&weak, &equal], "1"),
    ] {
        for grub in [None, OPENS_ARGON2] {
            let c = container(&slots, &[]);
            assert_eq!(keyslot_copied(&c, &[], grub), id, "{slots:?} {grub:?}");
        }
    }
}

/// With a GRUB that may open argon2 ones, none.
#[test]
fn a_pbkdf2_keyslot_beside_an_argon2_one_is_copied_for_an_older_grub() {
    // autorewritten
    let (argon2id, weak, strong) = (argon2(0, 4), pbkdf2(1, 100_000), pbkdf2(2, 400_000));
    let argon2i = swapped(&argon2id, "argon2id", "argon2i");
    for argon2 in [&argon2id, &argon2i] {
        let c = container(&[argon2, &weak], &[]);
        assert_eq!(keyslot_copied(&c, &[], None), "1");
        assert_doubts(&c, &[], OPENS_ARGON2, &[IS_0_OR_1]);
    }
    let c = container(&[&argon2id, &weak, &strong], &[]);
    assert_eq!(keyslot_copied(&c, &[], None), "2");
    let both = "so it may be keyslot 0 (argon2), and keyslots 1, 2 (PBKDF2) a key file's";
    assert_doubts(&c, &[], OPENS_ARGON2, &[both]);

    let alone = container(&[&argon2id], &[]);
    for grub in [None, OPENS_ARGON2] {
        assert_doubts(&alone, &[], grub, &[NONE_LEFT]);
    }
}

/// One left out as a key file's: the argon2 one, no doubt; a weaker PBKDF2
/// one, the others' as if it weren't there; one more than twice as strong,
/// none is copied, unless the others are in doubt without it.
#[test]
fn a_key_files_keyslot_is_left_out() {
    // autorewritten
    let slots = [argon2(0, 4), pbkdf2(1, 100_000), pbkdf2(2, 400_000)];
    let c = container(&[&slots[0], &slots[1], &slots[2]], &[]);
    assert_eq!(keyslot_copied(&c, &["0"], OPENS_ARGON2), "2");
    assert_eq!(keyslot_copied(&c, &["1"], None), "2");
    assert_doubts(&c, &["1"], OPENS_ARGON2, &[IS_0_OR_2]);
    assert_doubts(
        &c,
        &["2"],
        None,
        &[
            "keyslot 2 (400000 iterations), left out as a key file's (as the dump found, or crypttab's key-slot= says), has more than twice the iterations of keyslot 1 (100000 iterations), the most of the others",
        ],
    );
    assert_doubts(&c, &["2"], OPENS_ARGON2, &[IS_0_OR_1]);
    assert_doubts(&c, &["1", "2"], OPENS_ARGON2, &[NONE_LEFT]);
}

/// Twice the iterations are no more than twice; a crafted dump's count doubles
/// past none.
#[test]
fn a_key_files_keyslot_more_than_twice_as_strong_is_a_doubt() {
    // autorewritten
    for (file, pass, copied) in [
        (200_000, 100_000, true),
        (200_001, 100_000, false),
        (u64::MAX, u64::MAX / 2 + 1, true),
        (u64::MAX, 1, false),
    ] {
        let c = container(&[&pbkdf2(1, pass), &pbkdf2(2, file)], &[]);
        if copied {
            assert_eq!(keyslot_copied(&c, &["2"], None), "1", "{file}, {pass}");
            continue;
        }
        let of_file = format!("keyslot 2 ({file} iterations), ");
        let of_pass = format!(
            " has more than twice the iterations of keyslot 1 ({pass} iterations), the most"
        );
        assert_doubts(&c, &["2"], None, &[&of_file]);
        assert_doubts(&c, &["2"], None, &[&of_pass]);
    }
}

/// Of either kind.
#[test]
fn a_tokens_keyslot_isnt_the_passphrases() {
    let slots = [argon2(0, 4), pbkdf2(1, 100_000), pbkdf2(2, 400_000)];
    let held = |id| container(&[&slots[0], &slots[1], &slots[2]], &[token(TPM, &[id])]);
    assert_doubts(&held(2), &[], OPENS_ARGON2, &[IS_0_OR_1]);
    assert_eq!(keyslot_copied(&held(0), &[], OPENS_ARGON2), "2");
}

/// That one alone counts, of either kind.  Not when a TPM's names it too, or
/// deepin's names two.
#[test]
fn deepins_token_names_the_passphrases_keyslot() {
    // autorewritten
    let (argon2, weak, strong) = (argon2(0, 4), pbkdf2(1, 100_000), pbkdf2(2, 400_000));
    let deepins = |ids: &[u32]| token(DEEPIN, ids);
    for grub in [None, OPENS_ARGON2] {
        let c = container(&[&argon2, &weak, &strong], &[deepins(&[1])]);
        assert_eq!(keyslot_copied(&c, &[], grub), "1");
        assert_eq!(keyslot_copied(&c, &["1"], grub), "1");
        let c = container(&[&argon2, &weak, &strong], &[deepins(&[0])]);
        assert_doubts(&c, &[], grub, &[NONE_LEFT]);
        let c = container(&[&weak, &strong], &[deepins(&[1]), token(TPM, &[1])]);
        assert_eq!(keyslot_copied(&c, &[], grub), "2");
        let c = container(&[&weak, &strong, &pbkdf2(3, 1000)], &[deepins(&[1, 2])]);
        assert_eq!(keyslot_copied(&c, &[], grub), "3");
    }
}

#[test]
fn a_reencrypt_keyslot_is_no_passphrases() {
    let reencrypt =
        r#"{"id": "3", "type": "reencrypt", "kdf": "pbkdf2", "kdf_iterations": 900000}"#;
    let c = container(&[&argon2(0, 4), &pbkdf2(1, 100_000), reencrypt], &[]);
    assert_doubts(&c, &[], OPENS_ARGON2, &[IS_0_OR_1]);
    // Nor does its hash count, which isn't recorded here.
    assert_eq!(keyslot_copied(&c, &[], None), "1");
}

/// Of the PBKDF2 ones that the passphrase may have opened, and those left out
/// as a key file's, stronger or weaker; not a token's.
#[test]
fn keyslots_of_several_hashes_are_a_doubt() {
    // autorewritten
    let (one, two) = (pbkdf2(1, 100_000), pbkdf2_by("sha512", 2, 400_000));
    let c = container(&[&argon2(0, 4), &one, &two], &[]);
    let differ = "don't all have the same hash (keyslot 1 sha256, keyslot 2 sha512), and";
    assert_doubts(&c, &[], None, &[differ]);
    let held = container(&[&argon2(0, 4), &one, &two], &[token(TPM, &[2])]);
    assert_eq!(keyslot_copied(&held, &[], None), "1");

    let other = |file: &str, pass: &str| {
        format!(
            "keyslot {file}, left out as a key file's (as the dump found, or crypttab's key-slot= says), has another hash than keyslot {pass}, whose cost would be copied: "
        )
    };
    let two_differs = other("2 (sha512)", "1 (sha256)");
    let one_differs = other("1 (sha256)", "2 (sha512)");
    assert_doubts(&c, &["2"], None, &[&two_differs]);
    assert_doubts(&c, &["1"], None, &[&one_differs]);
    // They aren't weighed where those left are in doubt without them.
    assert_doubts(&c, &["1"], OPENS_ARGON2, &[IS_0_OR_2]);
    assert_doubts(&c, &["0", "1"], OPENS_ARGON2, &[&one_differs]);

    // One more than twice as strong of the same hash is a reason of its own.
    let c = container(&[&one, &two, &pbkdf2(3, 1000)], &[]);
    let stronger = "keyslot 1 (100000 iterations), left out as a key file's (as the dump found, or crypttab's key-slot= says), has more than twice the iterations of keyslot 3 (1000 iterations), the most of the others";
    let differs = other("2 (sha512)", "3 (sha256)");
    assert_doubts(&c, &["1", "2"], None, &[&differs, stronger]);
    let differ = "the same hash (keyslot 2 sha512, keyslot 3 sha256), and";
    assert_doubts(&c, &["1"], None, &[differ]);
}

/// Only with a GRUB that may open it, beside another hash than sha256 that
/// isn't the digest's.
#[test]
fn a_key_files_argon2_keyslot_beside_an_unknown_hash_is_a_doubt() {
    // autorewritten
    let sha512 = pbkdf2_by("sha512", 2, 400_000);
    let opened = "keyslot 0 (argon2), left out as a key file's (as the dump found, or crypttab's key-slot= says), may be the one the passphrase opened";
    let c = container(&[&argon2(0, 4), &sha512], &[]);
    assert_doubts(&c, &["0"], OPENS_ARGON2, &[opened]);
    assert_eq!(keyslot_copied(&c, &["0"], None), "2");
    for (digest, doubt) in [("sha512", false), ("sha256", true)] {
        let mut c = c.clone();
        c.put("digest_hashes", vec![digest]);
        if doubt {
            assert_doubts(&c, &["0"], OPENS_ARGON2, &[opened]);
        } else {
            assert_eq!(keyslot_copied(&c, &["0"], OPENS_ARGON2), "2");
        }
    }

    let sha256 = container(&[&argon2(0, 4), &pbkdf2(1, 100_000)], &[]);
    assert_eq!(keyslot_copied(&sha256, &["0"], OPENS_ARGON2), "1");
    // A hash the dump doesn't record is the digest's, which GRUB checked.
    let unrecorded = swapped(&sha512, r#""kdf_hash": "sha512", "#, "");
    let c = container(&[&argon2(0, 4), &unrecorded], &[]);
    assert_eq!(keyslot_copied(&c, &["0"], OPENS_ARGON2), "2");
}

/// Whether GRUB may open argon2 keyslots: from 2.14 on (2.13, its
/// development version, may), by the version of a package that is GRUB's
/// own, or `LoaderInfo`'s when that is later; unknown, it may, a `LoaderInfo`
/// alone telling nothing of an earlier one (a patched build says it too).
#[test]
fn grubs_version_says_whether_it_opens_argon2() {
    // autorewritten
    let slots = [argon2(0, 4), pbkdf2(1, 100_000)];
    for (opens, packages, loader_info) in [
        (
            false,
            r#"{"grub2-common": "2.12-9+deb13u4", "grub-efi-amd64-signed": "1+2.12+9+deb13u4"}"#,
            None,
        ),
        (false, r#"{"grub-pc": "2.06-13+deb12u2"}"#, None),
        (false, r#"{"grub": "2:2.12-3"}"#, Some("GRUB 2.12")),
        (false, r#"{"grub": "2.12_2"}"#, Some("rEFInd 0.14.2")),
        (false, r#"{"grub2-tools": "2.12-66.fc44"}"#, None),
        (true, r#"{"grub2-common": "2.14-160100.3.3"}"#, None),
        (true, r#"{"grub": "2:2.16-1"}"#, None),
        (true, r#"{"grub-common": "2.13-1"}"#, None),
        (true, r#"{"grub": "r1234.abcdef-1"}"#, None),
        // The ESP's GRUB is newer than the package.
        (true, r#"{"grub": "2:2.12-3"}"#, Some("GRUB 2.14")),
        // No package whose version is GRUB's own.
        (
            true,
            r#"{"anduinos-grub": "2.0.5+repack1-2+resolute"}"#,
            None,
        ),
        (
            true,
            r#"{"grub-btrfs": "4.14-1", "grub-efi-amd64-signed": "1+2.12+9+deb13u4"}"#,
            None,
        ),
        (true, "{}", None),
        (true, "{}", Some("GRUB 2.12")),
    ] {
        let mut v = root(&slots, None, GRUB_UNKNOWN);
        set(&mut v, "boot.packages", json(packages));
        if let Some(info) = loader_info {
            let efi = format!(r#"{{"loader_interface": {{"loader_info": "{info}"}}}}"#);
            set(&mut v, "boot.efi", json(&efi));
        }
        let case = format!("{packages} {loader_info:?}");
        if opens {
            assert_measured(&v, MEASURED, &["may open argon2"], &case);
        } else {
            assert_copied(&v, &pbkdf2_cost(100_000), &case);
        }
    }
}

// The container `data` on vda2 (`data_luks`), which GRUB doesn't read, with a
// key file on it: whose cost the passphrase given by --key-file takes.

/// The dump's record of the key file FILE, in keyslot N.
fn recorded(file: &str, n: u32) -> String {
    format!(r#", "crypttab_key_file": {{"key_file": "{file}", "slot": {n}}}"#)
}

/// The fields of a LUKS2 header: SLOTS, held by TOKENS.
fn header(slots: &[String], tokens: &[String]) -> String {
    let (slots, tokens) = (slots.join(", "), tokens.join(", "));
    format!(r#", "keyslots": [{slots}], "tokens": [{tokens}]"#)
}

/// B's luksFormat of the data container.
#[track_caller]
fn data_format(b: &Built) -> String {
    assert_empty!(b.problems);
    luks_format_of(b).join(" ")
}

/// `OpenRC`'s dmcrypt gives the container its key file, not crypttab
/// (`dmcrypt_key`): of three keyslots, the new passphrase gets the cost of
/// the one neither that file nor another recorded one opened; with no such
/// keyslot that no token holds, the other file's, which holds the
/// passphrase then.  crypttab's key file with the same records: the first
/// keyslot `key_files` hasn't, or where that is the file's own the next one,
/// if there is one that no token holds.
#[test]
fn the_passphrases_cost_is_no_key_files_beside_dmcrypts() {
    // autorewritten
    let slots = [argon2(0, 4), argon2(1, 5), argon2(2, 6)];
    let tpms = [token(TPM, &[2])];
    // (the tokens; the key file's keyslot, its time; the passphrase's time,
    // beside dmcrypt's key file and crypttab's)
    for (tokens, own, own_time, dmcrypts, crypttabs) in [
        (&[][..], 1, 5, 6, 6),
        (&[], 2, 6, 5, 5),
        (&tpms, 1, 5, 4, 5),
    ] {
        let other = r#", "key_files": [{"key_file": "/etc/a.key", "slot": 0}]"#;
        let own_record = recorded("/etc/keys/data.key", own);
        let header = header(&slots, tokens) + other + &own_record;
        let crypttab = data_luks(&header, DATA_KEY, &[]);
        let line = data_crypttab("vda2", DATA_KEY, &[]);
        let entries = swapped(&line, r#""crypttab""#, r#""entries""#);
        let dmcrypt = swapped(
            &crypttab,
            &line,
            &format!(r#""crypttab": null, "dmcrypt": {{{entries}, "other_lines": []}}"#),
        );
        for (dump, time) in [(dmcrypt, dmcrypts), (crypttab, crypttabs)] {
            let b = built_from(&dump, DATA_KEY_GIVEN);
            assert_eq!(cost_in(&luks_format_of(&b).join(" ")), argon2_cost(time));
            let add = format!("{} --key-slot={own} /dev/vdb2 ", argon2_cost(own_time));
            assert_has!(boot_key_adds(&b)[0], add);
        }
    }
}

/// The luksFormat, and the script that adds the key file's keyslot, for a
/// container of SLOTS, held by TOKENS, with crypttab's OPTIONS; the dump
/// records the key file in OWN, if that is known.
#[track_caller]
fn plan_with_key_file(
    slots: &[String],
    tokens: &[String],
    own: Option<u32>,
    options: &[&str],
) -> (String, String) {
    // autorewritten
    let record = own.map_or(String::new(), |n| recorded("/etc/keys/data.key", n));
    let header = header(slots, tokens) + &record;
    let b = built_from(&data_luks(&header, DATA_KEY, options), DATA_KEY_GIVEN);
    let format = data_format(&b);
    assert_has!(format, "--key-size=512 ");
    (format, boot_key_adds(&b)[0].clone())
}

const RECOVERY: &str = "systemd-recovery";

/// The user's decision, 2026-12-28: with crypttab's key file in an earlier
/// keyslot than the passphrase, --key-file's key gets the cost of the next
/// keyslot, not the key file's, which keeps its own.  Which one that is, of
/// several: the first, as without a key file, but never a token's, one
/// whose key isn't the volume key's (another size), nor a PBKDF2 one under
/// 100000 iterations, a random key's (layout A), unless the key file's own
/// has fewer still.
#[test]
fn a_passphrase_after_crypttabs_key_file_keeps_its_own_cost() {
    // autorewritten
    let weak = || pbkdf2(0, 1000);
    let a_random_keys = || pbkdf2(1, 1000);
    let none = vec![];
    // (the keyslots; the tokens; the key file's; the passphrase's cost; the
    // key file's)
    for (case, slots, tokens, own, cost, files) in [
        (
            "c4",
            vec![argon2(0, 5), argon2(1, 6)],
            none.clone(),
            0,
            argon2_cost(6),
            argon2_cost(5),
        ),
        (
            "c8",
            vec![weak(), argon2(1, 6)],
            none.clone(),
            0,
            argon2_cost(6),
            pbkdf2_cost(1000),
        ),
        (
            "the first of several",
            vec![weak(), argon2(1, 7), pbkdf2(2, 3000)],
            none.clone(),
            0,
            argon2_cost(7),
            pbkdf2_cost(1000),
        ),
        (
            "a token's is passed over",
            vec![argon2(0, 5), pbkdf2(1, 1000), argon2(2, 6)],
            vec![token(TPM, &[1])],
            0,
            argon2_cost(6),
            argon2_cost(5),
        ),
        (
            "a token's before both",
            vec![weak(), argon2(1, 5), argon2(2, 6)],
            vec![token("systemd-fido2", &[0])],
            1,
            argon2_cost(6),
            argon2_cost(5),
        ),
        (
            "an unbound one is passed over",
            vec![argon2(0, 5), unbound(&pbkdf2(1, 1000)), argon2(2, 6)],
            none.clone(),
            0,
            argon2_cost(6),
            argon2_cost(5),
        ),
        (
            "A: a random key's is passed over",
            vec![argon2(0, 5), a_random_keys(), argon2(2, 6)],
            none.clone(),
            0,
            argon2_cost(6),
            argon2_cost(5),
        ),
        (
            "one as cheap as the key file's too",
            vec![weak(), a_random_keys(), argon2(2, 6)],
            none.clone(),
            0,
            argon2_cost(6),
            pbkdf2_cost(1000),
        ),
        (
            "just too few",
            vec![argon2(0, 5), pbkdf2(1, 99_999), argon2(2, 6)],
            none.clone(),
            0,
            argon2_cost(6),
            argon2_cost(5),
        ),
        (
            "just enough",
            vec![argon2(0, 5), pbkdf2(1, 100_000), argon2(2, 6)],
            none.clone(),
            0,
            pbkdf2_cost(100_000),
            argon2_cost(5),
        ),
        (
            "few, but more than the key file's",
            vec![weak(), pbkdf2(1, 3000)],
            none,
            0,
            pbkdf2_cost(3000),
            pbkdf2_cost(1000),
        ),
    ] {
        let (format, add) = plan_with_key_file(&slots, &tokens, Some(own), &["luks"]);
        assert_eq!(cost_in(&format), cost, "{case}");
        let files = format!("{files} --key-slot={own} /dev/vdb2 ");
        assert_has!(add, files, "{case}");
    }
}

/// With no such keyslot (layout B: the key file holds the passphrase itself),
/// or where the key file's isn't the first, the cost is the one it was without
/// the dump's record.
#[test]
fn a_passphrase_with_no_keyslot_after_the_key_files_costs_what_it_did() {
    // autorewritten
    let none = vec![];
    for (case, slots, tokens, own, cost) in [
        ("alone", vec![argon2(0, 5)], none.clone(), 0, argon2_cost(5)),
        (
            "beside a recovery key's",
            vec![argon2(0, 5), pbkdf2(1, 1000)],
            vec![token(RECOVERY, &[1])],
            0,
            argon2_cost(5),
        ),
        (
            "beside an unbound one",
            vec![argon2(0, 5), unbound(&pbkdf2(1, 1000))],
            none.clone(),
            0,
            argon2_cost(5),
        ),
        (
            "B: beside a random key's",
            vec![argon2(0, 5), pbkdf2(1, 1000)],
            none.clone(),
            0,
            argon2_cost(5),
        ),
        (
            "second",
            vec![argon2(0, 6), argon2(1, 5)],
            none.clone(),
            1,
            argon2_cost(6),
        ),
        (
            "second of three",
            vec![pbkdf2(0, 3000), argon2(1, 5), argon2(2, 6)],
            none,
            1,
            pbkdf2_cost(3000),
        ),
    ] {
        let (format, _) = plan_with_key_file(&slots, &tokens, Some(own), &["luks"]);
        assert_eq!(cost_in(&format), cost, "{case}");
        let (before, _) = plan_with_key_file(&slots, &tokens, None, &["luks"]);
        assert_eq!(format.replace(" --key-slot=1", ""), before, "{case}");
    }
}

/// An older dump's plan, whatever crypttab's key-slot= says; with a record,
/// key-slot= may name it too.
#[test]
fn a_passphrase_costs_what_the_first_keyslot_did_without_a_record() {
    // autorewritten
    let slots = [pbkdf2(0, 1000), argon2(1, 6)];
    for options in [
        &["luks"][..],
        &["luks", "key-slot=0"],
        &["luks", "key-slot=1"],
        &["luks", "keyscript=askpass", "keyslot=0"],
    ] {
        let (format, _) = plan_with_key_file(&slots, &[], None, options);
        assert_eq!(cost_in(&format), pbkdf2_cost(1000), "{options:?}");
    }
    let pinned = ["luks", "key-slot=0"];
    let (format, _) = plan_with_key_file(&slots, &[], Some(0), &pinned);
    assert_eq!(cost_in(&format), argon2_cost(6));
}

/// No --key-file: it alone would take the passphrase's cost.
#[test]
fn the_temporary_key_costs_what_the_first_keyslot_did() {
    let slots = [pbkdf2(0, 1000), argon2(1, 6)];
    let format = |record: &str| {
        let header = header(&slots, &[]) + record;
        data_format(&built_from(&data_luks(&header, DATA_KEY, &["luks"]), &[]))
    };
    let without = format("");
    assert_has!(without, " --pbkdf=pbkdf2 --pbkdf-force-iterations=1000 ");
    let with_record = format(&recorded("/etc/keys/data.key", 0));
    assert_eq!(swapped(&with_record, " --key-slot=31", ""), without);
}

/// The fields of a LUKS1 header with N keyslots active, and MORE.
fn luks1_header(n: u32, more: &str) -> String {
    format!(r#", "keyslots_active": {n}, "keyslot_iterations": 1075462{more}"#)
}

/// The same in LUKS1, where the header's record has the first active slot's
/// count only: the dump's `other_iterations` is the passphrase's.  Without
/// it, or without --key-file, the first's, as before.
#[test]
fn a_luks1_passphrase_after_crypttabs_key_file_keeps_its_own_count() {
    // autorewritten
    let format = |more: &str, args: &[&str]| {
        let record = format!(
            r#", "crypttab_key_file": {{"key_file": "/etc/keys/data.key", "slot": 0, "iterations": 1075462{more}}}"#
        );
        let b = built_from(&data_luks1(&luks1_header(2, &record), DATA_KEY), args);
        let add = " --pbkdf-force-iterations=1075462 --key-slot=0 ";
        assert_has!(boot_key_adds(&b)[0], add);
        data_format(&b)
    };
    let others = r#", "other_iterations": 1500000"#;
    let own = " --pbkdf-force-iterations=1500000 ";
    assert_has!(format(others, DATA_KEY_GIVEN), own);
    assert_eq!(format(others, &[]), format("", &[]));
    for unusable in [
        "",
        r#", "other_iterations": 999"#,
        r#", "other_iterations": 4294967296"#,
    ] {
        let first = " --pbkdf-force-iterations=1075462 ";
        assert_has!(format(unusable, DATA_KEY_GIVEN), first, "{unusable}");
    }
}

// The root again: GRUB reads /boot through the container, and crypttab's key
// file has the first keyslot.

/// The root's `crypttab_key_file` in the dump: keyslot N.
fn with_record(v: Value, n: u32) -> Value {
    let record = format!(r#"{{"key_file": "/etc/keys/root.key", "slot": {n}}}"#);
    with_field(v, "crypttab_key_file", &record)
}

/// The passphrase's own PBKDF2 cost is copied, however many iterations the key
/// file has.  Never argon2, nor the key file's cost.
#[test]
fn a_grub_passphrase_after_crypttabs_key_file_keeps_its_own_pbkdf2_cost() {
    // autorewritten
    for grub in [GRUB_212, GRUB_214] {
        for (slots, cost) in [
            (vec![pbkdf2(0, 2_000_000), pbkdf2(1, 1_500_000)], 1_500_000),
            (vec![pbkdf2(0, 1000), pbkdf2(1, 1_500_000)], 1_500_000),
            (vec![argon2(0, 5), pbkdf2(1, 1_500_000)], 1_500_000),
            // More than twice as many.
            (vec![pbkdf2(0, 5_000_000), pbkdf2(1, 1_500_000)], 1_500_000),
            // Layout A: beside a random key's.
            (
                vec![pbkdf2(0, 5_000_000), pbkdf2(1, 1000), pbkdf2(2, 1_500_000)],
                1_500_000,
            ),
            (vec![pbkdf2(0, 5_000_000), pbkdf2(1, 100_000)], 100_000),
        ] {
            let v = with_record(root(&slots, ROOT_KEY, grub), 0);
            assert_copied(&v, &pbkdf2_cost(cost), &format!("{grub:?} {slots:?}"));
        }
    }
}

/// Measured, where the passphrase's isn't PBKDF2 or has under 100000
/// iterations, or only a random key's is there (layout B).
#[test]
fn a_grub_passphrase_after_crypttabs_key_file_may_have_no_cost_to_copy() {
    // autorewritten
    let too_few = "too few for a typed passphrase";
    for grub in [GRUB_212, GRUB_214] {
        for (slots, cost, why) in [
            (
                [pbkdf2(0, 1000), argon2(1, 6)],
                MEASURED_ANY_HASH,
                "no PBKDF2 keyslot of the passphrase's",
            ),
            (
                [pbkdf2(0, 5_000_000), pbkdf2(1, 1000)],
                MEASURED_ANY_HASH,
                too_few,
            ),
            (
                [pbkdf2(0, 1000), pbkdf2(1, 99_999)],
                MEASURED_ANY_HASH,
                too_few,
            ),
            ([argon2(0, 5), pbkdf2(1, 1000)], MEASURED_ANY_HASH, too_few),
        ] {
            let v = with_record(root(&slots, ROOT_KEY, grub), 0);
            assert_measured(&v, cost, &[why], &format!("{grub:?} {slots:?}"));
        }
    }
}

/// The rule of 2026-12-21.
#[test]
fn crypttab_key_slot_names_a_grub_containers_key_file_with_a_record_or_none() {
    let slots = [pbkdf2(0, 5_000_000), pbkdf2(1, 1_500_000)];
    for grub in [GRUB_212, GRUB_214] {
        let v = with_tab_options(root(&slots, ROOT_KEY, grub), &["luks", "key-slot=0"]);
        for v in [v.clone(), with_record(v, 0)] {
            let why = ["more than twice the iterations"];
            assert_measured(&v, MEASURED, &why, &format!("{grub:?}"));
        }
    }
}

/// The key file's comes after, or is the only one: as without the record.
#[test]
fn a_grub_passphrase_before_crypttabs_key_file() {
    // autorewritten
    for grub in [GRUB_212, GRUB_214] {
        for (slots, own) in [
            (vec![pbkdf2(0, 1_500_000), pbkdf2(1, 2_000_000)], 1),
            (vec![argon2(0, 6), pbkdf2(1, 2_000_000)], 1),
            (vec![pbkdf2(0, 2_000_000)], 0),
        ] {
            let v = root(&slots, ROOT_KEY, grub);
            let before = new_passphrase(&v);
            assert_eq!(new_passphrase(&with_record(v, own)), before, "{slots:?}");
        }
    }
}

/// There the hash is copied only when GRUB knows it: sha256, or the volume
/// key digest's, which GRUB checked on the source.  Another keyslot's may be
/// a second key file's (the passphrase's is too cheap and left out), or the
/// key file may hold the typed passphrase: PBKDF2 is measured then, with the
/// digest's hash.
#[test]
fn a_grub_passphrase_after_crypttabs_key_file_gets_no_hash_grub_may_not_know() {
    // autorewritten
    let sha512 = |id, n| pbkdf2_by("sha512", id, n);
    let a_second_key_files = [pbkdf2(0, 2_000_000), pbkdf2(1, 50_000), sha512(2, 500_000)];
    let the_key_files_own = [pbkdf2(0, 2_000_000), sha512(1, 1_000_000)];
    let why = ["whose hash (sha512) is neither sha256 nor known to be"];
    for grub in [GRUB_212, GRUB_214] {
        let v = |slots: &[String]| with_record(root(slots, ROOT_KEY, grub), 0);
        let case = format!("{grub:?}");
        let checked_sha256 = with_digest(v(&a_second_key_files), "sha256");
        assert_measured(&checked_sha256, MEASURED, &why, &case);
        let checked_sha256 = with_digest(v(&the_key_files_own), "sha256");
        assert_measured(&checked_sha256, MEASURED, &why, &case);
        let not_known = v(&the_key_files_own);
        assert_measured(&not_known, MEASURED_ANY_HASH, &why, &case);

        // GRUB read a sha512 container on the source.
        let all_sha512 = [sha512(0, 2_000_000), sha512(1, 1_000_000)];
        for slots in [&all_sha512, &the_key_files_own] {
            let cost = "--pbkdf=pbkdf2 --pbkdf-force-iterations=1000000 --hash=sha512";
            assert_copied(&with_digest(v(slots), "sha512"), cost, &case);
        }
        // sha256 is copied whatever the digest's.
        let slots = [sha512(0, 2_000_000), pbkdf2(1, 1_000_000)];
        let v = with_digest(v(&slots), "sha512");
        assert_copied(&v, &pbkdf2_cost(1_000_000), &case);
    }
}

// The notes on the source's keyslots that don't come back.

/// N keyslots of one cost, held by TOKENS.
fn data_slots(n: u32, tokens: &[String]) -> String {
    let slots: Vec<String> = (0..n).map(|id| argon2(id, 4)).collect();
    header(&slots, tokens)
}

/// crypto-2's: with crypttab's key file alone, not where --key-file gives the
/// passphrase (which keeps its keyslot), nor where crypttab asks for it.
#[test]
fn the_dropped_keyslot_note_is_only_where_one_is_dropped() {
    // autorewritten
    let notes = |n: u32, key, args: &[&str]| {
        let b = built_from(&data_luks(&data_slots(n, &[]), key, &["luks"]), args);
        let mut notes = b.notes;
        notes.retain(|n| n.contains("only crypttab's key file"));
        notes
    };
    let dropped = notes(2, DATA_KEY, &[]);
    assert_eq!(dropped.len(), 1, "{dropped:?}");
    let had = "data: the source's LUKS header had 2 keyslots";
    assert!(dropped[0].starts_with(had), "{}", dropped[0]);
    assert_has!(dropped[0], "/etc/keys/data.key");
    assert_has!(dropped[0], "--key-file data=FILE");

    assert_empty!(notes(1, DATA_KEY, &[]));
    assert_empty!(notes(2, DATA_KEY, DATA_KEY_GIVEN));
    assert_empty!(notes(2, None, &[]));
}

/// B's `luks_keyslots_lost` notes; each is among the text plan's too.
#[track_caller]
fn keyslots_lost(b: &Built) -> Vec<Note> {
    let lost = notes_with(b, NoteCode::LuksKeyslotsLost);
    for note in &lost {
        assert_has!(b.notes, note.text);
    }
    lost
}

/// The text of B's one such note.
#[track_caller]
fn keyslots_lost_text(b: &Built) -> String {
    let mut lost = keyslots_lost(b);
    assert_eq!(lost.len(), 1, "{:?} {:?}", b.problems, b.notes);
    lost.remove(0).text
}

/// How many keyslots the note says that the source had; None: no note.
fn keyslots_had(b: &Built) -> Option<u64> {
    let lost = keyslots_lost(b);
    let had = lost.first()?.field("keyslots").unwrap();
    Some(had.as_u64().unwrap())
}

/// They are counted in a container made anew (the user's decision,
/// 2026-12-27): a second passphrase's, in LUKS2 and in LUKS1 beside crypttab's
/// key file.
#[test]
fn a_second_passphrases_keyslot_that_doesnt_come_back_gets_a_note() {
    // autorewritten
    let rest = format!(
        "any other passphrase or key file that opened it on the source won't open it on the restored system until you add it there again (cryptsetup luksAddKey /dev/disk/by-uuid/{DATA_UUID}). A keyslot that doesn't come back may also have held the same passphrase as another: the dump can't tell"
    );
    let two = data_luks(&data_slots(2, &[]), None, &["luks"]);
    for (args, whose) in [
        (&[][..], "the new passphrase"),
        (DATA_KEY_GIVEN, "--key-file's key"),
    ] {
        let b = built_from(&two, args);
        assert_empty!(b.problems);
        let text = format!(
            "data: the source's LUKS header had 2 keyslots a passphrase or key file opens, and only 1 comes back ({whose}): {rest}. A backup whose dump used --keep-luks-header vda2 brings them all back"
        );
        assert_eq!(keyslots_lost_text(&b), text);
        let note = &keyslots_lost(&b)[0];
        for (name, value) in [("dev", r#""vda2""#), ("keyslots", "2"), ("back", "1")] {
            assert_eq!(note.field(name).unwrap().compact(), value, "{name}");
        }
    }
    let luks1 = data_luks1(&luks1_header(3, ""), DATA_KEY);
    let text = format!(
        "data: the source's LUKS header had 3 keyslots a passphrase or key file opens, and at most 2 come back (--key-file's key and the key file /etc/keys/data.key): {rest}"
    );
    let b = built_from(&luks1, DATA_KEY_GIVEN);
    assert_eq!(keyslots_lost_text(&b), text);
}

#[test]
fn the_lost_keyslots_note_says_whose_come_back() {
    // autorewritten
    // GRUB asks for the passphrase, the key file beside it.
    let slots = [argon2(0, 4), pbkdf2(1, 2_000_000), pbkdf2(2, 2_000_000)];
    let note = keyslots_lost_text(&built_from(&root(&slots, ROOT_KEY, GRUB_212), &[]));
    assert_has!(note, "had 3 keyslots");
    let come = "at most 2 come back (the new passphrase and the key file /etc/keys/root.key)";
    assert_has!(note, come);

    // A key file on another device: --key-file's key alone comes back.
    let usb_key = Some("/dev/disk/by-id/usb-key");
    let v = data_luks(&data_slots(2, &[]), usb_key, &["luks"]);
    let note = keyslots_lost_text(&built_from(&v, DATA_KEY_GIVEN));
    assert_has!(note, "only 1 comes back (--key-file's key)");

    // crypttab doesn't name the key file: the dump found it.
    let v = data_luks1(&luks1_header(4, FOUND_KEY_FILES), None);
    let note = keyslots_lost_text(&built_from(&v, DATA_KEY_GIVEN));
    assert_has!(note, "had 4 keyslots");
    let come = "at most 2 come back (--key-file's key and the key file /crypto_keyfile.bin)";
    assert_has!(note, come);
}

/// Two key files that the dump found: the second's keyslot has a note of its
/// own.
const FOUND_KEY_FILES: &str = r#", "key_files": [{"key_file": "/crypto_keyfile.bin", "slot": 1, "iterations": 2000000}, {"key_file": "/etc/other.key", "slot": 2, "iterations": 2000000}]"#;

/// The plan has them already.  deepin's own token marks its typed
/// passphrase's, which is counted, and so does cryptsetup's luks2-keyring, but
/// for a keyslot that another token holds as well.
#[test]
fn the_lost_keyslots_note_leaves_tokens_keyslots_out() {
    // autorewritten
    let tpm = || token(TPM, &[0]);
    let keyring = |id| token("luks2-keyring", &[id]);
    for (n, tokens, had) in [
        (3, vec![tpm()], Some(2)),
        (2, vec![tpm()], None),
        (3, vec![tpm(), token(RECOVERY, &[1])], None),
        (2, vec![tpm(), token(RECOVERY, &[1])], None),
        (2, vec![token(DEEPIN, &[0])], Some(2)),
        (2, vec![keyring(1)], Some(2)),
        (1, vec![keyring(0)], None),
        (3, vec![tpm(), keyring(1)], Some(2)),
        (2, vec![tpm(), keyring(0)], None),
        // Whose keyslots a token holds isn't known: nothing said.
        (2, vec![r#"{"type": "systemd-tpm2"}"#.into()], None),
    ] {
        let v = data_luks(&data_slots(n, &tokens), None, &["luks"]);
        assert_eq!(keyslots_had(&built_from(&v, &[])), had, "{n} {tokens:?}");
    }
}

/// A recorded key file on such a keyslot: its own note says that it gets none,
/// and only a further keyslot is counted.
#[test]
fn the_lost_keyslots_note_leaves_a_key_file_in_a_tokens_keyslot_out() {
    // autorewritten
    let files = r#", "key_files": [{"key_file": "/etc/other.key", "slot": 1}]"#;
    for kind in ["luks2-keyring", DEEPIN] {
        for (n, lost) in [(2, 0), (3, 1)] {
            let header = data_slots(n, &[token(kind, &[1])]) + files;
            let b = built_from(&data_luks(&header, None, &["luks"]), &[]);
            let own = "/etc/other.key opening its key slot 1, which a token holds";
            assert_has!(b.notes, own);
            assert_eq!(keyslots_lost(&b).len(), lost, "{kind} {n}: {:?}", b.notes);
        }
    }
}

/// No --keep-luks-header where load refuses the kept header
/// (`kept_header_requirements`).
#[test]
fn the_lost_keyslots_note_advises_a_kept_header_where_load_takes_it() {
    // autorewritten
    for (requirements, kept) in [
        (r#""opal""#, false),
        (r#""offline-reencrypt""#, false),
        (r#""future", "opal""#, false),
        (r#""future""#, true),
        (r#""online-reencrypt-v2""#, true),
        ("", true),
    ] {
        let required = format!(r#", "config_requirements": {{"mandatory": [{requirements}]}}"#);
        let v = data_luks(&(data_slots(2, &[]) + &required), None, &["luks"]);
        let note = keyslots_lost_text(&built_from(&v, &[]));
        let advised = note.contains("--keep-luks-header vda2");
        assert_eq!(advised, kept, "{requirements}: {note}");
        assert_has!(note, "(cryptsetup luksAddKey /dev/disk/by-uuid/");
    }
}

/// A PBKDF2 keyslot where GRUB reads /boot through a LUKS2 container, as load's
/// own new passphrase's, whatever GRUB's version.  LUKS1 has those alone.
#[test]
fn the_lost_keyslots_note_advises_a_keyslot_that_grub_opens() {
    // autorewritten
    let advice = |b: &Built| {
        let lost = keyslots_lost_text(b);
        let (_, advice) = lost.split_once("(cryptsetup ").unwrap();
        advice
            .split_once("/dev/disk/by-uuid/")
            .unwrap()
            .0
            .to_string()
    };
    let slots = [pbkdf2(1, 2_000_000), pbkdf2(2, 2_000_000)];
    for grub in [GRUB_212, GRUB_214] {
        let b = built_from(&root(&slots, None, grub), &[]);
        assert_has!(root_passphrase(&b), "--pbkdf=pbkdf2");
        assert_eq!(advice(&b), "luksAddKey --pbkdf=pbkdf2 ");
    }

    let b = built_from(&root(&[argon2(1, 4), argon2(2, 4)], None, None), &[]);
    assert_lacks!(root_passphrase(&b), "--pbkdf=pbkdf2");
    assert_eq!(advice(&b), "luksAddKey ");

    let luks1 = with_field(root(&slots, None, GRUB_212), "version", r#""1""#);
    let luks1 = with_field(luks1, "keyslots_active", "2");
    assert_eq!(advice(&built_from(&luks1, &[])), "luksAddKey ");
}

#[test]
fn no_lost_keyslots_note_where_every_keyslot_comes_back() {
    // autorewritten
    let one = data_slots(1, &[]);
    let luks2 = |header: &str, key| json(&data_luks(header, key, &["luks"]));
    for args in [&[][..], DATA_KEY_GIVEN] {
        for (case, v) in [
            ("one passphrase", luks2(&one, None)),
            ("LUKS1", data_luks1(&luks1_header(1, ""), None)),
            ("no keyslots recorded", luks2("", None)),
            ("a key file alone", luks2(&one, DATA_KEY)),
        ] {
            let b = built_from(&v, args);
            assert_empty!(keyslots_lost(&b), "{case}, {args:?}");
        }
    }
    for (case, v) in [
        ("LUKS2", luks2(&data_slots(2, &[]), DATA_KEY)),
        ("LUKS1", data_luks1(&luks1_header(2, ""), DATA_KEY)),
        (
            "a recorded key file, and one its own note names",
            data_luks1(&luks1_header(3, FOUND_KEY_FILES), None),
        ),
    ] {
        assert_empty!(keyslots_lost(&built_from(&v, DATA_KEY_GIVEN)), "{case}");
    }
    let slots = [argon2(0, 4), pbkdf2(1, 2_000_000)];
    let b = built_from(&root(&slots, ROOT_KEY, GRUB_212), &[]);
    assert_empty!(keyslots_lost(&b), "GRUB's passphrase and a key file");
}

/// Where another note, or a problem, says it, their number isn't known, or the
/// header is kept.
#[test]
fn no_lost_keyslots_note_where_it_isnt_the_one_to_say_it() {
    // autorewritten
    let two = data_slots(2, &[]);
    let quiet = |case: &str, v: &Value, args: &[&str]| {
        let b = built_from(v, args);
        assert_empty!(keyslots_lost(&b), "{case}");
        b
    };
    let luks2 = |header: &str, key| json(&data_luks(header, key, &["luks"]));

    let b = quiet("the temporary key's", &luks2(&two, DATA_KEY), &[]);
    assert_has!(b.notes, "only crypttab's key file");
    // A key file on another device and no --key-file.
    let refused = luks2(&two, Some("/dev/disk/by-id/usb-key"));
    assert!(!quiet("refused", &refused, &[]).problems.is_empty());

    let accept = &["--accept-luks-defaults", "vda2"];
    quiet("unread", &luks2(LUKS2_UNREAD, None), accept);
    let unread = format!("{LUKS2_UNREAD}{two}");
    quiet("unread, with keyslots", &luks2(&unread, None), accept);

    let mut kept = luks2(&two, None);
    keep_data_header(&mut kept);
    let b = quiet("kept", &kept, &[]);
    assert_lacks!(every_command(&b), "luksFormat");
}

/// The steps, the problems and the other notes are those of the dump without
/// the extra keyslot.
#[test]
fn the_lost_keyslots_note_changes_no_step() {
    // autorewritten
    let luks2 = |n| json(&data_luks(&data_slots(n, &[]), None, &["luks"]));
    let luks1 = |n| data_luks1(&luks1_header(n, ""), DATA_KEY);
    for (fewer, more, args) in [
        (luks2(1), luks2(2), &[][..]),
        (luks2(1), luks2(3), DATA_KEY_GIVEN),
        (luks1(2), luks1(3), DATA_KEY_GIVEN),
    ] {
        let (a, mut b) = (built_from(&fewer, args), built_from(&more, args));
        assert_eq!(every_step(&a), every_step(&b));
        assert_eq!(a.problems, b.problems);
        assert_empty!(keyslots_lost(&a));
        let lost = keyslots_lost_text(&b);
        b.notes.retain(|n| *n != lost);
        assert_eq!(a.notes, b.notes);
    }
}

// A container that was closed when the dump was made, on whose partition load
// makes nothing.

/// The partition stage tries the cipher of a container that load makes, not a
/// closed one's: a rescue without SM4 restores that layout.
#[test]
fn a_closed_luks_containers_cipher_isnt_tried() {
    // autorewritten
    let sm4 = r#", "segments": [{"id": "0", "type": "crypt", "offset": "16777216", "size": "dynamic", "encryption": "sm4-xts-plain64", "sector_size": 512}], "keyslots": [{"id": "0", "type": "luks2", "key_bits": 256, "kdf": "pbkdf2", "kdf_hash": "sha256", "kdf_iterations": 1000}], "tokens": []"#;
    let open = built_from(&data_luks(sm4, None, &["luks"]), &[]);
    assert_empty!(open.problems);
    let commands = every_command(&open);
    assert_eq!(commands.matches("cipher-probe.img").count(), 1);
    assert_order!(commands, ["--cipher=sm4-xts-plain64", "wipefs"]);

    let closed = built_from(&closed_data_luks(sm4), &[]);
    assert_empty!(closed.problems);
    assert_lacks!(every_command(&closed), "cipher-probe.img");
}

/// crypto-1: and none is given for a container that was open.  The close
/// check's own test of it (`status::crypt_over`) agrees.
#[test]
fn a_closed_luks_container_note_names_its_crypttab_line() {
    // autorewritten
    let closed = closed_data_luks("");
    let notes = built_from(&closed, &[]).notes;
    let of_closed = notes.iter().filter(|n| n.contains("was closed"));
    let of_closed: Vec<&String> = of_closed.collect();
    assert_eq!(of_closed.len(), 1, "{notes:?}");
    let start = "vda2: it holds a LUKS container (crypttab's data) that was closed";
    assert!(of_closed[0].starts_with(start), "{}", of_closed[0]);
    assert_has!(of_closed[0], "the restored crypttab's line data");

    let open = data_luks("", None, &["luks"]);
    assert_lacks!(built_from(&open, &[]).notes, "was closed");
    let was_open = |dump: &str| crate::load::status::crypt_over(&dump.layout(), "vda2", 0);
    assert!(!was_open(&closed));
    assert!(was_open(&open));
}
